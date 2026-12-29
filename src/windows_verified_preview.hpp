#pragma once

#include "radar.hpp"

#include <algorithm>
#include <span>

namespace pressense::verified_preview {

inline constexpr std::uint64_t first_report_ms = 1500;
enum class SinkResult { accept, drop, stop };
enum class Result { stopped, route_lost, first_report_timeout, sink_closed };

// All byte data stays inside the serial worker; adapters get decoded samples.
// `read_batch` uses the already-verified transport and must not reopen it.
template<class Current, class Stop, class Clock, class Read, class Attach, class Frame>
Result stream(Current current, Stop stopping, Clock clock, Read read_batch, Attach attach, Frame frame) {
    const auto verified_at = clock();
    if (!current()) return Result::route_lost;
    if (!attach(verified_at)) return Result::sink_closed;
    RadarParser parser;
    bool awaiting_first = true;
    while (!stopping() && current()) {
        const auto elapsed = clock() - verified_at;
        if (awaiting_first && elapsed >= first_report_ms) return Result::first_report_timeout;
        const auto wait_ms = awaiting_first
            ? static_cast<unsigned long>(std::min<std::uint64_t>(100, first_report_ms - elapsed))
            : 100UL;
        bool closed = false;
        read_batch([&](std::span<const std::uint8_t> bytes) {
            const auto received = clock();
            if (stopping() || (awaiting_first &&
                (received <= verified_at || received - verified_at >= first_report_ms))) return;
            for (const auto byte : bytes) {
                if (const auto report = parser.push(byte)) {
                    const auto at = clock();
                    if (stopping() || (awaiting_first && at - verified_at >= first_report_ms)) return;
                    if (!current()) return;
                    const auto result = frame(at, report->sample, verified_at, awaiting_first);
                    if (result == SinkResult::stop) { closed = true; return; }
                    if (result == SinkResult::accept) awaiting_first = false;
                }
            }
        }, wait_ms);
        if (closed) return Result::sink_closed;
    }
    return current() ? Result::stopped : Result::route_lost;
}

} // namespace pressense::verified_preview
