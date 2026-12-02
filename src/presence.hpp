#pragma once

#include "effects.hpp"
#include "radar.hpp"

#include <array>
#include <cstdint>
#include <filesystem>
#include <optional>
#include <string_view>

namespace pressense {

using Millis = std::uint64_t;

// Zero disables a gate; enabled thresholds are energies from 1 to 100.
using Thresholds = std::array<int, gate_count>;

enum class Target { fixed, distance };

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
    Animation animation = Animation::linear;
    EffectCurve effect_curve = default_effect_curve;
    int effect_intensity = 100;
    int effect_black_point = 0;
    bool reduced_motion = false;
    int distance_near_gate = 1;
    int distance_far_gate = 3;
    int distance_opacity = 35;
    Millis distance_debounce_ms = 250;
    PowerPolicy power;
};

enum class State { unknown, present, pending, away };
enum class Reason { startup, motion, still, no_evidence, absence, stale, disconnected,
                    paused, resumed, reloaded, finished, display_changed, connected };

std::string_view name(State state);
std::string_view name(Reason reason);
Config read_config(const std::filesystem::path& path, Config defaults = {});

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
    void tick(Millis now);
    void reset(Reason reason);
    void reconfigure(Config config);
    std::optional<Millis> deadline() const;

    State state() const { return state_; }
    Reason reason() const { return reason_; }
    int margin() const { return margin_; }
    std::optional<int> gate() const { return gate_; }
    bool has_return_evidence() const { return return_since_.has_value(); }

private:
    Config config_;
    State state_ = State::unknown;
    Reason reason_ = Reason::startup;
    int margin_ = -100;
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
    Agent(Config config, Display& display) : presence_(config), config_(config), display_(display) {}

    void observe(Millis now, const Sample& sample);
    void tick(Millis now);
    void reset(Millis now, Reason reason);
    void pause(Millis now, bool value);
    void reconfigure(Millis now, Config config);
    std::optional<Millis> deadline() const;

    const Presence& presence() const { return presence_; }
    bool paused() const { return paused_; }
    bool display_ok() const { return display_ok_; }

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
};

} // namespace pressense
