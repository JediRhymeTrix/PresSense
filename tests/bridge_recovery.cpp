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
    require(recovery.should_attempt(0), "first attempt must be immediate");
    require(!recovery.ready(), "startup must be waiting");
    recovery.finished_attempt(900, false);
    require(!recovery.should_attempt(2399), "failed handshake must back off");
    require(recovery.should_attempt(2400), "failed handshake must retry");
    recovery.finished_attempt(2400, true);
    require(recovery.receiving() && !recovery.ready(), "an ACK is not a fresh report");
    require(!recovery.expire(4899), "allow time for first usable report");
    require(recovery.expire(4900), "expire ACK with no valid radar bytes");
    require(recovery.should_attempt(4900), "reacquire after stale startup");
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
        require(!recovery.expire(now), "do not expire before timeout");
    }
    require(recovery.expire(2700) && !recovery.ready(), "basic reports must not postpone expiry");
    require(recovery.should_attempt(2700), "reacquire after stale reports");
    parser.reset();
    recovery.finished_attempt(2850, true);
    require(!recovery.ready(), "recovery ACK is not a fresh report");
    require(ingest(engineering, 2940, parser, recovery) == 1 && recovery.ready(),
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
        require(recovery.ready() && !recovery.expire(now) && !recovery.should_attempt(now),
                "healthy radar unaffected by USB client availability");
    }
    auto corrupt = engineering;
    corrupt.back() = 0;
    require(ingest(corrupt, 8600, parser, recovery) == 0, "malformed data is not readiness");
    require(recovery.expire(8800), "resume recovery after actual report loss");
}

void tick_wrap() {
    constexpr auto last = std::numeric_limits<std::uint32_t>::max() - 999;
    BridgeRecovery recovery(2500, 1500);
    recovery.finished_attempt(last, true);
    recovery.accepted_report(last);
    require(!recovery.expire(1499) && recovery.ready(), "freshness survives tick wrap");
    require(recovery.expire(1500) && recovery.should_attempt(1500), "expiry survives tick wrap");
    recovery.finished_attempt(last, false);
    require(!recovery.should_attempt(499) && recovery.should_attempt(500), "backoff survives tick wrap");
}
} // namespace

int main() {
    startup_and_failed_handshake();
    recover_after_basic_reports();
    valid_radar_and_independent_usb_lifecycle();
    tick_wrap();
}
