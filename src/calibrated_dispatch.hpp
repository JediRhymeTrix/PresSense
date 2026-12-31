#pragma once

#include "calibrated_native.hpp"

namespace pressense::calibrated {

enum class LearnedDirection { away, returning };
enum class LearnedCertainty { settled_radar, camera_boundary, return_recheck };
enum class ReturnAttempt { first, waiting, recheck, need_clear };
enum class LearnedVerdict { confirms, contradicts, unavailable_or_inconclusive };

struct LearnedTicket {
    std::uint64_t epoch;
    std::uint64_t id;
    LearnedDirection direction;
    LearnedCertainty certainty;
    Time issued_at;
    bool operator==(const LearnedTicket&) const = default;
};

// A single bounded, synchronous submission has been admitted by the gate.
// The policy owner must serialize backend submission/acknowledgment with
// route, hardware topology and epoch replacement.
struct LearnedSubmission {
    LearnedTicket ticket;
    Time admitted_at;
    bool operator==(const LearnedSubmission&) const = default;
};

struct LearnedOutput {
    Observation evidence;
    std::optional<LearnedTicket> request;
    bool synchronized = false;
    bool frozen = false;
    // request is already approved from fresh settled radar following a timed
    // out camera check. Do not start a camera worker for this new ticket.
    bool radar_fallback = false;
    std::optional<LearnedDirection> pending_direction = {};
    Time pending_remaining = 0;
};

// This gate creates evidence tickets, never calls camera/display. A policy
// owner only dispatches after a reservation, through its normal active-session
// backend and its existing display ownership/scope checks.
class LearnedHandoff {
public:
    explicit LearnedHandoff(Timing timing, Time camera_window_ms = 3000)
        : timing_(timing), camera_window_ms_(camera_window_ms) {}

    // Proof owner supplies strictly newer attached, verified epochs. An
    // unproven port, queued old epoch or candidate profile can't bind itself.
    bool bind_verified_epoch(std::uint64_t epoch, bool recover_owned_away = false) {
        if (!timing_.valid() || camera_window_ms_ == 0 || camera_window_ms_ > 10000 ||
            epoch == 0 || epoch <= epoch_) return false;
        epoch_ = epoch;
        seen_.reset();
        last_.reset();
        bound_ = true;
        synchronized_ = false;
        away_ = recover_owned_away;
        external_return_ = false;
        blocked_.reset();
        timed_out_clear_.reset();
        submitted_.reset();
        require_retry_hold_ = recover_owned_away;
        cancel();
        return true;
    }

    void freeze() {
        bound_ = false;
        synchronized_ = false;
        timed_out_clear_.reset();
        submitted_.reset();
        cancel();
    }

    bool return_vetoed() const {
        return blocked_ && blocked_->direction == LearnedDirection::returning &&
               blocked_->verdict == LearnedVerdict::contradicts;
    }

    bool recheck_denied() const {
        return blocked_ && blocked_->certainty == LearnedCertainty::return_recheck;
    }

    // An independently observed dark/saver episode can need a qualified
    // Return even if this learner has never accepted an Away action.
    bool external_return(bool wanted) {
        if (external_return_ == wanted) return false;
        external_return_ = wanted;
        if (!away_) {
            cancel();
            blocked_.reset();
            timed_out_clear_.reset();
            require_retry_hold_ = true;
            return true;
        }
        return false;
    }

    // An accepted logical departure can relinquish an unperformed visual
    // plan. Renewing it requires the full independently fresh Away hold.
    void abandon_unperformed_departure() {
        if (!away_ || submitted_) return;
        away_ = false;
        require_retry_hold_ = true;
        blocked_.reset();
        timed_out_clear_.reset();
        cancel();
    }

    LearnedOutput observe(NativeFrameIdentity frame, Observation observation,
                          bool legacy_safe_occupied, bool camera_away, bool camera_return,
                          ReturnAttempt attempt = ReturnAttempt::first) {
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
        expire_ticket(frame.received_at);
        const auto match = observation.match.pose;
        if (!synchronized_) {
            synchronized_ = legacy_safe_occupied && observation.phase == Phase::occupied &&
                match && (*match == Pose::sit || *match == Pose::lean) && !observation.match.overlap &&
                (!away_ || (observation.stable && (*observation.stable == Pose::sit || *observation.stable == Pose::lean)));
            return {observation, {}, synchronized_, !synchronized_};
        }

        // The owner is required to resolve this bounded synchronous backend
        // call before dispatching anything else. Never hand out extra tickets.
        if (submitted_) return {observation, {}, true, false};

        if (observation.phase == Phase::unobserved) {
            freeze();
            return {observation, {}, false, true};
        }

        const auto direction = away_ || external_return_ ? LearnedDirection::returning : LearnedDirection::away;
        const bool returning = direction == LearnedDirection::returning;
        if (returning && (attempt == ReturnAttempt::waiting || attempt == ReturnAttempt::need_clear)) {
            if (match == Pose::away && !observation.match.overlap) blocked_.reset();
            cancel();
            require_retry_hold_ = true;
            return {observation, {}, true, false};
        }
        const bool verify_again = returning && camera_return && attempt == ReturnAttempt::recheck;
        const bool matching = match && (*match == Pose::away) == (direction == LearnedDirection::away)
            && !observation.match.overlap;
        const bool settled = direction == LearnedDirection::away
            ? observation.phase == Phase::away
            : observation.phase == Phase::return_confirmed || observation.phase == Phase::occupied;
        const bool explicitly_settled = direction == LearnedDirection::away
            ? observation.transition == Transition::enter_away
            : observation.transition == Transition::confirm_return;
        if (timed_out_clear_) {
            const auto expired = *timed_out_clear_;
            if (direction != expired.direction || !matching || !settled) {
                timed_out_clear_.reset();
                require_retry_hold_ = true;
            } else if (frame.received_at - expired.issued_at > camera_window_ms_) {
                timed_out_clear_.reset();
                if (next_id_ == UINT64_MAX) {
                    freeze();
                    return {observation, {}, false, true};
                }
                approved_ = LearnedTicket{epoch_, ++next_id_, direction, LearnedCertainty::settled_radar,
                                          frame.received_at};
                return {observation, approved_, true, false, true, direction, 0};
            } else {
                return {observation, {}, true, false};
            }
        }

        // Re-open only the first veto. A second camera ticket must be
        // confirmed, even for settled radar (including after a timeout).
        if (verify_again && matching && return_vetoed() &&
            blocked_->certainty != LearnedCertainty::return_recheck) {
            blocked_.reset();
            require_retry_hold_ = true;
        }
        // A camera-only decision cannot promote the model's internal phase.
        // A clear match still needs its transition or an independent hold.
        if (blocked_ && blocked_->direction == direction) {
            if (match && !matching) blocked_.reset();
            // An inconclusive camera on ambiguous radar only blocks that
            // ambiguous episode. Independently clear radar may qualify now,
            // but neither an explicit veto nor an unchanged tie may retry.
            const bool independent_clear = matching &&
                blocked_ && blocked_->certainty == LearnedCertainty::camera_boundary &&
                blocked_->verdict == LearnedVerdict::unavailable_or_inconclusive;
            if (!independent_clear) {
                cancel();
                return {observation, {}, true, false};
            }
        }

        const bool camera_allowed = direction == LearnedDirection::away ? camera_away : camera_return;
        const bool boundary = !match && camera_allowed && cross_boundary(observation.match);
        if (!matching && !boundary) {
            cancel();
            return {observation, {}, true, false};
        }

        const auto certainty = verify_again ? LearnedCertainty::return_recheck :
            boundary ? LearnedCertainty::camera_boundary : LearnedCertainty::settled_radar;
        if (!pending_ || pending_->certainty != certainty || pending_->direction != direction) {
            cancel();
            pending_ = Pending{direction, certainty, frame.received_at};
        }
        const auto elapsed = frame.received_at - pending_->since;
        const auto delay = direction == LearnedDirection::away ? timing_.away_ms : timing_.return_ms;
        const bool elapsed_hold = elapsed != 0 && elapsed >= delay;
        if (!ticket_ && !approved_ &&
            ((!require_retry_hold_ && !boundary && settled && explicitly_settled) || elapsed_hold)) {
            if (next_id_ == UINT64_MAX) {
                freeze();
                return {observation, {}, false, true};
            }
            blocked_.reset();
            ticket_ = LearnedTicket{epoch_, ++next_id_, direction, certainty, frame.received_at};
        }
        return {observation, ticket_, true, false, false, direction,
                ticket_ || approved_ || elapsed >= delay ? 0 : delay - elapsed};
    }

    // Consume one camera/settled-radar outcome without changing logical state.
    // A backend may still deny scope or fail, and the ticket must not then be
    // mistaken for a previous physical or logical display transition.
    std::optional<LearnedDirection> complete(LearnedTicket ticket, LearnedVerdict verdict, Time now) {
        expire_ticket(now);
        if (!fresh_at(now) || !ticket_ || ticket != *ticket_) return std::nullopt;
        const bool resolved = verdict == LearnedVerdict::confirms ||
            (verdict == LearnedVerdict::unavailable_or_inconclusive && ticket.certainty == LearnedCertainty::settled_radar);
        if (!resolved) {
            cancel();
            blocked_ = Blocked{ticket.direction, ticket.certainty, verdict};
            return std::nullopt;
        }
        ticket_.reset();
        approved_ = ticket;
        return ticket.direction;
    }

    // Reserve exactly once, with current freshness and the original absolute
    // deadline checked at submission. The caller must reserve immediately
    // before its scoped, synchronous backend call and finish it exactly once.
    std::optional<LearnedSubmission> reserve_dispatch(LearnedTicket ticket, Time now) {
        expire_ticket(now);
        if (submitted_ || !fresh_at(now) || !approved_ || ticket != *approved_) return std::nullopt;
        submitted_ = LearnedSubmission{ticket, now};
        cancel();
        return submitted_;
    }

    // Acceptance of this exact reserved policy request is not evidence of
    // physical illumination. Its result still counts across the deadline:
    // the scoped authorization was checked immediately before submission.
    bool acknowledge_dispatch(LearnedSubmission submission, bool accepted) {
        if (!submitted_ || submission != *submitted_ || !bound_ ||
            submission.ticket.epoch != epoch_) return false;
        submitted_.reset();
        cancel();
        require_retry_hold_ = !accepted;
        if (accepted) {
            away_ = submission.ticket.direction == LearnedDirection::away;
            if (!away_) external_return_ = false;
        }
        return true;
    }

private:
    struct Blocked { LearnedDirection direction; LearnedCertainty certainty; LearnedVerdict verdict; };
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

    bool fresh_at(Time now) const {
        return bound_ && synchronized_ && last_ && now >= *last_ && now - *last_ < timing_.stale_ms;
    }

    void expire_ticket(Time now) {
        const auto candidate = ticket_ ? ticket_ : approved_;
        if (candidate && now >= candidate->issued_at && now - candidate->issued_at >= camera_window_ms_) {
            if (ticket_ && candidate->certainty == LearnedCertainty::settled_radar)
                timed_out_clear_ = candidate;
            else if (ticket_)
                blocked_ = Blocked{candidate->direction, candidate->certainty, LearnedVerdict::unavailable_or_inconclusive};
            else
                require_retry_hold_ = true; // approval was never submitted; qualify again
            cancel();
        }
    }

    void cancel() { pending_.reset(); ticket_.reset(); approved_.reset(); }

    Timing timing_;
    Time camera_window_ms_;
    std::uint64_t epoch_ = 0;
    std::uint64_t next_id_ = 0;
    bool bound_ = false;
    bool synchronized_ = false;
    bool away_ = false;
    bool external_return_ = false;
    bool require_retry_hold_ = false;
    std::optional<NativeFrameIdentity> seen_;
    std::optional<Time> last_;
    std::optional<Blocked> blocked_;
    std::optional<Pending> pending_;
    std::optional<LearnedTicket> ticket_;
    std::optional<LearnedTicket> approved_;
    std::optional<LearnedTicket> timed_out_clear_;
    std::optional<LearnedSubmission> submitted_;
};

} // namespace pressense::calibrated
