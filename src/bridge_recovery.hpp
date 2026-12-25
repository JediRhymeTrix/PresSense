#pragma once

#include <cstdint>

namespace pressense {

// A driver error may return immediately instead of honoring its read timeout.
// Always yield at least one RTOS tick even if conversion rounded to zero.
constexpr std::uint32_t bridge_read_error_pause(std::uint32_t configured_ticks) {
    return configured_ticks == 0 ? 1 : configured_ticks;
}

// Fast evidence applies only during a previously valid engineering epoch.
// Same-tick queued reports cannot generate a wall-clock qualification, and
// a gap, malformed/noisy bytes, UART failure or engineering frame cuts it.
class BasicModeQualification {
public:
    constexpr BasicModeQualification(std::uint32_t dwell_ticks, std::uint32_t gap_ticks)
        : dwell_ticks_(dwell_ticks), gap_ticks_(gap_ticks) {}

    bool observe(std::uint32_t now) {
        if (count_ && now - last_ > gap_ticks_) reset();
        if (!count_) {
            first_ = last_ = now;
            count_ = 1;
        } else if (now != last_) {
            last_ = now;
            if (count_ < minimum_frames_) ++count_;
        }
        return count_ == minimum_frames_ && now - first_ >= dwell_ticks_;
    }

    void reset() { count_ = 0; }

private:
    static constexpr std::uint8_t minimum_frames_ = 5;
    std::uint32_t dwell_ticks_, gap_ticks_;
    std::uint32_t first_ = 0, last_ = 0;
    std::uint8_t count_ = 0;
};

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

    bool confirm_basic_mode() {
        if (!receiving_ || !ready_) return false;
        receiving_ = ready_ = false;
        // Retain the actual previous attempt time. Evidence replaces the
        // silence dwell, never the minimum command-to-command cooldown.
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
