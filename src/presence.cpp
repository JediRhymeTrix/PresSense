#include "presence.hpp"

#include <charconv>
#include <filesystem>
#include <fstream>
#include <stdexcept>
#include <string>
#include <unordered_set>

namespace pressense {

std::string_view name(State state) {
    switch (state) {
    case State::unknown: return "unknown";
    case State::present: return "present";
    case State::pending: return "pending";
    case State::away: return "away";
    }
    return "?";
}

std::string_view name(Reason reason) {
    switch (reason) {
    case Reason::startup: return "startup";
    case Reason::motion: return "motion";
    case Reason::still: return "still";
    case Reason::no_evidence: return "no-evidence";
    case Reason::absence: return "absence";
    case Reason::stale: return "stale";
    case Reason::disconnected: return "disconnected";
    case Reason::paused: return "paused";
    case Reason::resumed: return "resumed";
    case Reason::reloaded: return "reloaded";
    case Reason::finished: return "finished";
    case Reason::display_changed: return "display-changed";
    case Reason::source_present: return "source present";
    case Reason::connected: return "connected";
    }
    return "?";
}

namespace {

std::string_view trim(std::string_view text) {
    const auto first = text.find_first_not_of(" \t\r");
    if (first == text.npos) {
        return {};
    }
    return text.substr(first, text.find_last_not_of(" \t\r") - first + 1);
}

int number(std::string_view text, int min, int max) {
    text = trim(text);
    if (text.empty()) throw std::runtime_error("missing numeric value");
    int value = 0;
    const auto result = std::from_chars(text.data(), text.data() + text.size(), value);
    if (result.ec != std::errc{} || result.ptr != text.data() + text.size() ||
        value < min || value > max) {
        throw std::runtime_error("invalid value or outside allowed range");
    }
    return value;
}

Thresholds thresholds(std::string_view text) {
    Thresholds values{};
    for (std::size_t gate = 0; gate < values.size(); ++gate) {
        const auto comma = text.find(',');
        if ((comma == text.npos) != (gate == values.size() - 1)) {
            throw std::runtime_error("expected nine comma-separated gate thresholds");
        }
        values[gate] = number(text.substr(0, comma), 0, 100);
        text.remove_prefix(comma == text.npos ? text.size() : comma + 1);
    }
    return values;
}

void setting(Config& config, std::string_view key, std::string_view value) {
    if (key == "target") {
        value = trim(value);
        if (value == "fixed") config.target = Target::fixed;
        else if (value == "distance") config.target = Target::distance;
        else throw std::runtime_error("target must be fixed or distance");
    } else if (key == "animation") {
        const auto animation = animation_by_name(trim(value));
        if (!animation) throw std::runtime_error("unknown animation");
        config.animation = *animation;
    } else if (key == "reduced_motion") {
        value = trim(value);
        if (value == "true") config.reduced_motion = true;
        else if (value == "false") config.reduced_motion = false;
        else throw std::runtime_error("reduced_motion must be true or false");
    } else if (key == "preset_schema") {
        number(value, 1, 1);
    } else if (key == "effect_intensity") {
        config.effect_intensity = std::clamp(number(value, -10000, 10000), 0, 100);
    } else if (key == "effect_curve") {
        config.effect_curve = parse_effect_curve(trim(value));
    } else if (key == "effect_black_point") {
        config.effect_black_point = std::clamp(number(value, -10000, 10000), 0, 35);
    } else if (key == "keep_awake_display" || key == "keep_awake_system") {
        value = trim(value);
        if (value != "true" && value != "false") throw std::runtime_error("keep-awake setting must be true or false");
        (key == "keep_awake_display" ? config.power.display : config.power.system) = value == "true";
    } else if (key == "linux_experimental_dpms") {
        value = trim(value);
        if (value != "true" && value != "false") throw std::runtime_error("linux_experimental_dpms must be true or false");
        config.linux_experimental_dpms = value == "true";
    } else if (key == "away_action") {
        value = trim(value);
        if (value == "sleep") config.away_action = AwayAction::sleep;
        else if (value == "os_idle") config.away_action = AwayAction::os_idle;
        else if (value == "software_shade") config.away_action = AwayAction::software_shade;
        else if (value == "system_screensaver") config.away_action = AwayAction::system_screensaver;
        else throw std::runtime_error("unknown away_action");
    } else if (key == "pause_media_on_idle" || key == "media_pause_toggle" || key == "media_resume_on_return") {
        value = trim(value);
        if (value != "true" && value != "false") throw std::runtime_error("media pause settings must be true or false");
        if (key == "pause_media_on_idle") config.pause_media_on_idle = value == "true";
        else if (key == "media_pause_toggle") config.media_pause_toggle = value == "true";
        else config.media_resume_on_return = value == "true";
    } else if (key == "shade_dismiss_input" || key == "shade_blank") {
        value = trim(value);
        if (value != "true" && value != "false") throw std::runtime_error("shade setting must be true or false");
        (key == "shade_blank" ? config.shade_blank : config.shade_dismiss_input) = value == "true";
    } else if (key == "camera_device") {
        value = trim(value);
        if (!value.empty() && (value.size() != 64 || std::any_of(value.begin(), value.end(), [](char c) {
            return !(c >= '0' && c <= '9') && !(c >= 'a' && c <= 'f');
        }))) throw std::runtime_error("select a camera ID returned by pressense cameras");
        config.camera.device = value;
    } else if (key == "camera_master") {
        value = trim(value);
        if (value != "true" && value != "false") throw std::runtime_error("camera_master must be true or false");
        config.camera.master = value == "true";
    } else if (key == "camera_pre_sleep" || key == "camera_pre_wake") {
        value = trim(value);
        if (value != "true" && value != "false") throw std::runtime_error("camera check must be true or false");
        (key == "camera_pre_sleep" ? config.camera.before_sleep : config.camera.before_wake) = value == "true";
    } else if (key == "camera_sleep_sensitivity" || key == "camera_wake_sensitivity") {
        (key == "camera_sleep_sensitivity" ? config.camera.sleep_sensitivity : config.camera.wake_sensitivity) =
            static_cast<unsigned>(number(value, 1, 100));
    } else if (key == "wake_route_port") {
        value = trim(value);
        if (value.size() > 128 || std::any_of(value.begin(), value.end(), [](unsigned char byte) {
            return byte < 33 || byte > 126;
        })) throw std::runtime_error("expected an explicit ASCII serial port");
        config.wake_route_port = value;
    } else if (key == "auto_lock_ms") config.power.lock_ms = number(value, 0, 3'600'000);
    else if (key == "motion") config.motion = thresholds(value);
    else if (key == "still") config.still = thresholds(value);
    else if (key == "absence_ms") config.absence_ms = number(value, 1000, 3'600'000);
    else if (key == "return_ms") config.return_ms = number(value, 0, 2000);
    else if (key == "stale_ms") config.stale_ms = number(value, 200, 10'000);
    else if (key == "fade_ms") config.fade_ms = number(value, 0, 10'000);
    else if (key == "hysteresis") config.hysteresis = number(value, 0, 30);
    else if (key == "opacity") config.opacity = number(value, 1, 95);
    else if (key == "distance_near_gate") config.distance_near_gate = number(value, 0, 7);
    else if (key == "distance_far_gate") config.distance_far_gate = number(value, 1, 8);
    else if (key == "distance_opacity") config.distance_opacity = number(value, 1, 95);
    else if (key == "distance_debounce_ms") config.distance_debounce_ms = number(value, 0, 2000);
    else throw std::runtime_error("unknown setting");
}

} // namespace

static Config read_config_impl(const std::filesystem::path& path, Config config, bool global);

Config read_config(const std::filesystem::path& path) {
    Config defaults;
    defaults.away_action = AwayAction::os_idle;
    return read_config_impl(path, defaults, true);
}

Config bind_wake_route(Config config, std::string_view current_port) {
    if (current_port == "auto" || config.wake_route_port != current_port) config.wake_route_port.clear();
    return config;
}

Config read_config(const std::filesystem::path& path, Config config) {
    return read_config_impl(path, std::move(config), false);
}

static Config read_config_impl(const std::filesystem::path& path, Config config, bool global) {
    if (!std::filesystem::is_regular_file(path)) throw std::runtime_error("config must be a regular file");
    std::ifstream file(path);
    if (!file) {
        throw std::runtime_error("cannot open config");
    }
    std::unordered_set<std::string> seen;
    calibrated::ModelFieldValues model_values{};
    calibrated::ApprovalFields approval{};
    std::array<char, 257> line{};
    int line_number = 0;
    while (file.getline(line.data(), line.size())) {
        ++line_number;
        const auto size = static_cast<std::size_t>(file.gcount()) - (file.eof() ? 0 : 1);
        const auto raw = std::string_view(line.data(), size);
        const auto text = trim(raw.substr(0, raw.find('#')));
        if (text.empty()) continue;
        const auto equals = text.find('=');
        const auto key = trim(text.substr(0, equals));
        try {
            if (equals == text.npos || !seen.emplace(key).second) {
                throw std::runtime_error("expected a single assignment per setting");
            }
            if (calibrated::recognized_calibration_key(key)) {
                if (!global) throw std::runtime_error("calibrated model settings belong to the global profile");
                const auto value = trim(text.substr(equals + 1));
                const auto model = std::ranges::find(calibrated::native_model_keys, key);
                if (model != calibrated::native_model_keys.end())
                    model_values[static_cast<std::size_t>(model - calibrated::native_model_keys.begin())] = value;
                else {
                    const auto field = std::ranges::find(calibrated::approval_keys, key);
                    approval[static_cast<std::size_t>(field - calibrated::approval_keys.begin())] = value;
                }
            } else {
                setting(config, key, text.substr(equals + 1));
            }
        } catch (const std::runtime_error& error) {
            throw std::runtime_error("config line " + std::to_string(line_number) + ": " + error.what());
        }
    }
    if (!file.eof() || file.bad()) {
        throw std::runtime_error("config line exceeds 256 characters or cannot be read");
    }
    if (config.return_ms >= config.stale_ms) {
        throw std::runtime_error("return_ms must be below stale_ms");
    }
    if (std::all_of(config.motion.begin(), config.motion.end(), [](int value) { return value == 0; }) &&
        std::all_of(config.still.begin(), config.still.end(), [](int value) { return value == 0; })) {
        throw std::runtime_error("enable at least one motion or still gate");
    }
    if (config.distance_near_gate >= config.distance_far_gate) {
        throw std::runtime_error("distance_near_gate must be below distance_far_gate");
    }
    if (config.target == Target::distance && config.distance_opacity > config.opacity) {
        throw std::runtime_error("distance_opacity must not exceed the away opacity");
    }
    if (global) {
        config.calibration = calibrated::read_profile_approval(model_values, approval,
            {config.absence_ms, config.return_ms, 250, config.stale_ms, 1500});
        if (config.calibration.status == calibrated::ProfileStatus::incomplete)
            throw std::runtime_error("incomplete or invalid learned calibration settings");
    } else {
        config.calibration = {};
    }
    return config;
}

Evidence strongest(const Config& config, const Sample& sample, bool holding) {
    Evidence result{-101, Reason::no_evidence, std::nullopt};
    const auto compare = [&](const Thresholds& thresholds, const auto& energies, Reason kind) {
        for (std::size_t gate = 0; gate < gate_count; ++gate) {
            if (thresholds[gate] == 0) continue;
            const auto threshold = std::max(1, thresholds[gate] - (holding ? config.hysteresis : 0));
            const auto margin = energies[gate] - threshold;
            if (margin > result.margin) {
                result.margin = margin;
                result.kind = kind;
            }
            const auto gate_index = static_cast<int>(gate);
            if (margin >= 0 && (!result.gate || gate_index < *result.gate)) {
                result.gate = gate_index;
            }
        }
    };
    compare(config.motion, sample.motion, Reason::motion);
    compare(config.still, sample.still, Reason::still);
    return result;
}

void Presence::observe(Millis now, const Sample& sample) {
    tick(now);
    observe_evidence(now, strongest(config_, sample, state_ == State::present || state_ == State::pending));
}

void Presence::observe_reading(Millis now, const PresenceReading& reading) {
    if (reading.gates) {
        observe(now, *reading.gates);
        return;
    }
    if (reading.occupancy == Occupancy::unknown) {
        reset(Reason::disconnected);
        return;
    }
    tick(now);
    const bool present = reading.occupancy == Occupancy::present;
    observe_evidence(now, {present ? 1 : -1, present ? Reason::source_present : Reason::no_evidence, std::nullopt});
}

void Presence::observe_evidence(Millis now, Evidence evidence) {
    last_ = now;
    margin_ = evidence.margin;
    gate_evidence_ = evidence.kind == Reason::motion || evidence.kind == Reason::still;
    gate_ = evidence.gate;

    if (margin_ >= 0) {
        absent_since_.reset();
        if (state_ != State::away) {
            state_ = State::present;
            reason_ = evidence.kind;
            return;
        }
        if (!return_since_) return_since_ = now;
        if (now - *return_since_ >= config_.return_ms) {
            state_ = State::present;
            reason_ = evidence.kind;
            return_since_.reset();
        }
        return;
    }

    return_since_.reset();
    if (state_ == State::away) return;
    if (!absent_since_) absent_since_ = now;
    state_ = State::pending;
    reason_ = Reason::no_evidence;
    if (now - *absent_since_ >= config_.absence_ms) {
        state_ = State::away;
        reason_ = Reason::absence;
    }
}

void Presence::tick(Millis now) {
    if (last_ && now - *last_ >= config_.stale_ms) reset(Reason::stale);
}

void Presence::reset(Reason reason) {
    state_ = State::unknown;
    reason_ = reason;
    margin_ = -100;
    gate_evidence_ = false;
    gate_.reset();
    last_.reset();
    absent_since_.reset();
    return_since_.reset();
}

void Presence::reconfigure(Config config) {
    config_ = config;
    reset(Reason::reloaded);
}

std::optional<Millis> Presence::deadline() const {
    if (!last_) return std::nullopt;
    return *last_ + config_.stale_ms;
}

void Agent::pre_sleep(Millis now, bool enabled) {
    pre_sleep_ = enabled;
    render(now);
}

void Agent::approved_render_state(Millis now, std::optional<State> state) {
    if (!transition_only_ || approved_render_state_ == state) return;
    approved_render_state_ = state;
    render(now);
}

void Agent::observe(Millis now, const Sample& sample) {
    if (!paused_) {
        presence_.tick(now);
        if (presence_.state() == State::unknown) reset_distance();
        const auto previous = presence_.state();
        presence_.observe(now, sample);
        if (previous == State::away && presence_.state() == State::present) reset_distance();
        if (config_.target == Target::distance) update_distance(now);
    }
    render(now);
}

void Agent::observe_reading(Millis now, const PresenceReading& reading) {
    if (paused_) return;
    presence_.observe_reading(now, reading);
    update_distance(now);
    render(now);
}

void Agent::tick(Millis now) {
    presence_.tick(now);
    render(now);
}

void Agent::reset(Millis now, Reason reason) {
    if (reason == Reason::connected || reason == Reason::display_changed) display_ok_ = true;
    presence_.reset(reason);
    pre_sleep_ = false;
    reset_distance();
    render(now);
}

void Agent::pause(Millis now, bool value) {
    paused_ = value;
    reset(now, value ? Reason::paused : Reason::resumed);
}

void Agent::reconfigure(Millis now, Config config) {
    config_ = config;
    presence_.reconfigure(config);
    pre_sleep_ = false;
    reset_distance();
    render(now);
}

std::optional<Millis> Agent::deadline() const {
    auto deadline = presence_.deadline();
    if (next_step_ && (!deadline || *next_step_ < *deadline)) return next_step_;
    return deadline;
}

void Agent::update_distance(Millis now) {
    const auto gate = presence_.gate();
    if (presence_.state() != State::present || !gate) {
        candidate_gate_.reset();
        return;
    }
    if (*gate <= config_.distance_near_gate) {
        distance_armed_ = true;
        distance_target_ = 0;
        candidate_gate_.reset();
        return;
    }
    if (!distance_armed_) return;
    const int band = std::min(*gate, config_.distance_far_gate);
    if (!candidate_gate_ || *candidate_gate_ != band) {
        candidate_gate_ = band;
        candidate_since_ = now;
    }
    if (now - candidate_since_ >= config_.distance_debounce_ms) {
        const int width = config_.distance_far_gate - config_.distance_near_gate;
        distance_target_ = config_.distance_opacity * (band - config_.distance_near_gate) / width;
    }
}

void Agent::reset_distance() {
    distance_armed_ = false;
    distance_target_ = 0;
    candidate_gate_.reset();
}

void Agent::render(Millis now) {
    const auto state = approved_render_state_.value_or(presence_.state());
    if (state == State::unknown) reset_distance();
    int target = state == State::away ? config_.opacity : distance_target_;
    if (transition_only_) {
        const bool play = pre_sleep_ && state == State::away &&
                          (approved_render_state_.has_value() || !presence_.has_return_evidence()) &&
                          !config_.reduced_motion && config_.animation != Animation::instant && config_.fade_ms;
        const bool shade = config_.away_action == AwayAction::software_shade;
        // Custom is owned by DisplayFleet until a qualified return, escape or cleanup.
        // A provisional radar hit must not expose the desktop during verification.
        const bool away = pre_sleep_ && state != State::unknown;
        const int intensity = config_.target == Target::distance && distance_target_ > 0 ? distance_target_ : config_.opacity;
        target = shade ? (away ? (config_.shade_blank ? 100 : intensity) : 0) : (play ? intensity : 0);
    }
    if (target == 0 || !display_ok_) {
        requested_ = 0;
        next_step_.reset();
        apply({});
        return;
    }
    if (requested_ != target) {
        requested_ = target;
        starting_opacity_ = applied_.opacity;
        fade_start_ = now;
        effect_ = config_.reduced_motion ? Animation::instant : config_.animation;
        if ((has_pattern(effect_) || effect_ == Animation::flicker) &&
            (state != State::away || starting_opacity_ != 0)) {
            effect_ = Animation::ease;
        }
        duration_ = config_.fade_ms;
        if (effect_ == Animation::flicker && duration_ != 0) {
            duration_ = std::max<Millis>(duration_, 1600);
        }
        if (effect_ == Animation::instant || duration_ == 0) {
            next_step_.reset();
            apply({target});
            return;
        }
        next_step_ = now;
    }
    if (!next_step_ || now < *next_step_) return;

    const auto elapsed = now - fade_start_;
    if (elapsed >= duration_) {
        next_step_.reset();
        apply({transition_only_ && config_.away_action != AwayAction::software_shade ? 0 : target});
        return;
    }
    const Millis interval = has_pattern(effect_) && config_.effect_intensity > 0 ? 16 : 50;
    next_step_ = now + std::min(interval, duration_ - elapsed);
    const auto progress = static_cast<int>(elapsed * 1000 / duration_);
    apply(animation_frame(effect_, starting_opacity_, target, progress,
                          config_.effect_intensity, config_.effect_black_point, config_.effect_curve));
}

void Agent::apply(Shade shade) {
    if (shade == applied_) return;
    if (!display_.shade(shade)) {
        display_.shade({});
        display_ok_ = false;
        next_step_.reset();
        applied_ = {};
        return;
    }
    applied_ = shade;
}

} // namespace pressense
