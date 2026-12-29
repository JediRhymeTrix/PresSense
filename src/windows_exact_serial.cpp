#include "windows_exact_serial.hpp"


namespace pressense::exact_serial {
namespace {
constexpr GUID com_class{0x86e0d1e0, 0x8089, 0x11d0, {0x9c, 0xe4, 0x08, 0x00, 0x3e, 0x30, 0x1f, 0x73}};

DWORD CALLBACK change(HCMNOTIFICATION, void* context, CM_NOTIFY_ACTION action,
                      PCM_NOTIFY_EVENT_DATA, DWORD) noexcept {
    switch (action) {
    case CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL:
    case CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL:
    case CM_NOTIFY_ACTION_DEVICEQUERYREMOVE:
    case CM_NOTIFY_ACTION_DEVICEQUERYREMOVEFAILED:
    case CM_NOTIFY_ACTION_DEVICEREMOVEPENDING:
    case CM_NOTIFY_ACTION_DEVICEREMOVECOMPLETE:
        static_cast<std::atomic_bool*>(context)->store(true, std::memory_order_release);
        break;
    default:
        break;
    }
    // Never veto removal or do blocking cleanup in the PnP callback.
    return ERROR_SUCCESS;
}

class WindowsApi final : public Api {
public:
    bool watch_interfaces(std::atomic_bool& lost, HCMNOTIFICATION& registration) noexcept override {
        if (disabled_.load(std::memory_order_acquire)) return false;
        CM_NOTIFY_FILTER filter{};
        filter.cbSize = sizeof(filter);
        filter.FilterType = CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE;
        filter.u.DeviceInterface.ClassGuid = com_class;
        return CM_Register_Notification(&filter, &lost, change, &registration) == CR_SUCCESS;
    }

    HANDLE open(const wchar_t* path) noexcept override {
        return CreateFileW(path, GENERIC_READ | GENERIC_WRITE, 0, nullptr,
                           OPEN_EXISTING, FILE_FLAG_OVERLAPPED, nullptr);
    }

    bool watch_handle(HANDLE handle, std::atomic_bool& lost, HCMNOTIFICATION& registration) noexcept override {
        if (disabled_.load(std::memory_order_acquire)) return false;
        CM_NOTIFY_FILTER filter{};
        filter.cbSize = sizeof(filter);
        filter.FilterType = CM_NOTIFY_FILTER_TYPE_DEVICEHANDLE;
        filter.u.DeviceHandle.hTarget = handle;
        return CM_Register_Notification(&filter, &lost, change, &registration) == CR_SUCCESS;
    }

    bool unwatch(HCMNOTIFICATION registration) noexcept override {
        if (CM_Unregister_Notification(registration) == CR_SUCCESS) return true;
        // Never reuse this backend after an OS failure to drain a registration.
        disabled_.store(true, std::memory_order_release);
        return false;
    }

    void close(HANDLE handle) noexcept override { CloseHandle(handle); }

private:
    std::atomic_bool disabled_{false};
};

class WindowsCompletionApi final : public CompletionApi {
public:
    void request_cancel(HANDLE handle, OVERLAPPED& operation) noexcept override {
        // Even ERROR_NOT_FOUND can race completion. Never classify from the
        // cancellation return; only the completion query can retire storage.
        (void)CancelIoEx(handle, &operation);
    }

    bool wait_terminal(HANDLE handle, OVERLAPPED& operation, DWORD wait_ms) noexcept override {
        DWORD discarded = 0;
        if (GetOverlappedResultEx(handle, &operation, &discarded, wait_ms, FALSE)) return true;
        return completion_proven(operation, GetLastError());
    }
};

bool starts_ascii_folded(std::wstring_view value, std::wstring_view upper) noexcept {
    if (value.size() < upper.size()) return false;
    for (size_t i = 0; i < upper.size(); ++i) {
        const auto c = value[i];
        const auto folded = c >= L'a' && c <= L'z' ? static_cast<wchar_t>(c - L'a' + L'A') : c;
        if (folded != upper[i]) return false;
    }
    return true;
}

bool is_presense_serial_interface(std::wstring_view path) noexcept {
    constexpr std::wstring_view prefix = LR"(\\?\USB#VID_303A&PID_1001&MI_)";
    constexpr std::wstring_view suffix = L"#{86E0D1E0-8089-11D0-9CE4-08003E301F73}";
    if (path.size() <= prefix.size() + suffix.size() || path.size() > 512
        || !starts_ascii_folded(path, prefix)
        || !starts_ascii_folded(path.substr(path.size() - suffix.size()), suffix)) return false;
    const auto rest = path.substr(prefix.size(), path.size() - prefix.size() - suffix.size());
    // Constrain input to the exact Windows native USB/COM interface namespace.
    // This is not authenticity; only a trusted catalogue receipt can authorize it.
    for (auto c : rest) {
        if (!((c >= L'A' && c <= L'Z') || (c >= L'a' && c <= L'z')
              || (c >= L'0' && c <= L'9') || c == L'&' || c == L'#' || c == L'_'
              || c == L'-' || c == L'.')) return false;
    }
    return true;
}
} // namespace

Api& windows_api() noexcept {
    static WindowsApi api;
    return api;
}

CompletionApi& windows_completion_api() noexcept {
    static WindowsCompletionApi api;
    return api;
}

bool completion_proven(const OVERLAPPED& operation, DWORD status) noexcept {
    if (status == WAIT_TIMEOUT || status == WAIT_IO_COMPLETION || status == ERROR_IO_PENDING
        || status == ERROR_IO_INCOMPLETE || status == ERROR_INVALID_HANDLE
        || status == ERROR_INVALID_PARAMETER) return false;
    // Confirm status in the actual submitted OVERLAPPED, not just the API error.
    return HasOverlappedIoCompleted(&operation);
}

bool CompletionDrain::advance(DWORD budget_ms) noexcept {
    if (confirmed_ || !handle_ || handle_ == INVALID_HANDLE_VALUE
        || !operation_.hEvent || operation_.hEvent == INVALID_HANDLE_VALUE) return confirmed_;
    if (!requested_) {
        requested_ = true;
        api_.request_cancel(handle_, operation_);
    }
    confirmed_ = api_.wait_terminal(handle_, operation_,
                                    budget_ms > max_slice_ms ? max_slice_ms : budget_ms);
    return confirmed_;
}

Transaction::~Transaction() {
    if (handle_watch_) unwatch(handle_watch_);
    if (handle_ != INVALID_HANDLE_VALUE) api_.close(handle_);
    if (interfaces_) unwatch(interfaces_);
    if (retain_callback_flag_) (void)lost_.release(); // OS may still own the callback context.
}

void Transaction::unwatch(HCMNOTIFICATION registration) noexcept {
    if (!api_.unwatch(registration)) retain_callback_flag_ = true;
}

bool Transaction::begin() noexcept {
    if (began_ || !lost_) return false;
    began_ = true;
    if (!api_.watch_interfaces(*lost_, interfaces_) || !interfaces_) {
        lost_->store(true, std::memory_order_release);
    }
    return intact();
}

bool Transaction::open_exact(const std::wstring& path) noexcept {
    if (!interfaces_ || tried_open_) return false;
    tried_open_ = true;
    if (!intact() || !is_presense_serial_interface(path)) return false;
    handle_ = api_.open(path.c_str());
    if (handle_ == INVALID_HANDLE_VALUE) return false;
    if (!intact() || !api_.watch_handle(handle_, *lost_, handle_watch_) || !handle_watch_ || !intact()) {
        if (handle_watch_) unwatch(handle_watch_);
        handle_watch_ = nullptr;
        api_.close(handle_);
        handle_ = INVALID_HANDLE_VALUE;
        return false;
    }
    return true;
}

HANDLE Transaction::borrow_if_live() const noexcept {
    return handle_watch_ && intact() ? handle_ : INVALID_HANDLE_VALUE;
}

} // namespace pressense::exact_serial

extern "C" void* pressense_private_windows_watch_serial_interfaces() noexcept {
    using pressense::exact_serial::InterfaceWatch;
    std::unique_ptr<InterfaceWatch> watcher(new (std::nothrow) InterfaceWatch);
    if (!watcher || !watcher->begin() || !watcher->current()) return nullptr;
    return watcher.release();
}

extern "C" std::uint32_t pressense_private_windows_serial_interfaces_current(const void* receipt) noexcept {
    return receipt && static_cast<const pressense::exact_serial::InterfaceWatch*>(receipt)->current() ? 1u : 0u;
}

extern "C" void pressense_private_windows_unwatch_serial_interfaces(void* receipt) noexcept {
    delete static_cast<pressense::exact_serial::InterfaceWatch*>(receipt);
}
