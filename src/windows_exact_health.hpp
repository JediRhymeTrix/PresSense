#pragma once

#include "calibrated_health.hpp"
#include <algorithm>
#include <cstdint>
#include <functional>
#include <iterator>
#include <optional>
#include <string>
#include <utility>

namespace pressense {
class DesktopBridge;
namespace exact_serial {

// Owner-only result of a fresh positive USB catalog after the child arms
// device class notifications. interface_path is the untouched UTF-16
// symbolic link, not a COM alias or a path copied from renderer input.
struct HealthSelection {
    std::wstring interface_path;
    // Logical metadata labels for the existing firmware/radar proof only.
    std::string port, board, firmware;
};

enum class HealthResult : std::uint32_t {
    unavailable = 0, revoked = 1, bridge_unverified = 2, no_fresh_reports = 3, ready = 4,
    firmware_mismatch = 5, radar_waiting = 6, board_mismatch = 7
};
using SelectHealthRoute = std::function<std::optional<HealthSelection>()>;
// Frequent in the active read loop; cheap, nonblocking sticky scope
// check only. A trusted resolver does any catalog/interface work once.
using ContinueHealth = std::function<bool()>;

// Future private carrier entrypoints only. No public argv/COM fallback.
// Success comes from one opened HANDLE; caller must separately recheck
// the exact USB owner witness and retire the authenticated worker.
HealthResult check_health(const SelectHealthRoute&, const ContinueHealth&);
int record_verified(const SelectHealthRoute&, const ContinueHealth&, DesktopBridge&);
} // namespace exact_serial
} // namespace pressense

// Internal static-link ABI, not a CLI or renderer endpoint. A trusted worker
// supplies the callback context. Callback results must be exactly 1 to admit.
// Fields are counted without NUL; the native transport checks the actual path.
struct PressensePrivateHealthRoute {
    std::uint16_t interface_path[512];
    std::uint32_t interface_path_units;
    char port[16];
    std::uint32_t port_bytes;
    char board[16];
    std::uint32_t board_bytes;
    char firmware[48];
    std::uint32_t firmware_bytes;
};
using PressensePrivateHealthResolve = std::uint32_t (*)(void*, PressensePrivateHealthRoute*);
using PressensePrivateHealthAllowed = std::uint32_t (*)(void*);
extern "C" std::uint32_t pressense_private_windows_check_health(
    void*, PressensePrivateHealthResolve, PressensePrivateHealthAllowed) noexcept;

// Setup only: a zero-length expected board allows an exact, fresh PSH report
// for either supported board. Version matching and fresh radar are mandatory.
// Output: 0 unknown; 1 ESP32-C3; 2 ESP32-S3. Non-ready status always leaves 0.
extern "C" std::uint32_t pressense_private_windows_check_health_observe_board(
    void*, PressensePrivateHealthResolve, PressensePrivateHealthAllowed, std::uint32_t*) noexcept;

// Initial, no-firmware-write Setup only. Ready receipt is 1 C3 packaged,
// 2 S3 packaged, or 3 S3 with explicitly compatible alpha.13. All negatives emit 0.
extern "C" std::uint32_t pressense_private_windows_check_setup_compatible(
    void*, PressensePrivateHealthResolve, PressensePrivateHealthAllowed, std::uint32_t*) noexcept;

namespace pressense::exact_serial {
// Decode the counted fields returned by the trusted catalog callback. Only
// Setup may discover the board from the subsequent verified health exchange.
inline std::optional<HealthSelection> resolve_health_route(
    void* ctx, PressensePrivateHealthResolve resolve,
    calibrated::BoardRule rule = calibrated::BoardRule::require_expected) {
    PressensePrivateHealthRoute route{};
    const auto label = [](const auto& text, std::uint32_t size) {
        return size > 0 && size <= std::size(text) &&
            std::all_of(text, text + size, [](char c) { return c > 32 && c <= 126; });
    };
    if (resolve(ctx, &route) != 1 || !route.interface_path_units ||
        route.interface_path_units > std::size(route.interface_path) ||
        !label(route.port, route.port_bytes) ||
        (!(rule == calibrated::BoardRule::observe_supported_setup_board && !route.board_bytes) &&
            !label(route.board, route.board_bytes)) ||
        !label(route.firmware, route.firmware_bytes)) return std::nullopt;
    std::wstring path;
    path.reserve(route.interface_path_units);
    for (std::uint32_t i = 0; i < route.interface_path_units; ++i) {
        if (!route.interface_path[i]) return std::nullopt;
        path.push_back(static_cast<wchar_t>(route.interface_path[i]));
    }
    return HealthSelection{std::move(path), {route.port, route.port_bytes},
        {route.board, route.board_bytes}, {route.firmware, route.firmware_bytes}};
}
} // namespace pressense::exact_serial
