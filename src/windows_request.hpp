#pragma once
#include <windows.h>
#include <wtsapi32.h>

namespace pressense {
class NativeRequest {
public:
    explicit NativeRequest(POWER_REQUEST_TYPE kind, const wchar_t* reason = L"PresSense detected presence") : kind_(kind), reason_(reason) {}
    ~NativeRequest() { (void)set(false); }
    NativeRequest(const NativeRequest&) = delete;
    NativeRequest& operator=(const NativeRequest&) = delete;

    bool set(bool enabled) {
        if (!enabled) {
            if (handle_ != INVALID_HANDLE_VALUE) {
                (void)PowerClearRequest(handle_, kind_);
                CloseHandle(handle_);
                handle_ = INVALID_HANDLE_VALUE;
            }
            return true;
        }
        if (handle_ != INVALID_HANDLE_VALUE) return true;
        REASON_CONTEXT context{};
        context.Version = POWER_REQUEST_CONTEXT_VERSION;
        context.Flags = POWER_REQUEST_CONTEXT_SIMPLE_STRING;
        context.Reason.SimpleReasonString = const_cast<wchar_t*>(reason_);
        handle_ = PowerCreateRequest(&context);
        if (handle_ == INVALID_HANDLE_VALUE) return false;
        if (PowerSetRequest(handle_, kind_)) return true;
        CloseHandle(handle_);
        handle_ = INVALID_HANDLE_VALUE;
        return false;
    }

private:
    const POWER_REQUEST_TYPE kind_;
    const wchar_t* reason_;
    HANDLE handle_ = INVALID_HANDLE_VALUE;
};

inline bool session_available(bool allow_locked) {
    WCHAR* bytes = nullptr;
    DWORD length = 0;
    if (!WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION,
                                     WTSSessionInfoEx, &bytes, &length)) return false;
    const auto* info = reinterpret_cast<const WTSINFOEXW*>(bytes);
    const bool available = info && length >= sizeof(*info) && info->Level == 1 &&
                          info->Data.WTSInfoExLevel1.SessionState == WTSActive &&
                          (info->Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_UNLOCK ||
                           (allow_locked && info->Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_LOCK));
    WTSFreeMemory(bytes);
    return available;
}

}
