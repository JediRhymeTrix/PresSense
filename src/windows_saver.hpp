#pragma once

#include "saver_status.hpp"
#include <windows.h>
#include <wtsapi32.h>

namespace pressense {

inline SaverStatus windows_saver_status() {
    const auto query = [](UINT action) -> std::optional<bool> {
        BOOL value = FALSE;
        if (!SystemParametersInfoW(action, 0, &value, 0)) return std::nullopt;
        return value != FALSE;
    };
    return {query(SPI_GETSCREENSAVEACTIVE), query(SPI_GETSCREENSAVERRUNNING),
            query(SPI_GETSCREENSAVESECURE)};
}

// Windows 10+ target. Never infer the lock state from secure-resume preferences.
inline SaverSession windows_saver_session() {
    WCHAR* bytes = nullptr;
    DWORD length = 0;
    if (!WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION,
                                     WTSSessionInfoEx, &bytes, &length))
        return SaverSession::unavailable;
    const auto* info = reinterpret_cast<const WTSINFOEXW*>(bytes);
    auto result = SaverSession::unavailable;
    if (info && length >= sizeof(*info) && info->Level == 1) {
        const auto& state = info->Data.WTSInfoExLevel1;
        if (state.SessionState == WTSActive) {
            if (state.SessionFlags == WTS_SESSIONSTATE_UNLOCK) result = SaverSession::unlocked;
            if (state.SessionFlags == WTS_SESSIONSTATE_LOCK) result = SaverSession::locked;
        }
    }
    WTSFreeMemory(bytes);
    return result;
}

} // namespace pressense
