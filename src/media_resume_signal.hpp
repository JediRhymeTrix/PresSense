#pragma once

#include "media_pause.hpp"

#include <condition_variable>
#include <mutex>
#include <stop_token>

namespace pressense {

// One owner-to-worker signal for an opt-in episode. Callback/worker code
// must not hold this mutex across a provider call, subscription or cleanup.
class MediaResumeSignal {
public:
    explicit MediaResumeSignal(MediaDeadline expires) : expires_(expires) {}

    bool pause_allowed(MediaDeadline now) const {
        const std::lock_guard lock(mutex_);
        return phase_ == Phase::away && now < expires_;
    }

    // An already sealed receipt may survive tentative movement; undispatched
    // Pause and unsealed receipts cannot. Noise never opens the pause gate again.
    void tentative_return() {
        const std::lock_guard lock(mutex_);
        if (phase_ == Phase::away) phase_ = Phase::returning;
    }

#if defined(_WIN32)
    // Only the owner of this exact, still-returning Pause can supply the
    // revalidated close witness. The worker can see it only on confirmed Return.
    void saver_closed(std::shared_ptr<const SaverStartIdentity> proof) {
        const std::lock_guard lock(mutex_);
        if (phase_ == Phase::returning && !closed_) closed_ = std::move(proof);
    }

    std::shared_ptr<const SaverStartIdentity> closed_saver() const {
        const std::lock_guard lock(mutex_);
        return phase_ == Phase::returned ? closed_ : nullptr;
    }
#endif

    void confirmed_return(MediaDeadline now, MediaDeadline cutoff) {
        {
            const std::lock_guard lock(mutex_);
            if (phase_ != Phase::away && phase_ != Phase::returning) return;
            if (now >= expires_ || now >= cutoff) phase_ = Phase::revoked;
            else {
                return_cutoff_ = cutoff < expires_ ? cutoff : expires_;
                phase_ = Phase::returned;
            }
        }
        wake_.notify_all();
    }

    void revoke() {
        {
            const std::lock_guard lock(mutex_);
            phase_ = Phase::revoked;
        }
        wake_.notify_all();
    }

    bool return_allowed(MediaDeadline now) const {
        const std::lock_guard lock(mutex_);
        return phase_ == Phase::returned && now < return_cutoff_;
    }

    // Bounded wait only inside this opt-in Away worker. Never invoked by
    // effect/renderer owner; stop, revoke, Return or absolute expiry wake it.
    MediaDeadline wait_for_return(std::stop_token stop) {
        std::unique_lock lock(mutex_);
        if (!wake_.wait_until(lock, stop, expires_, [&] {
                return phase_ == Phase::returned || phase_ == Phase::revoked;
            }) || stop.stop_requested() || phase_ != Phase::returned ||
            MediaClock::now() >= return_cutoff_) return {};
        return return_cutoff_;
    }

private:
    enum class Phase { away, returning, returned, revoked };
    const MediaDeadline expires_;
    mutable std::mutex mutex_;
    std::condition_variable_any wake_;
    Phase phase_ = Phase::away;
    MediaDeadline return_cutoff_{};
#if defined(_WIN32)
    std::shared_ptr<const SaverStartIdentity> closed_;
#endif
};

} // namespace pressense
