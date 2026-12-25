#include "camera_presence.hpp"

#include <array>
#include <charconv>

namespace pressense {
namespace {

constexpr Millis attempt_interval = 3000;
constexpr Millis error_backoff = 20000;
constexpr Millis sleep_veto_grace = 15000;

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

std::optional<unsigned> camera_sensitivity(std::string_view id, std::string_view level) {
    if (id.size() != 64 || id.find_first_not_of("0123456789abcdef") != id.npos || level.empty())
        return std::nullopt;
    unsigned sensitivity = 0;
    const auto* end = level.data() + level.size();
    const auto parsed = std::from_chars(level.data(), end, sensitivity);
    if (parsed.ec != std::errc{} || parsed.ptr != end || sensitivity < 1 || sensitivity > 100)
        return std::nullopt;
    return sensitivity;
}

void CameraGate::cancel() {
    if (capturing_) probe_->cancel();
    capturing_ = false;
    deadline_.reset();
    phase_.reset();
    attempts_ = 0;
    held_ = false;
}

CameraDecision camera_decision(CameraPhase phase, CameraResult result, bool clear_radar) {
    if (result == CameraResult::clear)
        return phase == CameraPhase::wake ? CameraDecision::veto_wake : CameraDecision::proceed;
    if (result == CameraResult::person)
        return phase == CameraPhase::sleep ? CameraDecision::os_idle : CameraDecision::proceed;
    return clear_radar ? CameraDecision::proceed : CameraDecision::hold;
}

CameraDecision CameraGate::finish(Millis now, CameraResult result, bool clear_radar) {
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
    const auto decision = camera_decision(phase, result, clear_radar);
    if (decision == CameraDecision::hold) {
        deadline_.reset();
        held_ = true;
    } else {
        cancel();
    }
    return decision;
}

CameraDecision CameraGate::check(Millis now, CameraPhase phase, const CameraSettings& settings, bool clear_radar) {
    const bool enabled = settings.master && (phase == CameraPhase::sleep ? settings.before_sleep : settings.before_wake);
    if (phase_ && *phase_ != phase) cancel();
    if (!enabled) {
        cancel();
        return CameraDecision::proceed;
    }
    phase_ = phase;
    if (held_) {
        if (!clear_radar) return CameraDecision::hold;
        cancel();
        return CameraDecision::proceed;
    }
    if (capturing_) {
        if (now >= *deadline_) return finish(now, CameraResult::timeout, clear_radar);
        if (const auto result = probe_->take_result()) return finish(now, *result, clear_radar);
        return CameraDecision::waiting;
    }
    if (deadline_ && now < *deadline_) return CameraDecision::waiting;
    if (!probe_ || !probe_->capabilities().available || settings.device.empty()) return finish(now, CameraResult::unavailable, clear_radar);
    if (now < next_capture_) return finish(now, CameraResult::limited, clear_radar);
    const auto sensitivity = phase == CameraPhase::sleep ? settings.sleep_sensitivity : settings.wake_sensitivity;
    next_capture_ = now + attempt_interval;
    ++attempts_;
    if (!probe_->start(settings.device, sensitivity)) return finish(now, CameraResult::unavailable, clear_radar);
    capturing_ = true;
    started_ = now;
    deadline_ = now + camera_capture_limit;
    return CameraDecision::waiting;
}

} // namespace pressense
