#pragma once

#include "media_resume_receipt.hpp"

#include <unknwn.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Media.Control.h>

#include <atomic>
#include <memory>
#include <utility>

namespace pressense::media_resume_win {

using namespace winrt::Windows::Media::Control;
using Session = GlobalSystemMediaTransportControlsSession;
using Manager = GlobalSystemMediaTransportControlsSessionManager;
using PlaybackStatus = GlobalSystemMediaTransportControlsSessionPlaybackStatus;

// Each Away worker owns a short-lived MTA. The projected static RequestAsync
// caches an agile factory across workers, even after the last MTA shuts down
// and Windows unloads its implementation. Acquire a fresh local factory here.
inline auto manager_factory() noexcept {
    return winrt::try_get_activation_factory<Manager, IGlobalSystemMediaTransportControlsSessionManagerStatics>();
}

// Only wait on a positively identified, in-progress transition. Nothing
// here extends a deadline, submits a transport command or grants authority.
enum class Evidence { waiting, ready, denied };
template<class Live, class Observe, class Yield>
bool await_evidence(Live live, Observe observe, Yield yield) {
    while (live()) {
        const auto status = observe();
        if (status != Evidence::waiting) return status == Evidence::ready && live();
        yield();
    }
    return false;
}

// Notifications can revoke ownership, never grant it. A provider may
// report the same Paused state more than once, or send no event at all.
struct ChangeFence {
    std::atomic<MediaResult> cause{MediaResult::none};
    void revoke(MediaResult reason = MediaResult::no_receipt) noexcept {
        auto clean = MediaResult::none;
        cause.compare_exchange_strong(clean, reason);
    }
    bool unchanged() const noexcept { return cause.load() == MediaResult::none; }
    void playback(PlaybackStatus status) noexcept {
        if (status != PlaybackStatus::Paused) revoke(MediaResult::playback_changed);
    }
};

// The retained native scope surrounds the final read of player facts. After
// those queries revalidate that same retained native scope and the cheap
// lease/event fences before submit, without further provider calls.
template<class Scope, class State, class Live, class Submit>
bool verified_egress(Scope scope, State state, Live live, Submit submit) {
    return live() && scope([&](auto current_scope) {
        return live() && state() && current_scope() && live() && submit();
    });
}

class HeldSession {
public:
    HeldSession(const Manager& manager, const Session& session, MediaDeadline expires)
        : session_(session), fence_(std::make_shared<ChangeFence>()), receipt_(expires) {
        const std::weak_ptr<ChangeFence> weak = fence_;
        const auto dirty = [weak](MediaResult reason) {
            return [weak, reason](const auto&, const auto&) noexcept {
                if (const auto state = weak.lock()) state->revoke(reason);
            };
        };
        try {
            media_ = session.MediaPropertiesChanged(winrt::auto_revoke, dirty(MediaResult::content_changed));
            sessions_ = manager.SessionsChanged(winrt::auto_revoke, dirty(MediaResult::sessions_changed));
        } catch (...) {
            fence_->revoke();
        }
    }

    HeldSession(const HeldSession&) = delete;
    HeldSession& operator=(const HeldSession&) = delete;
    const Session& exact_session() const noexcept { return session_; }

    static bool playing_and_can_pause(const Session& session) {
        const auto info = session.GetPlaybackInfo();
        if (!info || info.PlaybackStatus() != PlaybackStatus::Playing) return false;
        const auto controls = info.Controls();
        return controls && controls.IsPauseEnabled();
    }
    bool seal(bool accepted) {
        if (!accepted || !unchanged()) return false;
        // A later play/stop gives control back to the user even if the
        // same session is paused again before Return. Never count events.
        const std::weak_ptr<ChangeFence> weak = fence_;
        playback_ = session_.PlaybackInfoChanged(winrt::auto_revoke, [weak](const Session& sender, const auto&) noexcept {
            if (const auto state = weak.lock()) {
                try {
                    const auto info = sender.GetPlaybackInfo();
                    state->playback(info ? info.PlaybackStatus() : PlaybackStatus::Closed);
                } catch (...) { state->revoke(MediaResult::session_changed); }
            }
        });
        return receipt_.seal(accepted, unchanged(), MediaClock::now());
    }

    MediaResult refusal() const noexcept {
        const auto cause = fence_->cause.load();
        return cause == MediaResult::none ? reason_ : cause;
    }

    bool confirmed_return(MediaDeadline now, MediaDeadline cutoff) noexcept {
        return receipt_.confirmed_return(now, cutoff);
    }

    // Use only after current local Default desktop/session authorization.
    // Any unsupported or unstable COM object identity is a safe no-op.
    bool consume_for_play(const Manager& manager) {
        reason_ = MediaResult::session_missing;
        const auto expected = session_.as<::IUnknown>();
        bool current = false;
        const auto snapshot = manager.GetSessions();
        if (snapshot.Size() > 64) {
            receipt_.revoke();
            return false;
        }
        for (const auto& row : snapshot) {
            if (row && row.as<::IUnknown>().get() == expected.get()) {
                current = true;
                break;
            }
        }
        if (!current || !unchanged()) {
            receipt_.revoke();
            return false;
        }
        const auto info = session_.GetPlaybackInfo();
        const bool paused = info && info.PlaybackStatus() == PlaybackStatus::Paused;
        const auto controls = info ? info.Controls() : nullptr;
        const bool can_play = controls && controls.IsPlayEnabled();
        reason_ = !paused ? MediaResult::no_longer_paused :
            !can_play ? MediaResult::play_disabled : MediaResult::return_retired;
        return receipt_.consume(unchanged(),
            paused ? MediaResumeReceipt::State::paused : MediaResumeReceipt::State::uncertain,
            can_play, MediaClock::now());
    }

    // Recheck cheap callback state again after any other native checks.
    bool unchanged() const noexcept { return fence_->unchanged(); }

private:
    Session session_;
    std::shared_ptr<ChangeFence> fence_;
    MediaResumeReceipt receipt_;
    MediaResult reason_ = MediaResult::no_receipt;
    Session::PlaybackInfoChanged_revoker playback_;
    Session::MediaPropertiesChanged_revoker media_;
    Manager::SessionsChanged_revoker sessions_;
};

} // namespace pressense::media_resume_win
