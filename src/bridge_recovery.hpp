#pragma once

#include <cstdint>

namespace pressense {

// A driver error may return immediately instead of honoring its read timeout.
// Always yield at least one RTOS tick even if conversion rounded to zero.
constexpr std::uint32_t bridge_read_error_pause(std::uint32_t configured_ticks) {
    return configured_ticks == 0 ? 1 : configured_ticks;
}

// Single-owner radar/UART state, independent of the USB host connection. The
// clock is an unsigned monotonic tick counter; intervals are shorter than wrap.
class BridgeRecovery {
public:
    constexpr BridgeRecovery(std::uint32_t stale_ticks, std::uint32_t retry_ticks)
        : stale_ticks_(stale_ticks), retry_ticks_(retry_ticks) {}

    bool should_attempt(std::uint32_t now) const {
        return !receiving_ && (!attempted_ || elapsed(now, last_attempt_) >= retry_ticks_);
    }

    // The caller completed the existing volatile engineering-mode handshake.
    // An ACK is not proof that any usable engineering data is arriving yet.
    void finished_attempt(std::uint32_t now, bool acknowledged) {
        attempted_ = true;
        last_attempt_ = last_report_ = now;
        receiving_ = acknowledged;
        ready_ = false;
    }

    void accepted_report(std::uint32_t now) {
        if (!listen_for_reports()) return;
        last_report_ = now;
        receiving_ = ready_ = previously_ready_ = true;
    }

    template <typename Parser>
    bool expire(std::uint32_t now, Parser& parser) {
        if (!receiving_ || elapsed(now, last_report_) < stale_ticks_) return false;
        receiving_ = ready_ = false;
        parser.reset();
        // Give an already-engineering radar a chance to resume on its own
        // before issuing any commands. After a failed retry we listen again.
        last_attempt_ = now;
        return true;
    }

    bool receiving() const { return receiving_; }
    bool listen_for_reports() const { return receiving_ || previously_ready_; }
    bool ready() const { return ready_; }

private:
    static constexpr std::uint32_t elapsed(std::uint32_t now, std::uint32_t before) {
        return now - before;
    }

    std::uint32_t stale_ticks_;
    std::uint32_t retry_ticks_;
    std::uint32_t last_attempt_ = 0;
    std::uint32_t last_report_ = 0;
    bool attempted_ = false;
    bool receiving_ = false;
    bool ready_ = false;
    bool previously_ready_ = false;
};

} // namespace pressense
