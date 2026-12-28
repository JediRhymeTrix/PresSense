#pragma once

#include <cstdint>
#include <functional>
#include <optional>
#include <string>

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
