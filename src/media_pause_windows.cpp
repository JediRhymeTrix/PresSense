#include "media_pause.hpp"
#include "windows_request.hpp"

#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Media.Control.h>

#include <chrono>
#include <vector>

namespace pressense {
namespace {

using namespace std::chrono;
using namespace winrt::Windows::Foundation;
using namespace winrt::Windows::Media::Control;

struct Apartment {
    Apartment() { winrt::init_apartment(winrt::apartment_type::multi_threaded); }
    ~Apartment() { winrt::uninit_apartment(); }
};

bool permitted_desktop(std::stop_token stop) {
    DWORD session = 0;
    if (stop.stop_requested() || GetSystemMetrics(SM_REMOTESESSION) ||
        !ProcessIdToSessionId(GetCurrentProcessId(), &session) ||
        session != WTSGetActiveConsoleSessionId() || !session_available(false)) return false;
    const auto desktop = OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS);
    if (!desktop) return false;
    wchar_t name[32]{};
    const bool identified =
        GetUserObjectInformationW(desktop, UOI_NAME, name, static_cast<DWORD>(sizeof name), nullptr) != 0;
    CloseDesktop(desktop);
    if (!identified || stop.stop_requested()) return false;
    if (CompareStringOrdinal(name, -1, L"Default", -1, TRUE) == CSTR_EQUAL) return true;
    // An accepted start can switch to a separate ScreenSaver desktop before lookup
    // finishes. Allow that only while Windows confirms its nonsecure setting.
    BOOL secure = TRUE;
    return CompareStringOrdinal(name, -1, L"ScreenSaver", -1, TRUE) == CSTR_EQUAL &&
        SystemParametersInfoW(SPI_GETSCREENSAVESECURE, 0, &secure, 0) && !secure && !stop.stop_requested();
}

template <typename Operation>
bool completes(const Operation& operation, steady_clock::time_point end) {
    const auto remaining = duration_cast<milliseconds>(end - steady_clock::now());
    if (remaining.count() <= 0 || operation.wait_for(remaining) != AsyncStatus::Completed) {
        operation.Cancel(); // Best effort; a player may already have processed its Pause.
        return false;
    }
    return true;
}

} // namespace

void pause_exposed_media(std::stop_token stop, bool toggle) noexcept {
    try {
        if (!permitted_desktop(stop)) return;
        Apartment apartment;
        const auto end = steady_clock::now() + milliseconds(1300);
        auto request = GlobalSystemMediaTransportControlsSessionManager::RequestAsync();
        if (!completes(request, end) || stop.stop_requested()) return;
        const auto manager = request.GetResults();
        if (toggle) {
            const auto current = manager.GetCurrentSession();
            if (!current) return;
            const auto state = current.GetPlaybackInfo();
            if (!state || !state.Controls() || !state.Controls().IsPlayPauseToggleEnabled() ||
                (state.PlaybackStatus() != GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing &&
                 state.PlaybackStatus() != GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused) ||
                !permitted_desktop(stop) || steady_clock::now() >= end) return;
            (void)completes(current.TryTogglePlayPauseAsync(), end);
            return;
        }
        const auto sessions = manager.GetSessions();
        std::vector<IAsyncOperation<bool>> pauses;
        for (const auto& session : sessions) {
            if (stop.stop_requested() || steady_clock::now() >= end) break;
            try {
                const auto state = session.GetPlaybackInfo();
                if (state && state.PlaybackStatus() == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing &&
                    state.Controls() && state.Controls().IsPauseEnabled()) {
                    if (!permitted_desktop(stop) || steady_clock::now() >= end) break;
                    pauses.push_back(session.TryPauseAsync());
                }
            } catch (...) {} // A session can vanish while an application is closing.
        }
        for (const auto& pause : pauses) {
            try {
                if (stop.stop_requested()) pause.Cancel();
                else (void)completes(pause, end);
            } catch (...) {}
        }
    } catch (...) {} // Unsupported WinRT/session or no media registrations: leave playback alone.
}

} // namespace pressense
