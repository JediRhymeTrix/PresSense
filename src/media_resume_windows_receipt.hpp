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

// Only event kind/count: no title, app ID, timeline position, or user input.
struct ChangeFence {
    static constexpr std::uint64_t lost = 3;
    std::atomic<std::uint64_t> version{0};

    void playback() noexcept {
        auto seen = version.load();
        while (seen < lost && !version.compare_exchange_weak(seen, seen + 1)) {}
    }

    void revoke() noexcept { version.store(lost); }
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
        const auto dirty = [weak](const auto&, const auto&) noexcept {
            if (const auto state = weak.lock()) state->revoke();
        };
        try {
            playback_ = session.PlaybackInfoChanged(winrt::auto_revoke, [weak](const auto&, const auto&) noexcept {
                if (const auto state = weak.lock()) state->playback();
            });
            media_ = session.MediaPropertiesChanged(winrt::auto_revoke, dirty);
            timeline_ = session.TimelinePropertiesChanged(winrt::auto_revoke, dirty);
            sessions_ = manager.SessionsChanged(winrt::auto_revoke, dirty);
        } catch (...) {
            fence_->revoke();
        }
    }

    HeldSession(const HeldSession&) = delete;
    HeldSession& operator=(const HeldSession&) = delete;
    const Session& exact_session() const noexcept { return session_; }

    bool pause_revision_clean() const noexcept { return fence_->version.load() == 0; }

    static bool playing_and_can_pause(const Session& session) {
        const auto info = session.GetPlaybackInfo();
        if (!info || info.PlaybackStatus() != PlaybackStatus::Playing) return false;
        const auto controls = info.Controls();
        return controls && controls.IsPauseEnabled();
    }
    bool before_pause() const {
        return fence_->version.load() == 0 && state_is(PlaybackStatus::Playing)
            && fence_->version.load() == 0;
    }

    bool seal(bool accepted, MediaDeadline now) {
        const auto before = fence_->version.load();
        const auto paused = state_is(PlaybackStatus::Paused);
        const auto after = fence_->version.load();
        return receipt_.seal(accepted, before == 1 && after == 1,
            paused ? MediaResumeReceipt::State::paused : MediaResumeReceipt::State::uncertain,
            after, now);
    }

    bool confirmed_return(MediaDeadline now, MediaDeadline cutoff) noexcept {
        return receipt_.confirmed_return(now, cutoff);
    }

    // Use only after current local Default desktop/session authorization.
    // Any unsupported or unstable COM object identity is a safe no-op.
    bool consume_for_play(const Manager& manager) {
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
        const auto info = session_.GetPlaybackInfo();
        const bool paused = info && info.PlaybackStatus() == PlaybackStatus::Paused;
        const auto controls = info ? info.Controls() : nullptr;
        return receipt_.consume(current,
            paused ? MediaResumeReceipt::State::paused : MediaResumeReceipt::State::uncertain,
            controls && controls.IsPlayEnabled(), fence_->version.load(), MediaClock::now());
    }

    // Recheck cheap callback state again after any other native checks.
    bool unchanged() const noexcept { return fence_->version.load() == 1; }

private:
    bool state_is(PlaybackStatus desired) const {
        const auto info = session_.GetPlaybackInfo();
        return info && info.PlaybackStatus() == desired;
    }

    Session session_;
    std::shared_ptr<ChangeFence> fence_;
    MediaResumeReceipt receipt_;
    Session::PlaybackInfoChanged_revoker playback_;
    Session::MediaPropertiesChanged_revoker media_;
    Session::TimelinePropertiesChanged_revoker timeline_;
    Manager::SessionsChanged_revoker sessions_;
};

} // namespace pressense::media_resume_win
