#pragma once

#include <cstdint>
#include <functional>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

namespace pressense {

using Millis = std::uint64_t;

enum class CameraPhase { sleep, wake };
enum class CameraResult { person, clear, dark, uncertain, denied, busy, missing, timeout, unavailable, limited };
enum class CameraDecision { waiting, proceed, os_idle, veto_wake, hold };
CameraDecision camera_decision(CameraPhase phase, CameraResult result, bool clear_radar);

struct CameraSettings {
    std::string device;
    bool master = false;
    bool before_sleep = false;
    bool before_wake = false;
    unsigned sleep_sensitivity = 65;
    unsigned wake_sensitivity = 65;
    bool operator==(const CameraSettings&) const = default;
};

std::string_view name(CameraPhase phase);
std::string_view name(CameraResult result);
int camera_exit_code(CameraResult result);
CameraResult camera_result_from_exit(int code);
std::optional<unsigned> camera_sensitivity(std::string_view id, std::string_view level);

enum class VerifierConsent { platform_prompt, privacy_settings, device_access, synthetic };

struct VerifierCapabilities {
    std::string_view adapter;
    VerifierConsent consent;
    bool selectable_device;
    bool available;
};

inline constexpr Millis camera_capture_limit = 1800;

class CameraProbe {
public:
    virtual ~CameraProbe() = default;
    virtual VerifierCapabilities capabilities() const = 0;
    virtual bool start(std::string_view device, unsigned sensitivity) = 0;
    virtual std::optional<CameraResult> take_result() = 0;
    virtual void cancel() = 0;
};

class CameraGate {
public:
    using Report = std::function<void(Millis, CameraPhase, CameraResult, Millis)>;

    CameraGate(CameraProbe* probe, Report report) : probe_(probe), report_(std::move(report)) {}
    ~CameraGate() { cancel(); }
    CameraGate(const CameraGate&) = delete;
    CameraGate& operator=(const CameraGate&) = delete;

    CameraDecision check(Millis now, CameraPhase phase, const CameraSettings& settings, bool clear_radar = true);
    void cancel();
    std::optional<Millis> deadline() const { return deadline_; }
    bool active() const { return phase_.has_value(); }
    bool cooling_down(Millis now) const { return now < next_capture_; }
    std::optional<CameraPhase> capturing_phase() const { return capturing_ ? phase_ : std::nullopt; }

private:
    CameraDecision finish(Millis now, CameraResult result, bool clear_radar);

    CameraProbe* probe_;
    Report report_;
    std::optional<CameraPhase> phase_;
    std::optional<Millis> deadline_;
    Millis next_capture_ = 0;
    Millis started_ = 0;
    unsigned attempts_ = 0;
    bool capturing_ = false;
    bool held_ = false;
};

} // namespace pressense
