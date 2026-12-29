#pragma once

#include "radar.hpp"

namespace pressense::verified_holdout {

enum class Action { running, finish, revoked };
// Finish cannot keep a serial handle usable during setup or proof.
// Set only by the caller after the nonce/engineering proof is ready.
class StartupGate {
public:
    bool allowed(Action action) const noexcept {
        return action == Action::running || (verified_ && action == Action::finish);
    }
    bool complete(Action action) noexcept {
        if (action != Action::running || verified_) return false;
        verified_ = true;
        return true;
    }
private:
    bool verified_ = false;
};

enum class Kind : std::uint32_t { attached = 1, engineering = 2, finished = 3, lost = 4 };
enum class Delivery { accepted, stopped_before_publish, refused };
enum class Result { finished, revoked, lost, rejected };
inline constexpr std::uint64_t first_limit_ms = 1500;
inline constexpr std::uint64_t capture_limit_ms = 30 * 60 * 1000;
inline constexpr std::uint32_t frame_limit = 49'900;

// One fresh parser AFTER attestation, never share with or thin out preview.
// All bytes in an accepted envelope reach the sink synchronously and unmodified.
template<class Current, class Control, class Clock, class Read, class Emit>
Result capture(Current current, Control control, Clock clock, Read read_batch, Emit emit) {
    if (control() != Action::running || !current()) return Result::revoked;
    const auto started = clock();
    if (emit(started, Kind::attached, std::span<const std::uint8_t>{}) != Delivery::accepted) return Result::rejected;
    RadarParser parser;
    std::uint32_t count = 0;
    for (;;) {
        const auto action = control();
        if (action == Action::revoked) return Result::revoked;
        if (!current()) return Result::lost;
        const auto now = clock();
        if (now < started || now - started >= capture_limit_ms || count >= frame_limit ||
            (count == 0 && now - started >= first_limit_ms)) return Result::lost;
        if (action == Action::finish) {
            if (!count) return Result::rejected;
            if (control() != Action::finish || !current()) return Result::revoked;
            if (emit(now, Kind::finished, std::span<const std::uint8_t>{}) != Delivery::accepted) return Result::rejected;
            return control() == Action::finish && current() ? Result::finished : Result::revoked;
        }

        std::optional<Result> failure;
        read_batch([&](std::span<const std::uint8_t> bytes) {
            if (control() != Action::running) return;
            for (auto byte : bytes) {
                const auto report = parser.push(byte);
                if (!report) continue;
                const auto at = clock();
                // This parser starts after the proof batch is discarded.
                // Same-millisecond serial reports are legal in native replay;
                // never drop them. A backwards clock fails the capture.
                if (at < started) { failure = Result::lost; return; }
                if (control() != Action::running) return;
                if (!current() || at - started >= capture_limit_ms || count >= frame_limit ||
                    (count == 0 && at - started >= first_limit_ms)) { failure = Result::lost; return; }
                if (report->wire.size() != 43 && report->wire.size() != 45) { failure = Result::rejected; return; }
                const auto sent = emit(at, Kind::engineering, report->wire);
                if (sent == Delivery::stopped_before_publish) return;
                if (sent != Delivery::accepted) { failure = Result::rejected; return; }
                if (control() == Action::revoked) { failure = Result::revoked; return; }
                if (!current()) { failure = Result::lost; return; }
                ++count;
            }
        }, 50UL);
        if (failure) return *failure;
    }
}

} // namespace pressense::verified_holdout
