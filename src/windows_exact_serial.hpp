#pragma once

#include <windows.h>
#include <cfgmgr32.h>

#include <atomic>
#include <cstdint>
#include <memory>
#include <new>
#include <string>
#include <string_view>

namespace pressense::exact_serial {

// Internal dependency seam only; no path supplied by UI, argv or legacy COM code.
// A transaction belongs to one owner worker, never to the callback thread.
struct Api {
    virtual ~Api() = default;
    virtual bool watch_interfaces(std::atomic_bool&, HCMNOTIFICATION&) noexcept = 0;
    virtual HANDLE open(const wchar_t*) noexcept = 0;
    virtual bool watch_handle(HANDLE, std::atomic_bool&, HCMNOTIFICATION&) noexcept = 0;
    virtual bool unwatch(HCMNOTIFICATION) noexcept = 0;
    virtual void close(HANDLE) noexcept = 0;
};

Api& windows_api() noexcept;

struct CompletionApi {
    virtual ~CompletionApi() = default;
    virtual void request_cancel(HANDLE, OVERLAPPED&) noexcept = 0;
    virtual bool wait_terminal(HANDLE, OVERLAPPED&, DWORD wait_ms) noexcept = 0;
};

CompletionApi& windows_completion_api() noexcept;
// A failed API completion query is not itself terminal evidence.
bool completion_proven(const OVERLAPPED&, DWORD status) noexcept;

// Attach only to one already-submitted pending operation on the worker's exact
// handle, with a private manual-reset event. The caller still owns the handle,
// event and all I/O storage. False means retain everything (including the
// exclusive route lease), not close, free, restart, or treat the job as retired.
class CompletionDrain {
public:
    static constexpr DWORD max_slice_ms = 100;

    CompletionDrain(HANDLE handle, OVERLAPPED& operation,
                    CompletionApi& api = windows_completion_api()) noexcept
        : handle_(handle), operation_(operation), api_(api) {}
    CompletionDrain(const CompletionDrain&) = delete;
    CompletionDrain& operator=(const CompletionDrain&) = delete;

    bool advance(DWORD budget_ms) noexcept;
    bool confirmed() const noexcept { return confirmed_; }

private:
    HANDLE handle_;
    OVERLAPPED& operation_;
    CompletionApi& api_;
    bool requested_ = false;
    bool confirmed_ = false;
};

class Transaction {
public:
    explicit Transaction(Api& api = windows_api()) noexcept : api_(api) {}
    ~Transaction();
    Transaction(const Transaction&) = delete;
    Transaction& operator=(const Transaction&) = delete;

    // Arm before the trusted present catalogue snapshot. Then supply its original,
    // unmodified UTF-16 interface path. Caller must independently verify that its
    // unique serial-backed row and owner authorization are still current.
    bool begin() noexcept;
    bool open_exact(const std::wstring& interface_path) noexcept;

    // Only use synchronously within the owning worker, with no unmanaged I/O.
    // For overlapped reads/writes, consume terminal completion/cancellation before
    // destroying this transaction or freeing the caller's OVERLAPPED/buffer.
    HANDLE borrow_if_live() const noexcept;
    bool intact() const noexcept { return lost_ && !lost_->load(std::memory_order_acquire); }

private:
    Api& api_;
    std::unique_ptr<std::atomic_bool> lost_{new (std::nothrow) std::atomic_bool(false)};
    void unwatch(HCMNOTIFICATION registration) noexcept;
    bool retain_callback_flag_ = false;
    bool began_ = false;
    bool tried_open_ = false;
    HANDLE handle_ = INVALID_HANDLE_VALUE;
    HCMNOTIFICATION interfaces_ = nullptr;
    HCMNOTIFICATION handle_watch_ = nullptr;
};

// A class-only receipt for the owner source-save worker. This deliberately
// exposes no port/open API. Watch before catalogue capture, retain through
// prefs CAS, and check immediately before mutation (after prefs lock/revision).
class InterfaceWatch {
public:
    explicit InterfaceWatch(Api& api = windows_api()) noexcept : transaction_(api) {}
    bool begin() noexcept {
        if (armed_) return false;
        armed_ = transaction_.begin();
        return armed_;
    }
    bool current() const noexcept { return armed_ && transaction_.intact(); }

private:
    Transaction transaction_;
    bool armed_ = false;
};

} // namespace pressense::exact_serial

// In-process static-link ABI only. A non-null receipt is owned by one worker;
// release once, never query concurrently with release. No enumeration or access
// to a serial device takes place. Notifications are not an atomic PnP snapshot.
extern "C" void* pressense_private_windows_watch_serial_interfaces() noexcept;
extern "C" std::uint32_t pressense_private_windows_serial_interfaces_current(const void*) noexcept;
extern "C" void pressense_private_windows_unwatch_serial_interfaces(void*) noexcept;
