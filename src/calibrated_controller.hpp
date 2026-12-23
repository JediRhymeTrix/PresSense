#pragma once

#include "calibrated_dispatch.hpp"
#include "calibrated_profile.hpp"
#include "camera_presence.hpp"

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

    bool bind_attested(const ProfileApproval& profile, std::uint64_t epoch, CameraSettings camera) {
        if (mode_ == Mode::active || mode_ == Mode::frozen || epoch <= epoch_) return false;
        auto evaluator = NativeRadarEvaluation::for_verified_transport(profile.model, profile.timing, epoch);
        if (!evaluator) return false;
        gate_.emplace(profile.timing);
        if (!gate_->bind_verified_epoch(epoch)) return false;
        epoch_ = epoch;
        sequence_ = 0;
        eval_.emplace(std::move(*evaluator));
        settings_ = std::move(camera);
        mode_ = Mode::synchronizing;
        return true;
    }

    void invalidate() {
        cancel_camera();
        if (gate_) gate_->freeze();
        eval_.reset();
        if (owns_policy()) mode_ = Mode::frozen;
        else mode_ = Mode::legacy;
        evidence_ = {};
    }

    // Only the display owner can establish that releasing exclusive policy
    // ownership is safe (no pending or owned dark state).
    void release(bool safe) {
        invalidate();
        if (safe) mode_ = Mode::legacy;
    }

    bool owns_policy() const { return mode_ == Mode::active || mode_ == Mode::frozen; }
    Mode mode() const { return mode_; }
    const Observation& evidence() const { return evidence_; }
    std::optional<Time> camera_deadline() const {
        return camera_started_ ? std::optional(*camera_started_ + camera_capture_limit) : std::nullopt;
    }

    template<class Scope, class Dispatch>
    void frame(std::uint64_t epoch, Time now, const Sample& sample, bool safe_occupied,
               const CameraSettings& camera, Scope scope, Dispatch dispatch) {
        if (!eval_ || epoch != epoch_) return;
        if (camera != settings_ || sequence_ == UINT64_MAX) { invalidate(); return; }
        const auto id = NativeFrameIdentity{now, ++sequence_, epoch};
        const auto output = gate_->observe(id, eval_->observe(id, sample), safe_occupied,
            camera.master && camera.before_sleep, camera.master && camera.before_wake);
        evidence_ = output.evidence;
        if (output.frozen) {
            if (mode_ == Mode::active) invalidate();
            return;
        }
        if (!output.synchronized) return;
        mode_ = Mode::active;
        if (ticket_ && output.request != ticket_) cancel_camera();
        if (!output.request) return;
        if (!scope(output.request->direction)) { invalidate(); return; }
        if (output.radar_fallback) {
            submit(*output.request, now, scope, dispatch);
            return;
        }
        const auto ticket = *output.request;
        if (ticket_) { tick(now, camera, scope, dispatch); return; }
        const bool away = ticket.direction == LearnedDirection::away;
        if (!settings_.master || !(away ? settings_.before_sleep : settings_.before_wake)) {
            finish(ticket, LearnedVerdict::unavailable_or_inconclusive, now, scope, dispatch);
            return;
        }
        if (!camera_ || !camera_->capabilities().available || now > UINT64_MAX - camera_capture_limit ||
            !camera_->start(settings_.device, away ? settings_.sleep_sensitivity : settings_.wake_sensitivity)) {
            finish(ticket, LearnedVerdict::unavailable_or_inconclusive, now, scope, dispatch);
            return;
        }
        ticket_ = ticket;
        camera_started_ = now;
    }

    template<class Scope, class Dispatch>
    void tick(Time now, const CameraSettings& camera, Scope scope, Dispatch dispatch) {
        if (!eval_ || mode_ != Mode::active) return;
        if (settings_ != camera || eval_->tick(now).phase == Phase::unobserved) {
            invalidate();
            return;
        }
        if (!ticket_) return;
        const auto ticket = *ticket_;
        if (!scope(ticket.direction)) { invalidate(); return; }
        const auto result = now >= *camera_deadline() ? std::optional(CameraResult::timeout) : camera_->take_result();
        if (!result) return;
        const auto verdict = *result != CameraResult::person && *result != CameraResult::clear
            ? LearnedVerdict::unavailable_or_inconclusive
            : (*result == CameraResult::person) == (ticket.direction == LearnedDirection::returning)
                ? LearnedVerdict::confirms : LearnedVerdict::contradicts;
        cancel_camera();
        finish(ticket, verdict, now, scope, dispatch);
    }

private:
    void cancel_camera() {
        if (ticket_) camera_->cancel();
        ticket_.reset();
        camera_started_.reset();
    }

    template<class Scope, class Dispatch>
    void finish(LearnedTicket ticket, LearnedVerdict verdict, Time now, Scope scope, Dispatch dispatch) {
        if (gate_->complete(ticket, verdict, now)) submit(ticket, now, scope, dispatch);
    }

    template<class Scope, class Dispatch>
    void submit(LearnedTicket ticket, Time now, Scope scope, Dispatch dispatch) {
        if (!scope(ticket.direction)) return;
        if (const auto submission = gate_->reserve_dispatch(ticket, now))
            gate_->acknowledge_dispatch(*submission, dispatch(ticket.direction));
    }

    CameraProbe* camera_;
    Mode mode_ = Mode::legacy;
    std::uint64_t epoch_ = 0;
    std::uint64_t sequence_ = 0;
    CameraSettings settings_;
    Observation evidence_;
    std::optional<NativeRadarEvaluation> eval_;
    std::optional<LearnedHandoff> gate_;
    std::optional<LearnedTicket> ticket_;
    std::optional<Time> camera_started_;
};

} // namespace pressense::calibrated
