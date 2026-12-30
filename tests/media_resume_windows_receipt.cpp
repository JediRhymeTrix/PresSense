#include "media_resume_windows_receipt.hpp"
#include <thread>

// Opt in only on a supported Windows host. Exercise the real activation
// interface across final MTA teardown, without requesting a session manager,
// enumerating players, registering callbacks or touching playback.
static int repeated_factory() {
    for (unsigned i = 0; i < 4; ++i) {
        bool ok = false;
        std::jthread worker([&] {
            winrt::init_apartment(winrt::apartment_type::multi_threaded);
            {
                const auto factory = pressense::media_resume_win::manager_factory();
                ok = factory && factory.try_as<::IUnknown>() != nullptr;
            }
            winrt::uninit_apartment();
        });
        worker.join();
        if (!ok) return 7;
    }
    return 0;
}

int main(int argc, char** argv) {
    if (argc == 2 && std::string_view(argv[1]) == "--factory-lifetime") return repeated_factory();
    if (argc != 1) return 8;
    using pressense::media_resume_win::ChangeFence;
    using pressense::media_resume_win::verified_egress;
    using pressense::media_resume_win::await_evidence;
    using pressense::media_resume_win::Evidence;
    using pressense::MediaResult;
    using pressense::media_resume_win::PlaybackStatus;
    using pressense::MediaResumeReceipt;
    using PlayerState = MediaResumeReceipt::State;
    // The provider can emit any number of timeline notifications. Feed
    // them only to subscribed observers, as Windows does. No real player.
    const auto notify_timeline = [](auto& observer) {
        if constexpr (requires { observer.timeline_change(); }) observer.timeline_change();
        else (void)observer;
    };
    enum class Case { owned, no_callback, unowned, other_session, track, replaced,
                      playing, played_then_paused, disabled, denied, expired };
    for (const auto test : {Case::owned, Case::no_callback, Case::unowned, Case::other_session,
                            Case::track, Case::replaced, Case::playing, Case::played_then_paused,
                            Case::disabled, Case::denied, Case::expired}) {
        const auto now = pressense::MediaClock::now();
        const auto cutoff = now + std::chrono::seconds(1);
        ChangeFence fence;
        MediaResumeReceipt receipt(cutoff);
        unsigned sends = 0;
        notify_timeline(fence);
        notify_timeline(fence);
        const bool owned = receipt.seal(test != Case::unowned, fence.unchanged(), now);
        notify_timeline(fence);
        if (test == Case::played_then_paused) fence.playback(PlaybackStatus::Playing);
        if (test != Case::no_callback) fence.playback(PlaybackStatus::Paused);
        if (test == Case::track) fence.revoke(MediaResult::content_changed);
        if (test == Case::replaced) fence.revoke(MediaResult::sessions_changed);
        if (owned && receipt.confirmed_return(test == Case::expired ? cutoff : now, cutoff)) {
            for (int call = 0; call != 2; ++call) {
                verified_egress([&](auto next) { return next([&] { return test != Case::denied; }); },
                    [&] { return receipt.consume(test != Case::other_session && fence.unchanged(),
                        test == Case::playing ? PlayerState::playing : PlayerState::paused,
                        test != Case::disabled, now); },
                    [&] { return fence.unchanged(); }, [&] { ++sends; return true; });
            }
        }
        if (sends != static_cast<unsigned>(test == Case::owned || test == Case::no_callback)) return 10;
    }
    // The only transition wait is for a verified nonsecure saver to
    // relinquish the desktop within the already-authorized Return window.
    for (const auto interference : {0, 1, 2}) {
        bool live = true, saver = true;
        const auto ready = await_evidence([&] { return live; }, [&] {
            if (interference == 1) return Evidence::denied;
            return saver ? Evidence::waiting : Evidence::ready;
        }, [&] {
            if (interference == 2) live = false;
            saver = false;
        });
        if (ready != (interference == 0)) return 9;
    }
    for (const bool returning : {false, true}) {
        for (const auto change : {0, 1, 2, 3, 4, 5, 6, 7}) {
            bool permitted = true, unchanged = true;
            bool playing = !returning, member = true, can_play = true;
            unsigned steps = 0, sends = 0;
            const bool sent = verified_egress([&](auto next) {
                if (++steps != 1) return false;
                if (change == 1) playing = returning; // Changed before final native read; signal delayed.
                if (change == 2) member = can_play = false; // Stale session/capabilities.
                return next([&] {
                    if (++steps != 3) return false;
                    if (change == 3) permitted = false; // Desktop changed during read.
                    if (change == 4) unchanged = false; // Playback callback during final proof.
                    if (change == 5) permitted = false; // WTS became locked, name unchanged.
                    if (change == 6) permitted = false; // Saver process replacement, name unchanged.
                    if (change == 7) permitted = false; // Saver became secure, name unchanged.
                    return permitted;
                });
            }, [&] {
                return ++steps == 2 && (returning ? !playing && member && can_play : playing);
            }, [&] { return unchanged; }, [&] { ++sends; return steps == 3; });
            const bool expected = change == 0 || (change == 2 && !returning);
            if (sent != expected || sends != static_cast<unsigned>(expected)) return 6;
        }
    }
    ChangeFence racing;
    std::jthread changed([&] { racing.revoke(MediaResult::content_changed); });
    std::jthread playback([&] { racing.playback(PlaybackStatus::Paused); });
    changed.join();
    playback.join();
    if (racing.unchanged()) return 11;
}
