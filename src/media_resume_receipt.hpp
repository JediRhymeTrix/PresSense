#pragma once

#include "media_pause.hpp"

namespace pressense {

// Stack-local receipt per retained native session on the media worker. No
// application or content identity, process lifetime state, or I/O lives here.
// The native owner supplies its exact-session and current desktop proof.
class MediaResumeReceipt {
public:
    enum class Stage { awaiting_pause, sealed, returned, retired };
    enum class State { playing, paused, uncertain };

    explicit MediaResumeReceipt(MediaDeadline expires) noexcept : expires_(expires) {}

    // This receipt belongs to one retained session. Only the result of
    // our own Pause grants it. Read the actual state at confirmed Return.
    bool seal(bool accepted, bool unchanged, MediaDeadline now) noexcept {
        if (stage_ != Stage::awaiting_pause || !accepted || !unchanged || now >= expires_) {
            revoke();
            return false;
        }
        stage_ = Stage::sealed;
        return true;
    }

    void revoke() noexcept { stage_ = Stage::retired; }

    // An unsealed request must not learn permission retroactively after a
    // return; the caller cannot head back into an older absence to finish it.
    bool confirmed_return(MediaDeadline now, MediaDeadline cutoff) noexcept {
        if (stage_ != Stage::sealed || now >= expires_ || now >= cutoff) {
            revoke();
            return false;
        }
        if (cutoff < expires_) expires_ = cutoff;
        stage_ = Stage::returned;
        return true;
    }

    // Single use even on denial or if the platform command subsequently fails.
    bool consume(bool exact_unchanged_session, State state, bool can_play,
                 MediaDeadline now) noexcept {
        const bool live = stage_ == Stage::returned && exact_unchanged_session &&
            state == State::paused && can_play && now < expires_;
        revoke();
        return live;
    }

    Stage stage() const noexcept { return stage_; }

private:
    Stage stage_ = Stage::awaiting_pause;
    MediaDeadline expires_;
};

} // namespace pressense
