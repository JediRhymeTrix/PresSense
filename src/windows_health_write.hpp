#pragma once

// Include after <windows.h> (or the standalone test's Win32 doubles).
#include <algorithm>
#include <array>
#include <atomic>
#include <cstdint>
#include <memory>
#include <new>
#include <span>
#include <string_view>
#include <utility>

namespace pressense {

// Owned by one Serial, driven only by its message loop. Does not own the COM handle.
class WindowsHealthWrite {
    static constexpr std::uint64_t budget_ms = 250;
    // Set only for the explicit inquiry. FILE_FLAG_OVERLAPPED still permits
    // synchronous WriteFile. COMMTIMEOUTS bounds the driver write operation,
    // not scheduling or the duration of an arbitrary driver/API stall.
    static constexpr DWORD write_ms = 100;
    static bool matches(HANDLE port, const COMMTIMEOUTS& expected) noexcept {
        COMMTIMEOUTS actual{};
        return GetCommTimeouts(port, &actual) &&
            actual.ReadIntervalTimeout == expected.ReadIntervalTimeout &&
            actual.ReadTotalTimeoutMultiplier == expected.ReadTotalTimeoutMultiplier &&
            actual.ReadTotalTimeoutConstant == expected.ReadTotalTimeoutConstant &&
            actual.WriteTotalTimeoutMultiplier == expected.WriteTotalTimeoutMultiplier &&
            actual.WriteTotalTimeoutConstant == expected.WriteTotalTimeoutConstant;
    }

    using Gate = bool (*)(const void*) noexcept;
    bool arm_com_timeout(Gate admit, const void* scope) noexcept {
        COMMTIMEOUTS saved{};
        if (!GetCommTimeouts(port_, &saved)) return false;
        // Serial owns this handle exclusively and initializes both to zero.
        if (saved.WriteTotalTimeoutMultiplier || saved.WriteTotalTimeoutConstant) return false;
        auto requested = saved;
        requested.WriteTotalTimeoutConstant = write_ms;
        if (admit && !admit(scope)) return false;
        if (SetCommTimeouts(port_, &requested) && matches(port_, requested)) return true;

        // A failed set may also have changed the policy. Do not allow further
        // reads unless the original five fields can be restored and verified.
        trusted_ = SetCommTimeouts(port_, &saved) && matches(port_, saved);
        return false;
    }

    // The agent owns one port. Even a driver that never completes cancellation
    // can strand at most one operation; later inquiries then fail closed.
    inline static std::atomic_flag occupied = ATOMIC_FLAG_INIT;

    struct Operation {
        OVERLAPPED io{};
        std::array<char, 14> bytes{};
        PTP_WAIT cleanup = nullptr;
        ~Operation() {
            if (cleanup) CloseThreadpoolWait(cleanup);
            if (io.hEvent) CloseHandle(io.hEvent);
            occupied.clear();
        }
        static void CALLBACK completed(PTP_CALLBACK_INSTANCE, void* context, PTP_WAIT, TP_WAIT_RESULT) noexcept {
            // One-shot wait. No Serial, file handle or session state is accessed here.
            delete static_cast<Operation*>(context);
        }
    };

    using Drain = void (*)(HANDLE, OVERLAPPED&) noexcept;
    using Terminal = bool (*)(const OVERLAPPED&, DWORD) noexcept;
    HANDLE port_;
    Drain confirmed_drain_ = nullptr;
    Terminal terminal_ = nullptr;
    std::unique_ptr<Operation> pending_;
    std::uint64_t started_ = 0;
    bool trusted_ = true;
    bool attempted_ = false;
    bool failed_ = false;

    void cancel() noexcept {
        if (!pending_) return;
        if (confirmed_drain_) {
            confirmed_drain_(port_, pending_->io);
            pending_.reset();
            return;
        }
        // CancelIoEx is a request, not completion (even ERROR_NOT_FOUND can race).
        // Keep the event, OVERLAPPED and bytes alive until the kernel signals.
        auto* op = pending_.release();
        CancelIoEx(port_, &op->io);
        SetThreadpoolWait(op->cleanup, op->io.hEvent, nullptr);
    }

    bool complete() noexcept {
        DWORD used = 0;
        const bool ok = GetOverlappedResult(port_, &pending_->io, &used, FALSE) != FALSE;
        if (!ok && confirmed_drain_ && (!terminal_ || !terminal_(pending_->io, GetLastError()))) {
            cancel(); // Uncertain completion retains the exact lease and buffers.
            return false;
        }
        pending_.reset(); // Only called after synchronous success or a signaled event.
        return ok && used == 14 && GetTickCount64() - started_ < budget_ms;
    }

public:
    explicit WindowsHealthWrite(HANDLE handle, Drain drain = nullptr, Terminal terminal = nullptr) noexcept
        : port_(handle), confirmed_drain_(drain), terminal_(terminal) {}
    ~WindowsHealthWrite() { cancel(); }
    WindowsHealthWrite(const WindowsHealthWrite&) = delete;
    WindowsHealthWrite& operator=(const WindowsHealthWrite&) = delete;

    bool trusted() const noexcept { return trusted_; }

    // The standalone SDK scratch-file smoke supplies a non-COM preparation.
    bool begin(std::span<const char, 14> packet, std::uint64_t now,
               bool (*prepare)(HANDLE) noexcept = nullptr,
               Gate admit = nullptr, const void* scope = nullptr) noexcept {
        if (attempted_) return false;
        attempted_ = true;
        constexpr std::string_view prefix = "PSH? ";
        if (!std::equal(prefix.begin(), prefix.end(), packet.begin()) || packet.back() != '\n' ||
            !std::all_of(packet.begin() + 5, packet.end() - 1, [](char c) {
                return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f');
            })) return false;
        if (occupied.test_and_set()) return false;
        std::unique_ptr<Operation> op(new (std::nothrow) Operation{});
        if (!op) { occupied.clear(); return false; }
        op->io.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        if (!op->io.hEvent) return false;
        op->cleanup = CreateThreadpoolWait(Operation::completed, op.get(), nullptr);
        if (!op->cleanup) return false;
        std::copy(packet.begin(), packet.end(), op->bytes.begin());
        started_ = now;
        // No timeout changes on legacy/recording handles. Leave the verified
        // write-only limit on this single-writer handle until Serial closes.
        if (!(prepare ? prepare(port_) : arm_com_timeout(admit, scope))) return false;
        if (GetTickCount64() - started_ > budget_ms - write_ms) return false;
        pending_ = std::move(op);
        if (admit && !admit(scope)) { pending_.reset(); return false; }
        if (WriteFile(port_, pending_->bytes.data(), 14, nullptr, &pending_->io)) return complete();
        if (GetLastError() == ERROR_IO_PENDING) {
            if (GetTickCount64() - started_ < budget_ms) return true;
            cancel(); // Submission itself consumed the budget. Caller sees false once.
            return false;
        }
        pending_.reset();
        return false;
    }

    HANDLE signal() const noexcept { return pending_ ? pending_->io.hEvent : nullptr; }

    DWORD limit(DWORD other, std::uint64_t now) const noexcept {
        if (!pending_) return other;
        const auto elapsed = now - started_;
        return elapsed >= budget_ms ? 0 : std::min(other, static_cast<DWORD>(budget_ms - elapsed));
    }

    void service(std::uint64_t now) noexcept {
        if (!pending_) return;
        const auto state = WaitForSingleObject(signal(), 0);
        if (state == WAIT_OBJECT_0) {
            failed_ = !complete() || now - started_ >= budget_ms;
        } else if (state != WAIT_TIMEOUT || now - started_ >= budget_ms) {
            failed_ = true;
            cancel();
        }
    }

    void invalidate() noexcept {
        if (pending_) { failed_ = true; cancel(); }
    }

    bool take_failure() noexcept {
        const bool failed = failed_;
        failed_ = false;
        return failed;
    }
};

} // namespace pressense
