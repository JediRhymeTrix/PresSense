#include "windows_serial_transport.hpp"

namespace pressense::exact_serial {

using windows_serial_detail::Serial;
using windows_serial_detail::verify_capture_handle;

using calibrated::BridgeBoard;
using calibrated::BoardRule;

static HealthResult check_health_impl(const SelectHealthRoute& select, const ContinueHealth& allowed,
                                      BridgeBoard* ready_board, bool* compatible_alpha13 = nullptr) {
    try {
        Transaction transport;
        const auto selected = negotiate(transport, select, allowed, ready_board
            ? BoardRule::observe_supported_setup_board : BoardRule::require_expected);
        if (!selected) return allowed() ? HealthResult::unavailable : HealthResult::revoked;
        BridgeBoard verified = BridgeBoard::unknown;
        bool alpha13 = false;
        const auto result = [&]() {
            Serial serial(transport, allowed);
            std::optional<calibrated::HealthProof> rejection;
            if (!verify_capture_handle(serial, selected->port.c_str(), selected->board.c_str(),
                                       selected->firmware.c_str(), {}, ready_board ? &verified : nullptr,
                                       ready_board ? &rejection : nullptr,
                                       compatible_alpha13 ? &alpha13 : nullptr)) {
                if (!serial.current()) return HealthResult::revoked;
                if (rejection == calibrated::HealthProof::firmware_mismatch) return HealthResult::firmware_mismatch;
                if (rejection == calibrated::HealthProof::radar_waiting) return HealthResult::radar_waiting;
                if (rejection == calibrated::HealthProof::board_mismatch) return HealthResult::board_mismatch;
                return HealthResult::bridge_unverified;
            }

            // Discard the proof read. Require two extra engineering reports
            // on the same exact HANDLE after board/firmware attestation.
            const auto observed = GetTickCount64();
            constexpr std::uint64_t connection_epoch = 1; // one held transaction in this worker
            calibrated::FreshSetupRadar fresh(connection_epoch, observed);
            while (serial.current() && GetTickCount64() - observed < calibrated::FreshSetupRadar::timeout_ms
                   && !fresh.ready()) {
                auto bytes = serial.pending() ? std::nullopt : serial.begin();
                if (!bytes) {
                    const auto ready = WaitForSingleObject(serial.signal(), 25);
                    if (ready == WAIT_TIMEOUT) continue;
                    if (ready != WAIT_OBJECT_0) return HealthResult::unavailable;
                    bytes = serial.finish();
                }
                const auto received = GetTickCount64();
                if (!serial.current()) break;
                fresh.receive(connection_epoch, received, *bytes);
            }
            if (!serial.current()) return HealthResult::revoked;
            return fresh.ready() ? HealthResult::ready : HealthResult::no_fresh_reports;
        }();
        if (!transport.intact() || !allowed()) return HealthResult::revoked;
        if (ready_board && result == HealthResult::ready) *ready_board = verified;
        if (compatible_alpha13 && result == HealthResult::ready) *compatible_alpha13 = alpha13;
        return result;
    } catch (...) {
        return HealthResult::unavailable;
    }
}

HealthResult check_health(const SelectHealthRoute& select, const ContinueHealth& allowed) {
    return check_health_impl(select, allowed, nullptr);
}

} // namespace pressense::exact_serial

namespace {
template <std::size_t N>
bool ascii_label(const char (&value)[N], std::uint32_t length) noexcept {
    if (length == 0 || length > N) return false;
    for (std::uint32_t i = 0; i < length; ++i) {
        if (value[i] <= 32 || value[i] > 126) return false;
    }
    return true;
}

std::uint32_t check_from_abi(
    void* context, PressensePrivateHealthResolve resolve, PressensePrivateHealthAllowed allowed, std::uint32_t* board, bool setup_compat = false) noexcept {
    using namespace pressense::exact_serial;
    if (!resolve || !allowed) return static_cast<std::uint32_t>(HealthResult::unavailable);
    try {
        BridgeBoard observed = BridgeBoard::unknown;
        bool alpha13 = false;
        const auto status = check_health_impl([&]() -> std::optional<HealthSelection> {
            PressensePrivateHealthRoute route{};
            if (resolve(context, &route) != 1 ||
                route.interface_path_units == 0 || route.interface_path_units > 512 ||
                !ascii_label(route.port, route.port_bytes) ||
                (!(board && route.board_bytes == 0) && !ascii_label(route.board, route.board_bytes)) ||
                !ascii_label(route.firmware, route.firmware_bytes)) return std::nullopt;
            std::wstring path;
            path.reserve(route.interface_path_units);
            for (std::uint32_t i = 0; i < route.interface_path_units; ++i) {
                if (route.interface_path[i] == 0) return std::nullopt;
                path.push_back(static_cast<wchar_t>(route.interface_path[i]));
            }
            return HealthSelection{std::move(path), std::string(route.port, route.port_bytes),
                std::string(route.board, route.board_bytes), std::string(route.firmware, route.firmware_bytes)};
        }, [&] { return allowed(context) == 1; }, board ? &observed : nullptr, setup_compat ? &alpha13 : nullptr);
        if (board && status == HealthResult::ready) {
            if (observed == BridgeBoard::unknown) return static_cast<std::uint32_t>(HealthResult::bridge_unverified);
            *board = alpha13 && observed == BridgeBoard::esp32s3 ? 3u : static_cast<std::uint32_t>(observed);
        }
        return static_cast<std::uint32_t>(status);
    } catch (...) {
        return static_cast<std::uint32_t>(HealthResult::unavailable);
    }
}

} // namespace

extern "C" std::uint32_t pressense_private_windows_check_health(
    void* context, PressensePrivateHealthResolve resolve, PressensePrivateHealthAllowed allowed) noexcept {
    return check_from_abi(context, resolve, allowed, nullptr);
}

extern "C" std::uint32_t pressense_private_windows_check_health_observe_board(
    void* context, PressensePrivateHealthResolve resolve, PressensePrivateHealthAllowed allowed,
    std::uint32_t* board) noexcept {
    if (!board) return static_cast<std::uint32_t>(pressense::exact_serial::HealthResult::unavailable);
    *board = 0;
    return check_from_abi(context, resolve, allowed, board);
}

extern "C" std::uint32_t pressense_private_windows_check_setup_compatible(
    void* context, PressensePrivateHealthResolve resolve, PressensePrivateHealthAllowed allowed,
    std::uint32_t* board_version) noexcept {
    if (!board_version) return static_cast<std::uint32_t>(pressense::exact_serial::HealthResult::unavailable);
    *board_version = 0;
    return check_from_abi(context, resolve, allowed, board_version, true);
}
