#pragma once

#include "calibrated_native.hpp"

namespace pressense::calibrated {

enum class LearnedDirection { away, returning };
enum class LearnedCertainty { settled_radar, camera_boundary };
enum class LearnedVerdict { confirms, contradicts, unavailable_or_inconclusive };

struct LearnedTicket {
    std::uint64_t epoch;
    std::uint64_t id;
    LearnedDirection direction;
    LearnedCertainty certainty;
    bool operator==(const LearnedTicket&) const = default;
};

struct LearnedOutput {
    Observation evidence;
    std::optional<LearnedTicket> request;
    bool synchronized = false;
    bool frozen = false;
};

// This gate creates evidence tickets, never calls camera/display. A policy
// owner only dispatches the intent returned by complete(), through its normal
// active-session backend and its existing display ownership/scope checks.
class LearnedHandoff {
public:
    explicit LearnedHandoff(Timing timing) : timing_(timing) {}

    // Proof owner supplies strictly newer attached, verified epochs. An
    // unproven port, queued old epoch or candidate profile can't bind itself.
    bool bind_verified_epoch(std::uint64_t epoch) {
        if (!timing_.valid() || epoch == 0 || epoch <= epoch_) return false;
        epoch_ = epoch;
        seen_.reset();
        last_.reset();
        bound_ = true;
        synchronized_ = false;
        away_ = false;
        blocked_.reset();
        cancel();
        return true;
    }

    void freeze() {
        bound_ = false;
        synchronized_ = false;
        cancel();
    }

    LearnedOutput observe(NativeFrameIdentity frame, Observation observation,
                          bool legacy_safe_occupied, bool camera_away, bool camera_return) {
        if (!bound_ || frame.transport_epoch != epoch_ ||
            (seen_ && (frame.sequence <= seen_->sequence || frame.received_at < seen_->received_at))) {
            cancel();
            return {observation, {}, synchronized_, true};
        }
        seen_ = frame;
        if (last_ && frame.received_at - *last_ >= timing_.stale_ms) {
            // No implicit re-synchronization while the caller may own a dark display.
            freeze();
            return {observation, {}, false, true};
        }
        last_ = frame.received_at;
        const auto match = observation.match.pose;
        if (!synchronized_) {
            synchronized_ = legacy_safe_occupied && observation.phase == Phase::occupied &&
                match && (*match == Pose::sit || *match == Pose::lean) && !observation.match.overlap;
            return {observation, {}, synchronized_, !synchronized_};
        }

        if (observation.phase == Phase::unobserved) {
            freeze();
            return {observation, {}, false, true};
        }

        const auto direction = away_ ? LearnedDirection::returning : LearnedDirection::away;
        const bool matching = match && (*match == Pose::away) == (direction == LearnedDirection::away)
            && !observation.match.overlap;
        const bool settled = direction == LearnedDirection::away
            ? observation.phase == Phase::away
            : observation.phase == Phase::return_confirmed || observation.phase == Phase::occupied;
        const bool explicitly_settled = direction == LearnedDirection::away
            ? observation.transition == Transition::enter_away
            : observation.transition == Transition::confirm_return;
        // Camera-only confirmation of an overlap can change the dispatched
        // state without promoting the model's independent internal phase. A
        // later clear match still needs its transition or its own evidence hold.
        if (blocked_ == direction) {
            if (match && !matching) blocked_.reset();
            cancel();
            return {observation, {}, true, false};
        }

        const bool camera_allowed = direction == LearnedDirection::away ? camera_away : camera_return;
        const bool boundary = !match && camera_allowed && cross_boundary(observation.match);
        if (!matching && !boundary) {
            cancel();
            return {observation, {}, true, false};
        }

        const auto certainty = boundary ? LearnedCertainty::camera_boundary : LearnedCertainty::settled_radar;
        if (!pending_ || pending_->certainty != certainty || pending_->direction != direction) {
            cancel();
            pending_ = Pending{direction, certainty, frame.received_at};
        }
        const auto elapsed = frame.received_at - pending_->since;
        const auto delay = direction == LearnedDirection::away ? timing_.away_ms : timing_.return_ms;
        const bool elapsed_hold = elapsed != 0 && elapsed >= delay;
        if (!ticket_ && ((!boundary && settled && explicitly_settled) || elapsed_hold)) {
            if (next_id_ == UINT64_MAX) {
                freeze();
                return {observation, {}, false, true};
            }
            ticket_ = LearnedTicket{epoch_, ++next_id_, direction, certainty};
        }
        return {observation, ticket_, true, false};
    }

    std::optional<LearnedDirection> complete(LearnedTicket ticket, LearnedVerdict verdict, Time now) {
        if (!bound_ || !synchronized_ || !ticket_ || ticket != *ticket_ || !last_ ||
            now < *last_ || now - *last_ >= timing_.stale_ms) return std::nullopt;
        const bool resolved = verdict == LearnedVerdict::confirms ||
            (verdict == LearnedVerdict::unavailable_or_inconclusive && ticket.certainty == LearnedCertainty::settled_radar);
        cancel();
        if (!resolved) {
            blocked_ = ticket.direction; // no repeated camera requests for this unchanged episode
            return std::nullopt;
        }
        away_ = ticket.direction == LearnedDirection::away;
        return ticket.direction;
    }

private:
    struct Pending { LearnedDirection direction; LearnedCertainty certainty; Time since; };

    // Camera cannot arbitrate Sit vs Lean. A meaningful boundary needs at
    // least one in-band Away and one in-band truly occupied/return class.
    static bool cross_boundary(const Match& match) {
        if (!match.overlap || match.ranked_count > match.ranked.size()) return false;
        bool saw_away = false;
        bool saw_occupied = false;
        for (std::size_t i = 0; i < match.ranked_count; ++i) {
            if (match.ranked[i].within_band) {
                if (match.ranked[i].pose == Pose::away) saw_away = true;
                else saw_occupied = true;
            }
        }
        return saw_away && saw_occupied;
    }

    void cancel() { pending_.reset(); ticket_.reset(); }

    Timing timing_;
    std::uint64_t epoch_ = 0;
    std::uint64_t next_id_ = 0;
    bool bound_ = false;
    bool synchronized_ = false;
    bool away_ = false;
    std::optional<NativeFrameIdentity> seen_;
    std::optional<Time> last_;
    std::optional<LearnedDirection> blocked_;
    std::optional<Pending> pending_;
    std::optional<LearnedTicket> ticket_;
};

} // namespace pressense::calibrated
