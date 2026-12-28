#pragma once
#include "developer_events.hpp"

namespace pressense::developer {

// Observes only the existing classifier's fresh qualified policy evidence on
// its own native actor. There is no second threshold, camera, serial or media
// state machine. The borrowed sink must outlive the policy owner.
class QualifiedPresenceTap {
public:
    using CurrentStream = std::uint64_t (*)(const void*) noexcept;
    using Offer = void (*)(void*, std::uint64_t, std::uint64_t, Payload) noexcept;

    void attach(void* sink, CurrentStream stream, Offer offer) noexcept {
        endpoint_ = sink;
        stream_ = stream;
        offer_ = offer;
        last_stream_ = 0;
        reset_source();
    }

    // Call from existing source loss, hold, route/policy change, or rebind.
    // Reset classification baseline, not the user's lifetime/event sequence.
    void reset_source() noexcept { edges_.reset(); last_fresh_.reset(); }

    void update(std::uint64_t time, bool occupied, bool away, bool held_return,
                std::uint64_t stale = std::numeric_limits<std::uint64_t>::max()) noexcept {
        if (!endpoint_ || !stream_ || !offer_) return;
        const auto epoch = stream_(endpoint_);
        if (epoch != last_stream_) {
            reset_source();
            last_stream_ = epoch;
        }
        if (!epoch) return;
        if (!stale || (last_fresh_ && (time < *last_fresh_ || time - *last_fresh_ >= stale))) reset_source();
        if (!stale) return;
        last_fresh_ = time;
        std::optional<ConfirmedPresence> edge;
        if (held_return && !away) edge = edges_.accept(PresenceState::occupied);
        else if (away && !occupied && !held_return) edge = edges_.accept(PresenceState::away);
        else if (occupied && !away && !held_return) edges_.prime_occupied();
        if (edge) offer_(endpoint_, epoch, time, *edge);
    }

private:
    void* endpoint_ = nullptr;
    CurrentStream stream_ = nullptr;
    Offer offer_ = nullptr;
    std::uint64_t last_stream_ = 0;
    std::optional<std::uint64_t> last_fresh_;
    PresenceEdges edges_;
};

} // namespace pressense::developer
