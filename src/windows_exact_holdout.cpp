#include "windows_exact_holdout.hpp"
#include "windows_exact_holdout_stream.hpp"
#include "windows_serial_transport.hpp"

namespace {
using namespace pressense;
using namespace pressense::exact_serial;
using namespace pressense::verified_holdout;
using windows_serial_detail::Serial;
using windows_serial_detail::system_error;

template<std::size_t N>
bool short_ascii(const char (&text)[N], std::uint32_t size) {
    return size > 0 && size <= N &&
        std::all_of(text, text + size, [](char c) { return c > 32 && c <= 126; });
}

std::optional<HealthSelection> held_route(void* ctx, PressensePrivateHealthResolve resolve) {
    PressensePrivateHealthRoute route{};
    if (resolve(ctx, &route) != 1 || !route.interface_path_units || route.interface_path_units > 512
        || !short_ascii(route.port, route.port_bytes) || !short_ascii(route.board, route.board_bytes)
        || !short_ascii(route.firmware, route.firmware_bytes)) return std::nullopt;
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

extern "C" std::uint32_t pressense_private_windows_run_exact_holdout(
    void* ctx, PressensePrivateHealthResolve resolve, PressensePrivateHoldoutControl control,
    std::uint64_t epoch, PressensePrivateHoldoutEmit sink) noexcept {
    if (!resolve || !control || !epoch || !sink) return 2;
    try {
        Action action = Action::running;
        auto state = [&] {
            if (action != Action::revoked) {
                const auto input = control(ctx);
                if (input == 2) action = Action::finish;
                else if (input != 1 || action == Action::finish) action = Action::revoked;
            }
            return action;
        };
        const ContinueHealth starting = [&] { return state() == Action::running; };
        StartupGate startup;
        const ContinueHealth allowed = [&] { return startup.allowed(state()); };
        if (!starting()) return 2;
        Transaction transport;
        const auto selected = negotiate(transport, [&] { return held_route(ctx, resolve); }, starting);
        if (!selected) return 2;

        bool accepted_finished = false;
        {
            Serial serial(transport, allowed);
            if (!starting() || !windows_serial_detail::verify_capture_handle(serial, selected->port.c_str(),
                    selected->board.c_str(), selected->firmware.c_str(), [&] { return !starting(); })) return 2;
            if (!serial.current() || !startup.complete(state())) return 2;
            bool sink_closed = false;
            bool attached = false;
            auto send = [&](std::uint64_t at, Kind kind, std::span<const std::uint8_t> bytes) {
                if (sink_closed || !allowed()) return Delivery::refused;
                if (kind != Kind::lost) {
                    const auto required = kind == Kind::finished ? Action::finish : Action::running;
                    if (!serial.current()) return Delivery::refused;
                    const auto now_state = state();
                    if (kind == Kind::engineering && now_state == Action::finish) return Delivery::stopped_before_publish;
                    if (now_state != required) return Delivery::refused;
                }
                if (sink(ctx, epoch, at, static_cast<std::uint32_t>(kind),
                        bytes.data(), static_cast<std::uint32_t>(bytes.size())) != 1) {
                    sink_closed = true;
                    return Delivery::refused;
                }
                if (kind == Kind::attached) attached = true;
                return allowed() && (kind == Kind::lost || serial.current()) ? Delivery::accepted : Delivery::refused;
            };
            const auto read_batch = [&](auto&& consume, unsigned long wait_ms) {
                if (!starting() || !serial.current()) return;
                if (!serial.pending()) {
                    if (const auto bytes = serial.begin()) { consume(*bytes); return; }
                }
                const auto ready = WaitForSingleObject(serial.signal(), wait_ms);
                if (ready == WAIT_TIMEOUT) return;
                if (ready != WAIT_OBJECT_0) system_error("waiting for exact Holdout report");
                if (starting() && serial.current()) consume(serial.finish());
            };
            try {
                const auto result = capture([&] { return serial.current(); }, state,
                    [] { return GetTickCount64(); }, read_batch, send);
                if (result == Result::lost && attached) (void)send(GetTickCount64(), Kind::lost, {});
                accepted_finished = result == Result::finished;
            } catch (...) {
                if (attached) (void)send(GetTickCount64(), Kind::lost, {});
            }
        } // All pending borrowed-serial buffers drain before releasing the exact handle.
        return accepted_finished && transport.intact() && state() == Action::finish ? 0 : 2;
    } catch (...) {
        return 2;
    }
}
