#include "media_resume_windows_receipt.hpp"
#include <thread>

int main() {
    using pressense::media_resume_win::ChangeFence;
    using pressense::media_resume_win::verified_egress;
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
    ChangeFence stable;
    if (stable.version.load() != 0) return 1;
    stable.playback();
    if (stable.version.load() != 1) return 2;
    stable.playback();
    if (stable.version.load() != 2) return 3;
    stable.revoke();
    stable.playback();
    if (stable.version.load() != ChangeFence::lost) return 4;
    for (unsigned i = 0; i != 32; ++i) {
        ChangeFence racing;
        std::jthread play([&] { racing.playback(); });
        std::jthread invalidate([&] { racing.revoke(); });
        play.join();
        invalidate.join();
        if (racing.version.load() != ChangeFence::lost) return 5;
    }
}
