#pragma once

#include "calibrated_dispatch.hpp"
#include "calibrated_profile.hpp"
#include "camera_presence.hpp"
#include <type_traits>

namespace pressense::calibrated {

// Scope and backend are always provided by the native display owner. This
// controller never opens a port, configures a display, or touches sign-in.
class LearnedController {
public:
    enum class Mode { legacy, synchronizing, active, frozen };
    explicit LearnedController(CameraProbe* camera) : camera_(camera) {}
    ~LearnedController() { cancel_camera(); }
    LearnedController(const LearnedController&) = delete;
    LearnedController& operator=(const LearnedController&) = delete;

    bool bind_attested(const ProfileApproval& profile, std::uint64_t epoch, CameraSettings camera,
                       bool preserve_frozen_owner = false, bool recover_owned_away = false) {
        if (mode_ == Mode::active || (mode_ == Mode::frozen && !preserve_frozen_owner) || epoch <= epoch_)
            return false;
        freeze_legacy_ = freeze_legacy_ || mode_ == Mode::frozen;
        auto evaluator = NativeRadarEvaluation::for_verified_transport(profile.model, profile.timing, epoch);
        if (!evaluator) return false;
        gate_.emplace(profile.timing);
        if (!gate_->bind_verified_epoch(epoch, recover_owned_away)) return false;
        epoch_ = epoch;
        sequence_ = 0;
        external_return_ = false;
        stale_rebind_needed_ = false;
        eval_.emplace(std::move(*evaluator));
        settings_ = std::move(camera);
        mode_ = Mode::synchronizing;
        return true;
    }

    void invalidate() {
        stale_rebind_needed_ = false;
        cancel_camera();
        if (gate_) gate_->freeze();
        eval_.reset();
        if (owns_policy()) mode_ = Mode::frozen;
        else mode_ = Mode::legacy;
        evidence_ = {};
        pending_direction_.reset();
        pending_remaining_ = 0;
    }

    // Only the display owner can establish that releasing exclusive policy
    // ownership is safe (no pending or owned dark state).
    void release(bool safe) {
        invalidate();
        if (safe) {
            mode_ = Mode::legacy;
            freeze_legacy_ = false;
        }
    }

    void external_return(bool wanted) {
        if (mode_ != Mode::active || !gate_ || external_return_ == wanted) return;
        external_return_ = wanted;
        if (gate_->external_return(wanted)) cancel_camera();
    }

    void abandon_unperformed_departure() {
        if (mode_ != Mode::active || !gate_) return;
        cancel_camera();
        gate_->abandon_unperformed_departure();
        pending_direction_.reset();
        pending_remaining_ = 0;
    }

    bool take_stale_rebind() { return std::exchange(stale_rebind_needed_, false); }

    bool owns_policy() const { return mode_ == Mode::active || mode_ == Mode::frozen || freeze_legacy_; }
    Mode mode() const { return mode_; }
    bool accepts_epoch(std::uint64_t epoch) const { return eval_ && epoch == epoch_; }
    const Observation& evidence() const { return evidence_; }
    bool return_vetoed() const { return mode_ == Mode::active && gate_ && gate_->return_vetoed(); }
    bool recheck_denied() const { return mode_ == Mode::active && gate_ && gate_->recheck_denied(); }
    std::optional<LearnedDirection> pending_direction() const { return pending_direction_; }
    Time pending_remaining() const { return pending_remaining_; }
    std::optional<CameraPhase> verifying_phase() const {
        if (!ticket_) return std::nullopt;
        return ticket_->direction == LearnedDirection::away ? CameraPhase::sleep : CameraPhase::wake;
    }
    std::optional<Time> camera_deadline() const {
        return camera_started_ ? std::optional(*camera_started_ + camera_capture_limit) : std::nullopt;
    }

    template<class Scope, class Dispatch, class CameraAccess = bool, class FreshEvidence = std::nullptr_t>
    void frame(std::uint64_t epoch, Time now, const Sample& sample, bool safe_occupied,
               const CameraSettings& camera, Scope scope, Dispatch dispatch, CameraAccess camera_access = true,
               FreshEvidence fresh = nullptr, ReturnAttempt attempt = ReturnAttempt::first) {
        if (!eval_ || epoch != epoch_) return;
        if (camera != settings_ || sequence_ == UINT64_MAX) { invalidate(); return; }
        const auto id = NativeFrameIdentity{now, ++sequence_, epoch};
        const auto output = gate_->observe(id, eval_->observe(id, sample), safe_occupied,
            camera.master && camera.before_sleep, camera.master && camera.before_wake, attempt);
        evidence_ = output.evidence;
        pending_direction_ = output.pending_direction;
        pending_remaining_ = output.pending_remaining;
        if (output.frozen) {
            if (mode_ == Mode::active) stale();
            return;
        }
        if (!output.synchronized) return;
        mode_ = Mode::active;
        freeze_legacy_ = false;
        // Confirmed radar state precedes downstream display and camera policy.
        if constexpr (!std::is_same_v<FreshEvidence, std::nullptr_t>) fresh(output.evidence);
        if (ticket_ && output.request != ticket_) cancel_camera();
        if (!output.request) return;
        if (!scope(output.request->direction)) { invalidate(); return; }
        if (output.radar_fallback) {
            submit(*output.request, now, scope, dispatch);
            return;
        }
        const auto ticket = *output.request;
        if (ticket_) { tick(now, camera, scope, dispatch, camera_access); return; }
        const bool away = ticket.direction == LearnedDirection::away;
        if (!settings_.master || !(away ? settings_.before_sleep : settings_.before_wake)) {
            finish(ticket, LearnedVerdict::unavailable_or_inconclusive, now, scope, dispatch);
            return;
        }
        if (!can_capture(camera_access) || !camera_ || !camera_->capabilities().available || now > UINT64_MAX - camera_capture_limit ||
            !camera_->start(settings_.device, away ? settings_.sleep_sensitivity : settings_.wake_sensitivity)) {
            finish(ticket, LearnedVerdict::unavailable_or_inconclusive, now, scope, dispatch);
            return;
        }
        ticket_ = ticket;
        camera_started_ = now;
    }

    template<class Scope, class Dispatch, class CameraAccess = bool>
    void tick(Time now, const CameraSettings& camera, Scope scope, Dispatch dispatch, CameraAccess camera_access = true) {
        if (!eval_ || mode_ != Mode::active) return;
        if (settings_ != camera) { invalidate(); return; }
        if (eval_->tick(now).phase == Phase::unobserved) { stale(); return; }
        if (!ticket_) return;
        const auto ticket = *ticket_;
        if (!scope(ticket.direction)) { invalidate(); return; }
        const auto result = !can_capture(camera_access) ? std::optional(CameraResult::unavailable) :
            now >= *camera_deadline() ? std::optional(CameraResult::timeout) : camera_->take_result();
        if (!result) return;
        const auto verdict = *result != CameraResult::person && *result != CameraResult::clear
            ? LearnedVerdict::unavailable_or_inconclusive
            : (*result == CameraResult::person) == (ticket.direction == LearnedDirection::returning)
                ? LearnedVerdict::confirms : LearnedVerdict::contradicts;
        cancel_camera();
        finish(ticket, verdict, now, scope, dispatch);
    }

private:
    void stale() {
        invalidate();
        stale_rebind_needed_ = true;
    }

    static bool can_capture(const auto& allowed) {
        if constexpr (requires { allowed(); }) return allowed();
        else return allowed;
    }

    void cancel_camera() {
        if (ticket_) camera_->cancel();
        ticket_.reset();
        camera_started_.reset();
    }

    template<class Scope, class Dispatch>
    void finish(LearnedTicket ticket, LearnedVerdict verdict, Time now, Scope scope, Dispatch dispatch) {
        if (gate_->complete(ticket, verdict, now)) submit(ticket, now, scope, dispatch);
        else {
            pending_direction_.reset();
            pending_remaining_ = 0;
        }
    }

    template<class Scope, class Dispatch>
    void submit(LearnedTicket ticket, Time now, Scope scope, Dispatch dispatch) {
        if (!scope(ticket.direction)) return;
        if (const auto submission = gate_->reserve_dispatch(ticket, now)) {
            const bool accepted = dispatch(ticket.direction);
            if (gate_->acknowledge_dispatch(*submission, accepted) && accepted) {
                pending_direction_.reset();
                pending_remaining_ = 0;
            }
        }
    }

    CameraProbe* camera_;
    Mode mode_ = Mode::legacy;
    bool external_return_ = false;
    bool freeze_legacy_ = false;
    bool stale_rebind_needed_ = false;
    std::uint64_t epoch_ = 0;
    std::uint64_t sequence_ = 0;
    CameraSettings settings_;
    Observation evidence_;
    std::optional<LearnedDirection> pending_direction_;
    Time pending_remaining_ = 0;
    std::optional<NativeRadarEvaluation> eval_;
    std::optional<LearnedHandoff> gate_;
    std::optional<LearnedTicket> ticket_;
    std::optional<Time> camera_started_;
};

} // namespace pressense::calibrated
