#include "calibration.hpp"

#include <array>
#include <cstdlib>
#include <iostream>
#include <source_location>
#include <vector>

namespace {

using namespace pressense;

void check(bool condition, std::source_location where = std::source_location::current()) {
    if (!condition) {
        std::cerr << where.file_name() << ':' << where.line() << " check failed\n";
        std::exit(EXIT_FAILURE);
    }
}

constexpr std::array<std::uint8_t, 45> valid{
    0xf4, 0xf3, 0xf2, 0xf1, 35, 0, 1, 0xaa, 3, 120, 0, 55, 132, 0, 40, 132, 0, 8, 8,
    3, 5, 55, 7, 4, 5, 2, 3, 4, 5, 8, 40, 8, 3, 4, 5, 6, 7, 3, 1, 0x55, 0,
    0xf8, 0xf7, 0xf6, 0xf5
};

void parse_reports() {
    RadarParser parser;
    int frames = 0;
    auto receive = [&](std::uint8_t byte) {
        if (auto report = parser.push(byte)) {
            check(report->sample.motion[2] == 55);
            check(report->sample.still[2] == 40);
            check(report->wire.size() == 45);
            ++frames;
        }
    };

    for (auto byte : std::array<std::uint8_t, 10>{0, 0xf4, 0xf4, 0xf3, 0xf2, 0xf1, 255, 255, 0, 42}) {
        receive(byte);
    }
    auto broken = valid;
    broken[21] = 101;
    for (auto byte : broken) receive(byte);
    check(frames == 0);

    for (auto byte : valid) receive(byte);
    check(frames == 1);
    for (std::size_t i = 0; i < 20; ++i) receive(valid[i]);
    for (auto byte : valid) receive(byte);
    check(frames == 2);

    for (std::size_t i = 0; i < 20; ++i) receive(valid[i]);
    parser.reset();
    for (std::size_t i = 20; i < valid.size(); ++i) receive(valid[i]);
    check(frames == 2);

    // A truncated 35-byte report overlaps a complete 33-byte report.
    auto compact = std::vector<std::uint8_t>(valid.begin(), valid.end());
    compact.erase(compact.begin() + 37, compact.begin() + 39);
    compact[4] = 33;
    RadarParser overlap;
    int compact_frames = 0;
    for (auto byte : std::array<std::uint8_t, 6>{0xf4, 0xf3, 0xf2, 0xf1, 35, 0}) {
        check(!overlap.push(byte));
    }
    for (auto byte : compact) {
        if (auto report = overlap.push(byte)) {
            check(report->wire.size() == compact.size());
            ++compact_frames;
        }
    }
    check(compact_frames == 1);
    for (auto byte : compact) {
        if (auto report = overlap.push(byte)) {
            check(report->wire.size() == compact.size());
            ++compact_frames;
        }
    }
    check(compact_frames == 2);
}

void recognises_still_presence_and_masks_gates() {
    Config config;
    config.absence_ms = 1000;
    const Sample empty{};
    Presence presence(config);
    presence.observe(0, empty);
    check(presence.state() == State::pending);
    check(presence.reason() == Reason::no_evidence);
    presence.observe(500, empty);
    presence.tick(1000);
    check(presence.state() == State::pending);

    Sample outside;
    outside.motion[4] = 98;
    presence.observe(1000, outside);
    check(presence.state() == State::away);
    check(presence.reason() == Reason::absence);

    Sample quiet;
    quiet.still[2] = 30;
    presence.observe(1010, quiet);
    check(presence.state() == State::away);
    quiet.still[2] = 36;
    presence.observe(1110, quiet);
    presence.observe(1189, quiet);
    check(presence.state() == State::away);
    presence.observe(1190, quiet);
    check(presence.state() == State::present);
    check(presence.reason() == Reason::still);
    quiet.still[2] = 30;
    presence.observe(1300, quiet);
    check(presence.state() == State::present);

    presence.tick(2200);
    check(presence.state() == State::unknown);
    check(presence.reason() == Reason::stale);
    check(!presence.deadline());
    presence.observe(2300, empty);
    check(presence.state() == State::pending);
}

void calibration_is_advisory_and_bounded() {
    const Config config;
    Calibration calibration(0, config);
    Sample sample;
    sample.motion[2] = 75;
    sample.motion[4] = 99;
    calibration.observe(4999, sample);
    for (Millis now = 5000; now < 25000; now += 100) calibration.observe(now, sample);
    check(calibration.result(25000) == Calibration::Result::complete);
    const auto [motion, still] = calibration.suggestions();
    check(motion[2] == config.motion[2] + Calibration::max_increase);
    check(motion[4] == 0);
    check(still == config.still);
    Calibration no_feed(0, config);
    check(no_feed.result(5900) == Calibration::Result::incomplete);
}

class FakeDisplay : public Display {
public:
    bool shade(Shade shade) override {
        changes.push_back(shade.opacity);
        return allowed || shade.opacity == 0;
    }
    std::vector<int> changes;
    bool allowed = true;
};

void eased_dimming_starts_gently() {
    Config config;
    config.absence_ms = 1000;
    config.fade_ms = 200;
    config.animation = Animation::ease;
    FakeDisplay display;
    Agent agent(config, display);
    agent.observe(0, {});
    agent.observe(500, {});
    agent.observe(1000, {});
    agent.tick(1050);
    agent.tick(1100);
    agent.tick(1150);
    agent.tick(1200);
    check(display.changes == std::vector<int>({10, 32, 54, 65}));
}

void controls_are_fail_bright() {
    Config config;
    config.absence_ms = 1000;
    config.stale_ms = 800;
    config.fade_ms = 200;
    FakeDisplay display;
    Agent agent(config, display);
    const Sample empty{};
    agent.observe(0, empty);
    agent.observe(600, empty);
    agent.observe(1000, empty);
    check(agent.deadline() == 1050);
    agent.tick(1050);
    check(display.changes == std::vector<int>{16});
    agent.pause(1060, true);
    check(display.changes == std::vector<int>({16, 0}));
    check(!agent.deadline());
    agent.observe(1070, empty);
    check(agent.presence().state() == State::unknown);

    agent.pause(1300, false);
    agent.observe(1310, empty);
    agent.observe(1810, empty);
    agent.observe(2310, empty);
    agent.tick(2510);
    check(display.changes == std::vector<int>({16, 0, 65}));
    agent.reconfigure(2520, config);
    check(display.changes == std::vector<int>({16, 0, 65, 0}));
    check(agent.presence().reason() == Reason::reloaded);

    display.allowed = false;
    agent.observe(3000, empty);
    agent.observe(3500, empty);
    agent.observe(4010, empty);
    agent.tick(4210);
    check(!agent.display_ok());
    check(display.changes == std::vector<int>({16, 0, 65, 0, 65, 0}));
    agent.tick(4220);
    check(display.changes.size() == 6);
}

} // namespace

int main() {
    parse_reports();
    recognises_still_presence_and_masks_gates();
    controls_are_fail_bright();
    eased_dimming_starts_gently();
    calibration_is_advisory_and_bounded();
}
