#include "windows_exact_tune.hpp"
#include "windows_exact_tune_wire.hpp"
#include "windows_serial_transport.hpp"

namespace {
using namespace pressense;
using namespace pressense::exact_serial;
using namespace pressense::verified_preview;
using windows_serial_detail::Serial;
using windows_serial_detail::system_error;

template<std::size_t N>
bool ascii_label(const char (&text)[N], std::uint32_t size) {
    return size > 0 && size <= N &&
        std::all_of(text, text + size, [](char c) { return c > 32 && c <= 126; });
}

std::optional<HealthSelection> resolve_route(void* ctx, PressensePrivateHealthResolve resolve) {
    PressensePrivateHealthRoute route{};
    if (resolve(ctx, &route) != 1 || !route.interface_path_units || route.interface_path_units > 512 ||
        !ascii_label(route.port, route.port_bytes) || !ascii_label(route.board, route.board_bytes)
        || !ascii_label(route.firmware, route.firmware_bytes)) return std::nullopt;
    std::wstring path;
    path.reserve(route.interface_path_units);
    for (std::uint32_t i = 0; i < route.interface_path_units; ++i) {
        if (!route.interface_path[i]) return std::nullopt;
        path.push_back(static_cast<wchar_t>(route.interface_path[i]));
    }
    return HealthSelection{std::move(path), {route.port, route.port_bytes},
        {route.board, route.board_bytes}, {route.firmware, route.firmware_bytes}};
}
} // namespace

extern "C" std::uint32_t pressense_private_windows_run_exact_tune(
    void* ctx, PressensePrivateHealthResolve resolve, PressensePrivateHealthAllowed keep,
    std::uint64_t epoch, PressensePrivateTuneEmit sink) noexcept {
    if (!resolve || !keep || !epoch || !sink) return 2;
    try {
        bool revoked = false;
        const ContinueHealth allowed = [&] {
            if (!revoked && keep(ctx) != 1) revoked = true;
            return !revoked;
        };
        if (!allowed()) return 2;
        Transaction transport;
        const auto selected = negotiate(transport, [&] { return resolve_route(ctx, resolve); }, allowed);
        if (!selected) return 2;
        Serial serial(transport, allowed);
        if (!windows_serial_detail::verify_capture_handle(serial, selected->port.c_str(),
                selected->board.c_str(), selected->firmware.c_str(), [&] { return !allowed(); })) return 2;

        bool sink_closed = false;
        auto send = [&](std::uint64_t at, WireEvent event, const Sample* sample = nullptr) {
            if (sink_closed || !allowed()) return SinkResult::stop;
            const auto line = ps2_line(epoch, at, event, sample);
            if (!line.used || !allowed() || (event != WireEvent::lost && !serial.current()))
                return SinkResult::stop;
            const auto reply = sink(ctx, line.bytes.data(), static_cast<std::uint32_t>(line.used));
            if (reply == 1) return SinkResult::accept;
            if (reply == 2 && event == WireEvent::sample) return SinkResult::drop;
            sink_closed = true;
            return SinkResult::stop;
        };
        auto read_batch = [&](auto&& consume, unsigned long wait_ms) {
            if (!serial.pending()) {
                if (const auto bytes = serial.begin()) { consume(*bytes); return; }
            }
            const auto status = WaitForSingleObject(serial.signal(), wait_ms);
            if (status == WAIT_TIMEOUT) return;
            if (status != WAIT_OBJECT_0) system_error("waiting for exact Tune report");
            consume(serial.finish());
        };
        std::uint64_t last = 0;
        bool attached = false;
        try {
            const auto result = stream([&] { return serial.current(); }, [&] { return !allowed() || sink_closed; },
                [] { return GetTickCount64(); }, read_batch,
                [&](auto at) { attached = send(at, WireEvent::attached) == SinkResult::accept; return attached; },
                [&](auto at, const Sample& sample, auto verified_at, bool first) {
                    if (last && (at <= last || at - last < 125)) return SinkResult::drop;
                    if (!serial.current()) return SinkResult::stop;
                    if (first && GetTickCount64() - verified_at >= first_report_ms) return SinkResult::drop;
                    const auto sent = send(at, WireEvent::sample, &sample);
                    if (sent == SinkResult::accept) last = at;
                    return sent;
                });
            if (result == Result::route_lost || result == Result::first_report_timeout) {
                if (attached) (void)send(GetTickCount64(), WireEvent::lost);
                return 2;
            }
            return result == Result::sink_closed && !attached ? 2 : 0;
        } catch (...) {
            if (attached) (void)send(GetTickCount64(), WireEvent::lost);
            return 2;
        }
    } catch (...) {
        return 2;
    }
}
