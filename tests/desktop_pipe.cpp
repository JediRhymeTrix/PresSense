#include "desktop_bridge.hpp"
#include "display_groups.hpp"

#include <chrono>

namespace {
class DryDisplay final : public pressense::Display {
    bool shade(pressense::Shade) override { return true; }
};
}

class Fixture final : public pressense::Display, public pressense::DisplayPower {
public:
    bool shade(pressense::Shade) override { return true; }
    bool supports_sleep(std::span<const std::string>) const override { return true; }
    bool supports_system_saver() const override { return true; }
    bool sleep_displays() override { std::abort(); }
    bool wake_displays() override { std::abort(); }
};

int alert_fixture() {
    using namespace pressense;
    auto bridge = std::make_shared<DesktopBridge>(true);
    Fixture os;
    Config c;
    c.away_action = AwayAction::system_screensaver;
    c.camera.master = c.camera.before_sleep = c.camera.before_wake = true;
    c.camera.device = "synthetic";
    c.absence_ms = 60000;
    c.stale_ms = 900;
    c.animation = Animation::linear;
    c.fade_ms = 1500;
    DisplayFleet fleet(c, os, {}, {}, false, nullptr, &os, "test");
    fleet.session_display(SessionDisplay::on);
    bridge->event(0, Link::attached);
    start_desktop_io(bridge);
    Sample present;
    present.motion[2] = 90;
    for (Millis ms = 0; ms < 2000 && !bridge->stopping(); ms += 100) {
        const auto sample = ms < 500 || ms >= 1500 ? present : Sample{};
        fleet.observe(ms, sample);
        bridge->frame(ms, fleet, sample);
        std::this_thread::sleep_for(std::chrono::milliseconds(30));
    }
    return 0;
}

int main(int argc, char** argv) {
    if (argc == 2 && std::string_view(argv[1]) == "--alerts") return alert_fixture();
    using namespace pressense;
    using namespace std::chrono_literals;
    auto bridge = std::make_shared<DesktopBridge>(true);
    DryDisplay display;
    Agent agent({}, display);
    bridge->event(0, Link::attached);
    auto control = std::make_shared<std::atomic<char>>('\0');
    bridge->on_control([control](char command) { control->store(command); });
    start_desktop_io(bridge);
    Sample sample;
    sample.motion[2] = 82;
    const auto start = std::chrono::steady_clock::now();
    while (!bridge->stopping()) {
        const auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - start).count();
        const auto ms = static_cast<Millis>(elapsed);
        const auto command = control->exchange('\0');
        if (command == 'P' || command == 'R') {
            agent.pause(ms, command == 'P');
            bridge->event(ms, command == 'P' ? Link::hold : Link::resumed);
        }
        if (command == 'C') bridge->camera(ms, CameraPhase::sleep, CameraResult::dark, 73);
        agent.observe(ms, sample);
        bridge->frame(ms, agent, sample);
        std::this_thread::sleep_for(25ms);
    }
}
