#pragma once

#include "camera_presence.hpp"
#include "calibrated_profile.hpp"
#include "effects.hpp"
#include "presence_source.hpp"

#include <array>
#include <cstdint>
#include <filesystem>
#include <optional>
#include <string>
#include <string_view>

namespace pressense {

// Zero disables a gate; enabled thresholds are energies from 1 to 100.
using Thresholds = std::array<int, gate_count>;

enum class Target { fixed, distance };
enum class AwayAction { sleep, os_idle, software_shade, system_screensaver };

struct PowerPolicy {
    bool display = false;
    bool system = false;
    Millis lock_ms = 0;

    bool operator==(const PowerPolicy&) const = default;
};

struct Config {
    Thresholds motion{0, 45, 40, 45, 0, 0, 0, 0, 0};
    Thresholds still{0, 0, 36, 40, 0, 0, 0, 0, 0};
    Millis absence_ms = 60'000;
    Millis return_ms = 80;
    Millis stale_ms = 900;
    Millis fade_ms = 1500;
    int hysteresis = 7;
    int opacity = 65;
    Target target = Target::fixed;
    Animation animation = Animation::instant;
    EffectCurve effect_curve = default_effect_curve;
    int effect_intensity = 100;
    int effect_black_point = 0;
    bool reduced_motion = false;
    int distance_near_gate = 1;
    int distance_far_gate = 3;
    int distance_opacity = 35;
    Millis distance_debounce_ms = 250;
    PowerPolicy power;
    bool linux_experimental_dpms = false;
    AwayAction away_action = AwayAction::sleep;
    bool pause_media_on_idle = false;
    bool media_pause_toggle = false;
    bool media_resume_on_return = false;
    bool shade_dismiss_input = true;
    bool shade_blank = false;
    std::string wake_route_port;
    CameraSettings camera;
    calibrated::ProfileApprovalResult calibration;
};

enum class State { unknown, present, pending, away };
enum class Reason { startup, motion, still, no_evidence, absence, stale, disconnected,
                    paused, resumed, reloaded, finished, display_changed, connected, source_present };

std::string_view name(State state);
std::string_view name(Reason reason);
// Existing global profiles missing away_action migrate to OS idle. Group overrides
// inherit their global selection and cannot configure session-wide power.
Config read_config(const std::filesystem::path& path);
Config bind_wake_route(Config config, std::string_view current_port);
Config read_config(const std::filesystem::path& path, Config inherited);

struct Evidence {
    int margin;
    Reason kind;
    std::optional<int> gate;
};

Evidence strongest(const Config& config, const Sample& sample, bool holding);

class Presence {
public:
    explicit Presence(Config config) : config_(config) {}

    void observe(Millis now, const Sample& sample);
    void observe_reading(Millis now, const PresenceReading& reading);
    void tick(Millis now);
    void reset(Reason reason);
    void reconfigure(Config config);
    std::optional<Millis> deadline() const;

    Millis stale_ms() const { return config_.stale_ms; }
    bool fresh_at(Millis now) const { return last_ && now >= *last_ && now - *last_ < stale_ms(); }
    State state() const { return state_; }
    Reason reason() const { return reason_; }
    int margin() const { return margin_; }
    bool borderline_gates() const { return gate_evidence_ && margin_ >= -2 && margin_ <= 2; }
    std::optional<int> gate() const { return gate_; }
    bool has_return_evidence() const { return return_since_.has_value(); }
    std::string_view pending_transition() const {
        if (return_since_) return "return";
        return state_ == State::pending && absent_since_ ? "away" : "none";
    }
    Millis transition_remaining(Millis now) const {
        const auto remaining = [now](Millis began, Millis delay) {
            return now >= began + delay ? 0 : began + delay - now;
        };
        if (return_since_) return remaining(*return_since_, config_.return_ms);
        return state_ == State::pending && absent_since_ ? remaining(*absent_since_, config_.absence_ms) : 0;
    }

private:
    void observe_evidence(Millis now, Evidence evidence);
    Config config_;
    State state_ = State::unknown;
    Reason reason_ = Reason::startup;
    int margin_ = -100;
    bool gate_evidence_ = false;
    std::optional<int> gate_;
    std::optional<Millis> last_;
    std::optional<Millis> absent_since_;
    std::optional<Millis> return_since_;
};

class Display {
public:
    virtual ~Display() = default;
    virtual bool shade(Shade shade) = 0;
};

class Agent {
public:
    Agent(Config config, Display& display, bool transition_only = false)
        : presence_(config), config_(config), display_(display), transition_only_(transition_only) {}

    void pre_sleep(Millis now, bool enabled);
    // The policy owner supplies only a previously accepted state, never a tentative match.
    void approved_render_state(Millis now, std::optional<State> state);
    Millis effect_end() const { return next_step_ ? fade_start_ + duration_ : 0; }
    bool animating() const { return next_step_.has_value(); }

    void observe(Millis now, const Sample& sample);
    void observe_reading(Millis now, const PresenceReading& reading);
    void tick(Millis now);
    void reset(Millis now, Reason reason);
    void pause(Millis now, bool value);
    void reconfigure(Millis now, Config config);
    std::optional<Millis> deadline() const;

    const Presence& presence() const { return presence_; }
    bool paused() const { return paused_; }
    bool display_ok() const { return display_ok_; }
    bool shade_applied() const { return applied_.opacity > 0; }

private:
    void render(Millis now);
    void apply(Shade shade);
    void update_distance(Millis now);
    void reset_distance();

    Presence presence_;
    Config config_;
    Display& display_;
    Millis fade_start_ = 0;
    std::optional<Millis> next_step_;
    Shade applied_{};
    int starting_opacity_ = 0;
    int requested_ = 0;
    Animation effect_ = Animation::instant;
    Millis duration_ = 0;

    bool distance_armed_ = false;
    int distance_target_ = 0;
    std::optional<int> candidate_gate_;
    Millis candidate_since_ = 0;
    bool paused_ = false;
    bool display_ok_ = true;
    bool transition_only_;
    std::optional<State> approved_render_state_;
    bool pre_sleep_ = false;
};

} // namespace pressense
