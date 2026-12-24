#include "bridge_recovery.hpp"
#include "radar.hpp"

#include <array>
#include <cstdlib>
#include <iostream>
#include <limits>

namespace {
using pressense::BridgeRecovery;
using pressense::RadarParser;

void require(bool condition, const char* message) {
    if (!condition) {
        std::cerr << message << '\n';
        std::exit(1);
    }
}

// Representative LD2410C basic and engineering reports with synthetic values.
constexpr std::array<std::uint8_t, 23> basic{
    0xf4, 0xf3, 0xf2, 0xf1, 0x0d, 0x00,
    0x02, 0xaa, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x55, 0x00,
    0xf8, 0xf7, 0xf6, 0xf5,
};
constexpr std::array<std::uint8_t, 43> engineering{
    0xf4, 0xf3, 0xf2, 0xf1, 0x21, 0x00,
    0x01, 0xaa, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x08, 0x08, 0x04, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x03, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x55, 0x00,
    0xf8, 0xf7, 0xf6, 0xf5,
};

std::size_t ingest(std::span<const std::uint8_t> bytes, std::uint32_t now,
                   RadarParser& parser, BridgeRecovery& recovery) {
    std::size_t accepted = 0;
    for (const auto byte : bytes) {
        if (parser.push(byte)) {
            recovery.accepted_report(now);
            ++accepted;
        }
    }
    return accepted;
}

void startup_and_failed_handshake() {
    BridgeRecovery recovery(2500, 1500);
    RadarParser parser;
    require(recovery.should_attempt(0), "first attempt must be immediate");
    require(!recovery.ready(), "startup must be waiting");
    recovery.finished_attempt(900, false);
    require(!recovery.should_attempt(2399), "failed handshake must back off");
    require(recovery.should_attempt(2400), "failed handshake must retry");
    recovery.finished_attempt(2400, true);
    require(recovery.receiving() && !recovery.ready(), "an ACK is not a fresh report");
    require(!recovery.expire(4899, parser), "allow time for first usable report");
    require(recovery.expire(4900, parser), "expire ACK with no valid radar bytes");
    require(!recovery.listen_for_reports() && !recovery.should_attempt(6399),
            "startup without a proven report must not bypass the retry delay");
    require(recovery.should_attempt(6400), "reacquire after stale startup");
}

void recover_after_basic_reports() {
    BridgeRecovery recovery(2500, 1500);
    RadarParser parser;
    recovery.finished_attempt(100, true);
    const auto report = std::span<const std::uint8_t>(engineering);
    require(ingest(report.first(18), 150, parser, recovery) == 0 && !recovery.ready(),
            "a partial engineering report is not ready");
    require(ingest(report.subspan(18), 200, parser, recovery) == 1 && recovery.ready(),
            "one complete engineering report restores bridge readiness");
    // A supply interruption affecting only the radar can return it to basic mode.
    for (std::uint32_t now = 400; now < 2700; now += 100) {
        require(ingest(basic, now, parser, recovery) == 0, "basic data is not an engineering sample");
        require(!recovery.expire(now, parser), "do not expire before timeout");
    }
    require(recovery.expire(2700, parser) && !recovery.ready(), "basic reports must not postpone expiry");
    require(recovery.listen_for_reports() && !recovery.should_attempt(4199),
            "listen for a previously proven stream during the retry delay");
    require(recovery.should_attempt(4200), "reacquire after stale reports");
    parser.reset();
    recovery.finished_attempt(4350, true);
    require(!recovery.ready(), "recovery ACK is not a fresh report");
    require(ingest(engineering, 4440, parser, recovery) == 1 && recovery.ready(),
            "ready after fresh data, with no MCU or radar reset");
}

void valid_radar_and_independent_usb_lifecycle() {
    BridgeRecovery recovery(2500, 1500);
    RadarParser parser;
    recovery.finished_attempt(0, true);
    // No host connection state is an input to the UART state machine. Simulate
    // a client closing/re-opening while well-formed radar traffic continues.
    for (std::uint32_t now = 100; now <= 6300; now += 100) {
        const bool usb_client = (now < 500 || now >= 5000);
        const auto accepted = ingest(engineering, now, parser, recovery);
        const auto forwarded = usb_client ? accepted : 0;
        require(forwarded == (usb_client ? 1U : 0U), "host presence changes forwarded count only");
        require(recovery.ready() && !recovery.expire(now, parser) && !recovery.should_attempt(now),
                "healthy radar unaffected by USB client availability");
    }
    auto corrupt = engineering;
    corrupt.back() = 0;
    require(ingest(corrupt, 8600, parser, recovery) == 0, "malformed data is not readiness");
    require(recovery.expire(8800, parser), "resume recovery after actual report loss");
}

void lost_ack_and_spontaneous_resume() {
    BridgeRecovery recovery(2500, 1500);
    RadarParser parser;
    recovery.finished_attempt(0, true);
    require(ingest(engineering, 100, parser, recovery) == 1, "establish a known good epoch");
    require(recovery.expire(2600, parser), "stop reporting ready on a stale epoch");
    require(recovery.listen_for_reports() && !recovery.should_attempt(2700),
            "listen before reconfiguration");
    require(ingest(engineering, 2800, parser, recovery) == 1 && recovery.ready()
            && !recovery.should_attempt(4100), "spontaneous valid recovery should not reconfigure");

    require(recovery.expire(5300, parser) && recovery.should_attempt(6800), "retry when no data resumes");
    recovery.finished_attempt(7100, false); // The final ACK did not arrive.
    require(recovery.listen_for_reports() && !recovery.ready() && !recovery.should_attempt(8599),
            "failed ACK preserves a chance to listen, not readiness");
    require(ingest(basic, 7150, parser, recovery) == 0 && !recovery.ready(),
            "basic after missing ACK is still not live engineering data");
    require(ingest(engineering, 7200, parser, recovery) == 1 && recovery.ready()
            && !recovery.should_attempt(8600), "fresh engineering may prove the ACK was unnecessary");

    require(recovery.expire(9700, parser) && recovery.should_attempt(11200), "repeated loss");
    recovery.finished_attempt(11500, false);
    require(!recovery.should_attempt(12999) && recovery.should_attempt(13000),
            "failed attempts cannot busy-loop");
    recovery.finished_attempt(13300, false);
    require(!recovery.should_attempt(14799) && recovery.should_attempt(14800),
            "backoff survives a second failure");
    recovery.finished_attempt(15100, true);
    require(!recovery.ready() && recovery.listen_for_reports(), "later good ACK still needs data");
    require(ingest(engineering, 15200, parser, recovery) == 1 && recovery.ready(),
            "later good ACK plus valid report resumes");
}

void epoch_expiry_discards_partial_frames() {
    BridgeRecovery recovery(2500, 1500);
    RadarParser parser;
    const auto report = std::span<const std::uint8_t>(engineering);
    recovery.finished_attempt(0, true);
    require(ingest(report, 100, parser, recovery) == 1 && recovery.ready(), "establish good epoch");
    require(ingest(report.first(18), 2500, parser, recovery) == 0, "hold partial old prefix");
    require(recovery.expire(2600, parser) && recovery.listen_for_reports(), "expire the old epoch");
    require(ingest(report.subspan(18), 2610, parser, recovery) == 0 && !recovery.ready(),
            "do not stitch a pre-stale prefix to a post-stale suffix");
    require(ingest(report, 2700, parser, recovery) == 1 && recovery.ready(),
            "a complete post-stale report still recovers without renegotiation");
}

void read_spanning_deadline() {
    BridgeRecovery recovery(2500, 1500);
    RadarParser parser;
    const auto report = std::span<const std::uint8_t>(engineering);
    recovery.finished_attempt(0, true);
    require(ingest(report, 100, parser, recovery) == 1, "initial known good report");
    require(ingest(report.first(18), 2400, parser, recovery) == 0, "pre-deadline buffered prefix");
    // A UART read began before this deadline. The firmware expires the epoch
    // after the read completes but before parser ingestion at the observed tick.
    require(!recovery.expire(2599, parser), "one tick before deadline retains the same epoch");
    require(recovery.expire(2600, parser), "completion exactly at deadline invalidates old prefix");
    require(recovery.listen_for_reports()
            && ingest(report.subspan(18), 2600, parser, recovery) == 0 && !recovery.ready(),
            "in-flight suffix alone must not extend readiness");
    require(ingest(report, 2600, parser, recovery) == 1 && recovery.ready(),
            "a full report returned at the boundary safely restores established stream");

    BridgeRecovery startup(2500, 1500);
    RadarParser startup_parser;
    startup.finished_attempt(0, true);
    require(ingest(report.first(18), 2400, startup_parser, startup) == 0, "startup prefix is not a report");
    require(startup.expire(2500, startup_parser) && !startup.listen_for_reports()
            && !startup.ready(), "expired startup ACK must return to negotiation, not accept suffix");
}

void accelerated_basic_qualification() {
    RadarParser parser;
    unsigned classified = 0;
    for (const auto b : basic) {
        const auto decoded = parser.push_decode(b);
        classified += decoded.basic;
        require(!decoded.discarded && !decoded.engineering, "valid Basic is a separate typed frame");
    }
    require(classified == 1, "complete valid Basic exactly once");
    parser.reset();
    for (const auto b : basic) require(!parser.push(b), "legacy API never reports Basic");

    for (const auto damaged_index : {8u, 11u, 14u, 17u, 18u, 22u}) {
        auto damaged = basic;
        damaged[damaged_index] = 255; // invalid state, energies, end tag or trailer
        parser.reset();
        bool discarded = false;
        for (const auto b : damaged) {
            const auto decoded = parser.push_decode(b);
            require(!decoded.basic && !decoded.engineering, "invalid Basic isn't evidence");
            discarded |= decoded.discarded;
        }
        require(discarded, "invalid bytes must reset qualification");
    }

    pressense::BasicModeQualification time(400, 250);
    for (unsigned n=0; n<128; ++n) require(!time.observe(100), "same-tick burst is one distinct sample");
    require(!time.observe(200) && !time.observe(300) && !time.observe(400), "qualified too early");
    require(time.observe(500), "five well-spaced Basic reports qualify");
    time.reset();
    require(!time.observe(500) && !time.observe(751) && !time.observe(850) &&
            !time.observe(950) && !time.observe(1050), "gap over 250ms clears old cohort");
    require(time.observe(1151), "new cohort qualifies on its own dwell");
    time.reset();
    constexpr auto wrap = std::numeric_limits<std::uint32_t>::max();
    require(!time.observe(wrap - 299) && !time.observe(wrap - 199) && !time.observe(wrap - 99) &&
            !time.observe(0) && time.observe(100), "short dwell works over tick wrap");

    BridgeRecovery recovery(2500, 1500);
    recovery.finished_attempt(10, true);
    require(!recovery.confirm_basic_mode(), "no fast claim before previously proven engineering");
    recovery.accepted_report(100);
    require(recovery.confirm_basic_mode() && !recovery.ready() && recovery.listen_for_reports(),
            "known-mode loss goes waiting and still listens");
    require(!recovery.should_attempt(1509) && recovery.should_attempt(1510),
            "fast mode loss cannot override command cooldown");
    recovery.accepted_report(1510);
    require(recovery.ready() && !recovery.should_attempt(1510), "fresh engineering preempts even an eligible retry");
}

void read_error_rate() {
    require(pressense::bridge_read_error_pause(0) == 1, "always yield on driver error");
    constexpr std::uint32_t wait_ticks = pressense::bridge_read_error_pause(2);
    unsigned iterations = 0;
    for (std::uint32_t time = 0; time < 100; time += wait_ticks) ++iterations;
    require(iterations == 50, "100Hz/25ms (rounded to two ticks) has at most 50 immediate errors per second");
}

void tick_wrap() {
    constexpr auto last = std::numeric_limits<std::uint32_t>::max() - 999;
    BridgeRecovery recovery(2500, 1500);
    RadarParser parser;
    recovery.finished_attempt(last, true);
    recovery.accepted_report(last);
    require(!recovery.expire(1499, parser) && recovery.ready(), "freshness survives tick wrap");
    require(recovery.expire(1500, parser) && !recovery.should_attempt(2999) && recovery.should_attempt(3000), "expiry survives tick wrap");
    recovery.finished_attempt(last, false);
    require(!recovery.should_attempt(499) && recovery.should_attempt(500), "backoff survives tick wrap");
}
} // namespace

int main() {
    startup_and_failed_handshake();
    recover_after_basic_reports();
    valid_radar_and_independent_usb_lifecycle();
    lost_ack_and_spontaneous_resume();
    epoch_expiry_discards_partial_frames();
    read_spanning_deadline();
    accelerated_basic_qualification();
    read_error_rate();
    tick_wrap();
}
