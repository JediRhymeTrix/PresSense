#include "camera_presence.hpp"

#include <array>

namespace pressense {
namespace {

constexpr Millis capture_limit = 1800;
constexpr Millis attempt_interval = 3000;
constexpr Millis error_backoff = 20000;
constexpr Millis sleep_veto_grace = 15000;
constexpr Millis clear_wake_grace = 1000;

constexpr std::array<std::string_view, 10> outcomes{
    "person", "clear", "dark", "uncertain", "denied", "busy", "missing", "timeout", "unavailable", "limited"};

} // namespace

std::string_view name(CameraPhase phase) { return phase == CameraPhase::sleep ? "sleep" : "wake"; }
std::string_view name(CameraResult result) { return outcomes[static_cast<std::size_t>(result)]; }
int camera_exit_code(CameraResult result) { return 40 + static_cast<int>(result); }
CameraResult camera_result_from_exit(int code) {
    if (code < 40 || code >= 40 + static_cast<int>(outcomes.size())) return CameraResult::unavailable;
    return static_cast<CameraResult>(code - 40);
}

void CameraGate::cancel() {
    if (capturing_) probe_->cancel();
    capturing_ = false;
    deadline_.reset();
    phase_.reset();
    attempts_ = 0;
}

CameraDecision CameraGate::finish(Millis now, CameraResult result) {
    const auto phase = *phase_;
    const auto elapsed = capturing_ ? now - started_ : 0;
    if (capturing_) probe_->cancel();
    capturing_ = false;
    if (report_) report_(now, phase, result, elapsed);

    if (result != CameraResult::clear && result != CameraResult::person && result != CameraResult::limited) {
        next_capture_ = now + error_backoff;
    }
    if (phase == CameraPhase::sleep && result == CameraResult::person && attempts_ == 1) {
        deadline_ = now + sleep_veto_grace;
        return CameraDecision::waiting;
    }
    if (phase == CameraPhase::wake && result == CameraResult::clear) {
        deadline_ = now + clear_wake_grace;
        return CameraDecision::waiting;
    }
    cancel();
    if (phase == CameraPhase::wake || result == CameraResult::clear) return CameraDecision::proceed;
    return CameraDecision::os_idle;
}

CameraDecision CameraGate::check(Millis now, CameraPhase phase, const CameraSettings& settings) {
    const bool enabled = settings.master && (phase == CameraPhase::sleep ? settings.before_sleep : settings.before_wake);
    if (phase_ && *phase_ != phase) cancel();
    if (!enabled) {
        cancel();
        return CameraDecision::proceed;
    }
    phase_ = phase;
    if (capturing_) {
        if (now >= *deadline_) return finish(now, CameraResult::timeout);
        if (const auto result = probe_->take_result()) return finish(now, *result);
        return CameraDecision::waiting;
    }
    if (deadline_) {
        if (now < *deadline_) return CameraDecision::waiting;
        if (phase == CameraPhase::wake) {
            cancel();
            return CameraDecision::proceed;
        }
    }
    if (!probe_ || settings.device.empty()) return finish(now, CameraResult::unavailable);
    if (now < next_capture_) return finish(now, CameraResult::limited);
    const auto sensitivity = phase == CameraPhase::sleep ? settings.sleep_sensitivity : settings.wake_sensitivity;
    next_capture_ = now + attempt_interval;
    ++attempts_;
    if (!probe_->start(settings.device, sensitivity)) return finish(now, CameraResult::unavailable);
    capturing_ = true;
    started_ = now;
    deadline_ = now + capture_limit;
    return CameraDecision::waiting;
}

} // namespace pressense
