#pragma once

// Internal shared Windows serial transport; no graphics/control dependencies.
#include "presence.hpp"
#include "calibrated_capture_proof.hpp"
#include "windows_exact_health.hpp"
#include "windows_exact_serial.hpp"
#include "windows_health_write.hpp"

#include <windows.h>
#include <algorithm>
#include <array>
#include <random>
#include <stdexcept>
#include <string_view>

namespace pressense::windows_serial_detail {

[[noreturn]] inline void system_error(const char* action) {
    throw std::runtime_error(std::string(action) + " (Win32 " + std::to_string(GetLastError()) + ")");
}

struct Handle {
    HANDLE value;
    explicit Handle(HANDLE handle) : value(handle) {}
    ~Handle() { if (value && value != INVALID_HANDLE_VALUE) CloseHandle(value); }
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
};

inline std::wstring port_path(const char* port) {
    const std::string_view name(port);
    unsigned index = 0;
    if (!name.starts_with("COM") || name.size() <= 3 || name.size() > 8 ||
        name[3] < '1' || name[3] > '9') {
        throw std::runtime_error("expected COM followed by a positive port number");
    }
    for (const char digit : name.substr(3)) {
        if (digit < '0' || digit > '9') throw std::runtime_error("invalid COM port");
        index = index * 10 + static_cast<unsigned>(digit - '0');
    }
    return L"\\\\.\\COM" + std::to_wstring(index);
}

inline HANDLE open_port(const std::wstring& device) {
    const auto handle = CreateFileW(device.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
                                    OPEN_EXISTING, FILE_FLAG_OVERLAPPED, nullptr);
    if (handle == INVALID_HANDLE_VALUE) system_error("opening USB COM port");
    return handle;
}

// Only for the isolated exact-serial child, never the GUI owner. A
// timed-out driver may retain the I/O object and its exclusive exact handle;
// it must not free a still-pending buffer or let a new route claim the lease.
inline void drain_exact_serial(HANDLE handle, OVERLAPPED& operation) noexcept {
    exact_serial::CompletionDrain drain(handle, operation);
    while (!drain.advance(exact_serial::CompletionDrain::max_slice_ms)) {
        Sleep(25);
    }
}

class Serial {
public:
    explicit Serial(const std::wstring& port)
        : port_(open_port(port)), handle_(port_.value), event(CreateEventW(nullptr, TRUE, FALSE, nullptr)) {
        configure();
    }

    Serial(exact_serial::Transaction& exact, const exact_serial::ContinueHealth& allowed)
        : port_(INVALID_HANDLE_VALUE), handle_(exact.borrow_if_live()), exact_(&exact), allowed_(&allowed),
          event(CreateEventW(nullptr, TRUE, FALSE, nullptr)) {
        configure();
    }

    bool current() const noexcept {
        if (handle_ == INVALID_HANDLE_VALUE) return false;
        if (!exact_) return true;
        try {
            return exact_->borrow_if_live() == handle_ && (*allowed_)();
        } catch (...) {
            return false;
        }
    }

private:
    void configure() {
        if (!current()) throw std::runtime_error("Verified USB route is no longer current");
        if (!event.value) system_error("creating serial event");

        DCB settings{};
        settings.DCBlength = sizeof(settings);
        if (!GetCommState(handle_, &settings)) system_error("reading COM settings");
        settings.BaudRate = CBR_115200;
        settings.ByteSize = 8;
        settings.Parity = NOPARITY;
        settings.StopBits = ONESTOPBIT;
        settings.fBinary = TRUE;
        settings.fParity = FALSE;
        settings.fOutxCtsFlow = FALSE;
        settings.fOutxDsrFlow = FALSE;
        settings.fDtrControl = DTR_CONTROL_DISABLE;
        settings.fRtsControl = RTS_CONTROL_DISABLE;
        settings.fDsrSensitivity = FALSE;
        settings.fOutX = FALSE;
        settings.fInX = FALSE;
        settings.fErrorChar = FALSE;
        settings.fNull = FALSE;
        settings.fAbortOnError = FALSE;
        COMMTIMEOUTS timeouts{};
        if (!current() || !SetCommState(handle_, &settings)
            || !current() || !SetCommTimeouts(handle_, &timeouts)) {
            system_error("configuring USB COM port");
        }
        operation_.hEvent = event.value;
        purge();
    }

public:
    ~Serial() {
        health_.invalidate();
        if (pending_) {
            if (exact_) drain_exact_serial(handle_, operation_);
            else {
                CancelIoEx(handle_, &operation_);
                DWORD discarded = 0;
                GetOverlappedResult(handle_, &operation_, &discarded, TRUE);
            }
        }
    }

    void purge() {
        health_.invalidate(); // Cancel only this inquiry, never abort or clear unrelated TX.
        if (!current() || !PurgeComm(handle_, PURGE_RXABORT | PURGE_RXCLEAR)) system_error("flushing USB input");
        if (pending_) {
            if (exact_) drain_exact_serial(handle_, operation_);
            else {
                DWORD discarded = 0;
                GetOverlappedResult(handle_, &operation_, &discarded, TRUE);
            }
            pending_ = false;
        }
        next_size_ = 1;
    }

    // Called only by the explicit learned-route attach path. True means
    // complete or queued, never proof of identity or a successful reply.
    bool begin_health_request(std::span<const char, 14> packet, Millis now) noexcept {
        return current() && health_.begin(packet, now, nullptr,
            [](const void* serial) noexcept { return static_cast<const Serial*>(serial)->current(); }, this);
    }
    // A failed inquiry is not proof that no bytes went out. Never retry on
    // this handle. Only a failed policy rollback also invalidates serial reads.
    bool health_transport_trusted() const noexcept { return health_.trusted(); }
    bool take_health_write_failure() noexcept {
        service_health_write();
        return health_.take_failure();
    }
    void service_health_write() noexcept {
        if (health_.signal()) health_.service(GetTickCount64());
    }
    HANDLE health_signal() const noexcept { return health_.signal(); }
    DWORD health_wait(DWORD other) const noexcept {
        return health_.signal() ? health_.limit(other, GetTickCount64()) : other;
    }

    HANDLE port() const { return handle_; }
    HANDLE signal() const { return event.value; }
    bool pending() const { return pending_; }

    // Start with a one-byte interruptible read. Drain the bytes already queued in a
    // second read, capped at a fixed buffer size, before waiting for the next byte.
    std::optional<std::span<const std::uint8_t>> begin() {
        if (!current()) throw std::runtime_error("Verified USB route changed");
        ResetEvent(event.value);
        DWORD used = 0;
        if (!current()) throw std::runtime_error("Verified USB route changed before reading");
        if (ReadFile(handle_, bytes_.data(), next_size_, &used, &operation_)) return complete(used);
        if (GetLastError() != ERROR_IO_PENDING) system_error("reading USB input");
        pending_ = true;
        return std::nullopt;
    }

    std::span<const std::uint8_t> finish() {
        DWORD used = 0;
        const auto success = GetOverlappedResult(handle_, &operation_, &used, FALSE);
        const auto error = success ? ERROR_SUCCESS : GetLastError();
        pending_ = !success && exact_ && !exact_serial::completion_proven(operation_, error);
        if (!success) { SetLastError(error); system_error("completing USB read"); }
        return complete(used);
    }

private:
    std::span<const std::uint8_t> complete(DWORD used) {
        if (!current()) throw std::runtime_error("Verified USB route changed");
        COMSTAT status{};
        DWORD errors = 0;
        if (!ClearCommError(handle_, &errors, &status)) system_error("checking USB input");
        if (used == 0 || errors != 0) throw std::runtime_error("USB read stopped or reported a line error");
        next_size_ = std::clamp<DWORD>(status.cbInQue, 1, static_cast<DWORD>(bytes_.size()));
        return {bytes_.data(), used};
    }

    Handle port_;
    HANDLE handle_;
    exact_serial::Transaction* exact_ = nullptr;
    const exact_serial::ContinueHealth* allowed_ = nullptr;
    WindowsHealthWrite health_{handle_, exact_ ? drain_exact_serial : nullptr,
        exact_ ? exact_serial::completion_proven : nullptr};
    Handle event;
    OVERLAPPED operation_{};
    std::array<std::uint8_t, 256> bytes_{};
    DWORD next_size_ = 1;
    bool pending_ = false;
};

// This runs on the already-owned exclusive Serial object. It never opens,
// resets or purges a device. A new connection must use a new nonce and proof.
inline bool verify_capture_handle(Serial& serial, const char* port, const char* board,
                                  const char* firmware, const std::function<bool()>& stopping,
                                  calibrated::BridgeBoard* observed = nullptr,
                                  std::optional<calibrated::HealthProof>* rejection = nullptr,
                                  bool* setup_alpha13 = nullptr) {
    if (setup_alpha13) *setup_alpha13 = false;
    if (rejection) rejection->reset();
    if (observed) *observed = calibrated::BridgeBoard::unknown;
    using pressense::calibrated::OwnedCaptureProof;
    std::array<char, 8> nonce{};
    std::random_device random;
    std::uniform_int_distribution<unsigned> nibble(0, 15);
    for (char& c : nonce) c = "0123456789abcdef"[nibble(random)];
    constexpr std::uint64_t epoch = 1; // one handle and one proof in this process
    const auto started = GetTickCount64();
    OwnedCaptureProof proof({port, port, board, firmware, epoch, observed
                                ? calibrated::BoardRule::observe_supported_setup_board
                                : calibrated::BoardRule::require_expected, setup_alpha13 != nullptr},
                            std::string_view(nonce.data(), nonce.size()), started);
    const auto request = proof.request(epoch, started);
    if (!request || !serial.begin_health_request(*request, started)) return false;
    while (proof.state() == OwnedCaptureProof::State::verifying && serial.current() && (!stopping || !stopping())) {
        const bool failed = serial.take_health_write_failure() || !serial.health_transport_trusted();
        proof.service(epoch, GetTickCount64(), failed ? OwnedCaptureProof::WriteStatus::failed :
            serial.health_signal() ? OwnedCaptureProof::WriteStatus::pending : OwnedCaptureProof::WriteStatus::complete);
        if (proof.state() != OwnedCaptureProof::State::verifying) break;
        if (!serial.pending()) {
            if (const auto data = serial.begin()) {
                (void)proof.receive(epoch, GetTickCount64(), *data);
                continue;
            }
        }
        const auto ready = WaitForSingleObject(serial.signal(), serial.health_wait(25));
        if (ready == WAIT_TIMEOUT) continue;
        if (ready != WAIT_OBJECT_0) system_error("waiting for verified radar data");
        (void)proof.receive(epoch, GetTickCount64(), serial.finish());
    }
    if (proof.state() != OwnedCaptureProof::State::ready || !serial.current()) {
        if (rejection && serial.current()) *rejection = proof.settled_rejection();
        return false;
    }
    if (observed) *observed = proof.verified_board();
    if (setup_alpha13) *setup_alpha13 = proof.verified_alpha13();
    return true;
}

} // namespace pressense::windows_serial_detail

namespace pressense::exact_serial {
inline std::optional<HealthSelection> negotiate(Transaction& transport, const SelectHealthRoute& select,
                                         const ContinueHealth& allowed,
                                         calibrated::BoardRule board_rule = calibrated::BoardRule::require_expected) {
    if (!allowed() || !transport.begin()) return std::nullopt;
    const auto selected = select(); // armed class watch precedes actual catalog/receipt
    if (!selected || !allowed() ||
        !calibrated::RadarHealthProbe::supports_route({selected->port, selected->port,
            selected->board, selected->firmware, 1, board_rule}) ||
        !transport.open_exact(selected->interface_path) || !allowed()) return std::nullopt;
    return selected;
}
} // namespace pressense::exact_serial
