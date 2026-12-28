#include "media_pause.hpp"
#include "media_resume_signal.hpp"
#include "media_resume_windows_receipt.hpp"
#include "windows_request.hpp"
#include "windows_saver_close.hpp"

#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Media.Control.h>

#include <algorithm>
#include <chrono>
#include <type_traits>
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

bool active_local_console(std::stop_token stop) {
    DWORD session = 0;
    return !stop.stop_requested() && !GetSystemMetrics(SM_REMOTESESSION) &&
        ProcessIdToSessionId(GetCurrentProcessId(), &session) && session != 0 &&
        session == WTSGetActiveConsoleSessionId();
}

bool unlocked_console(std::stop_token stop) {
    return active_local_console(stop) && session_available(false);
}

wallpaper_saver::MediaDesktop input_desktop() {
    using wallpaper_saver::MediaDesktop;
    const auto desktop = OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS);
    if (!desktop) return MediaDesktop::unavailable;
    wchar_t name[32]{};
    const bool identified =
        GetUserObjectInformationW(desktop, UOI_NAME, name, static_cast<DWORD>(sizeof name), nullptr) != 0;
    CloseDesktop(desktop);
    return identified ? wallpaper_saver::media_input_desktop(name) : MediaDesktop::unavailable;
}

template <typename Action>
bool permitted_desktop(std::stop_token stop, MediaIdleOrigin origin, const SaverStartIdentity* accepted,
                       bool dispatch, Action action) {
    using wallpaper_saver::MediaDesktop;
    if (!unlocked_console(stop)) return false;
    const auto fire = [&](auto current_scope) {
        if constexpr (std::is_invocable_v<Action>) { (void)current_scope; return action(); }
        else return action(current_scope);
    };
    const bool accepted_saver = origin == MediaIdleOrigin::accepted_saver;
    auto phase = input_desktop();
    if (phase == MediaDesktop::default_desktop) {
        phase = wallpaper_saver::media_default_after_preflight(accepted_saver, [&] {
            return (!accepted_saver ||
                    (accepted && WindowsSaverClose::current_accepted_nonsecure(*accepted))) &&
                   unlocked_console(stop);
        }, input_desktop);
        if (phase == MediaDesktop::default_desktop)
            return !stop.stop_requested() && fire([&] {
                return (!accepted_saver ||
                        (accepted && WindowsSaverClose::current_accepted_nonsecure(*accepted))) &&
                    unlocked_console(stop) && input_desktop() == MediaDesktop::default_desktop &&
                    !stop.stop_requested();
            });
        // Exactly one reclassification. A transition into the saver while
        // checking the executable must acquire the *alternate* live proof.
    }
    // Ordinary sleep/shade never gains access to a screensaver desktop.
    // In the accepted saver episode, re-use the exact normal-desktop,
    // nonsecure-policy and unique trusted configured Wallpaper Engine proof;
    // no window is closed or otherwise touched by this read-only proof.
    if (!accepted_saver || !accepted || !accepted->nonsecure ||
        phase != MediaDesktop::saver_desktop || stop.stop_requested())
        return false;
    // Early preflight only admits a *read*. The saver window may not
    // exist yet while Windows is switching desktops; never act on it here.
    if (!dispatch) {
        BOOL secure = TRUE;
        return SystemParametersInfoW(SPI_GETSCREENSAVESECURE, 0, &secure, 0)
            && !secure && unlocked_console(stop);
    }
    WindowsSaverClose saver([](void* state) {
        return unlocked_console(*static_cast<std::stop_token*>(state));
    }, &stop);
    const auto target = saver.find_unique_trusted_configured_saver();
    if (!target || !saver.same_accepted_start(*accepted, *target) ||
        !saver.revalidate_exact_target(*target) || !unlocked_console(stop) ||
        input_desktop() != MediaDesktop::saver_desktop || stop.stop_requested()) return false;
    // Retain the exact saver process, original file, configured file and
    // native desktop handles through the immediate transport dispatch.
    return fire([&] {
        return saver.same_accepted_start(*accepted, *target) && saver.revalidate_exact_target(*target) &&
            unlocked_console(stop) && input_desktop() == MediaDesktop::saver_desktop &&
            !stop.stop_requested();
    });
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

void pause_exposed_media(std::stop_token stop, bool toggle, MediaDeadline cutoff, MediaIdleOrigin origin,
                         std::shared_ptr<const SaverStartIdentity> saver_start, std::shared_ptr<MediaResumeSignal> resume) noexcept {
    try {
        const auto end = std::min(cutoff, steady_clock::now() + milliseconds(1300));
        const auto live = [&] { return !stop.stop_requested() && steady_clock::now() < end; };
        if (!live()) return;
        if (origin == MediaIdleOrigin::accepted_saver && (!saver_start || !saver_start->nonsecure)) return;
        if (!permitted_desktop(stop, origin, saver_start.get(), false, [] { return true; })) return;
        Apartment apartment;
        if (!live()) return;
        auto request = GlobalSystemMediaTransportControlsSessionManager::RequestAsync();
        if (!completes(request, end) || !live()) return;
        const auto manager = request.GetResults();
        if (!live()) return;
        if (toggle) {
            const auto current = manager.GetCurrentSession();
            if (!current) return;
            const auto state = current.GetPlaybackInfo();
            if (!state || !state.Controls() || !state.Controls().IsPlayPauseToggleEnabled() ||
                (state.PlaybackStatus() != GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing &&
                 state.PlaybackStatus() != GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused)) return;
            IAsyncOperation<bool> pending{nullptr};
            if (!permitted_desktop(stop, origin, saver_start.get(), true, [&] {
                if (stop.stop_requested() || steady_clock::now() >= end) return false;
                pending = current.TryTogglePlayPauseAsync();
                return true;
            })) return;
            (void)completes(pending, end);
            return;
        }
        const auto sessions = manager.GetSessions();
        struct Candidate {
            IAsyncOperation<bool> pending;
            std::unique_ptr<media_resume_win::HeldSession> receipt;
        };
        std::vector<Candidate> pauses;
        unsigned receipt_budget = resume && sessions.Size() <= 64 ? 8u : 0u;
        for (const auto& session : sessions) {
            if (stop.stop_requested() || steady_clock::now() >= end) break;
            try {
                const auto state = session.GetPlaybackInfo();
                if (state && state.PlaybackStatus() == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing &&
                    state.Controls() && state.Controls().IsPauseEnabled()) {
                    std::unique_ptr<media_resume_win::HeldSession> receipt;
                    if (receipt_budget != 0) {
                        --receipt_budget;
                        try {
                            receipt = std::make_unique<media_resume_win::HeldSession>(
                                manager, session, steady_clock::now() + minutes(30));
                            if (!receipt->before_pause()) receipt.reset();
                        } catch (...) { receipt.reset(); }
                    }
                    bool pause_observed_clean = false;
                    IAsyncOperation<bool> pending{nullptr};
                    const auto scope = [&](auto submit) {
                        return permitted_desktop(stop, origin, saver_start.get(), true, submit);
                    };
                    const auto may_pause = [&] {
                        return live() && (!resume || resume->pause_allowed(steady_clock::now()));
                    };
                    const auto submit_pause = [&] {
                        if (!may_pause()) return false;
                        pause_observed_clean = receipt && receipt->pause_revision_clean();
                        pending = session.TryPauseAsync();
                        return true;
                    };
                    if (resume) {
                        if (!media_resume_win::verified_egress(scope,
                            [&] { return media_resume_win::HeldSession::playing_and_can_pause(session); },
                            may_pause, submit_pause)) continue;
                    } else if (!scope(submit_pause)) break;
                    pauses.push_back({std::move(pending), pause_observed_clean ? std::move(receipt) : nullptr});
                }
            } catch (...) {} // A session can vanish while an application is closing.
        }
        bool eligible = false;
        for (auto& pause : pauses) {
            try {
                if (stop.stop_requested()) pause.pending.Cancel();
                else if (completes(pause.pending, end) && live() && pause.receipt &&
                         resume->pause_allowed(steady_clock::now()) &&
                         pause.receipt->seal(pause.pending.GetResults(), steady_clock::now()) &&
                         live() && resume->pause_allowed(steady_clock::now())) {
                    eligible = true;
                    continue;
                }
            } catch (...) {}
            pause.receipt.reset();
        }
        if (!eligible) return;
        const auto returned = resume->wait_for_return(stop);
        if (returned == MediaDeadline{}) return;
        for (auto& pause : pauses) {
            try {
                const auto now = steady_clock::now();
                if (!pause.receipt || stop.stop_requested() || now >= returned ||
                    !resume->return_allowed(now) || !pause.receipt->confirmed_return(now, returned)) continue;
                IAsyncOperation<bool> operation{nullptr};
                const auto scope = [&](auto submit) {
                    return permitted_desktop(stop, MediaIdleOrigin::ordinary, nullptr, true, submit);
                };
                if (!media_resume_win::verified_egress(scope,
                    [&] { return pause.receipt->consume_for_play(manager); },
                    [&] {
                        const auto current = steady_clock::now();
                        return !stop.stop_requested() && current < returned &&
                            resume->return_allowed(current) && pause.receipt->unchanged();
                    },
                    [&] {
                        operation = pause.receipt->exact_session().TryPlayAsync();
                        return true;
                    })) continue;
                (void)completes(operation, returned);
            } catch (...) {}
        }
    } catch (...) {} // Unsupported WinRT/session or no media registrations: leave playback alone.
}

} // namespace pressense
