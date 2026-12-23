#include "display_groups.hpp"

#include <algorithm>
#include <cctype>
#include <fstream>
#include <sstream>
#include <stdexcept>
#include <unordered_map>
#include <unordered_set>

namespace pressense {
namespace {

std::string identity_key(std::string id) {
    for (auto& byte : id) {
        byte = static_cast<char>(std::tolower(static_cast<unsigned char>(byte)));
    }
    return id;
}

std::string field(std::istringstream& input) {
    std::string value;
    input >> std::ws;
    if (input.get() != '"' || !std::getline(input, value, '"') || input.eof() || value.empty()) {
        throw std::runtime_error("expected a nonempty double-quoted field");
    }
    if (std::any_of(value.begin(), value.end(), [](unsigned char c) { return c < 32 || c == 127; })) {
        throw std::runtime_error("control characters are not allowed");
    }
    return value;
}

Config system_motion(Config config, bool force) {
    config.reduced_motion = config.reduced_motion || force;
    return config;
}

} // namespace

std::vector<DisplayBinding> read_display_groups(const std::filesystem::path& path) {
    if (!std::filesystem::is_regular_file(path) || std::filesystem::file_size(path) > 32 * 1024) {
        throw std::runtime_error("display groups require a regular file of at most 32 KiB");
    }
    std::ifstream file(path);
    if (!file) throw std::runtime_error("cannot open display groups");
    const auto profile_path = [&](const std::string& field) {
        return field == "-" ? std::filesystem::path{} : path.parent_path() / std::filesystem::path(field);
    };
    std::unordered_map<std::string, std::filesystem::path> groups;
    std::unordered_set<std::string> selected;
    std::vector<DisplayBinding> bindings;
    std::array<char, 1025> raw{};
    unsigned number = 0;
    while (file.getline(raw.data(), raw.size())) {
        ++number;
        const auto length = static_cast<std::size_t>(file.gcount()) - (file.eof() ? 0 : 1);
        std::istringstream input(std::string(raw.data(), length));
        std::string kind;
        if (!(input >> kind) || kind.starts_with('#')) continue;
        try {
            if (kind == "group") {
                auto name = field(input);
                auto profile = profile_path(field(input));
                if (name == "-" || groups.size() == 16 || !groups.emplace(std::move(name), std::move(profile)).second) {
                    throw std::runtime_error("expected a unique group name with at most 16 groups");
                }
            } else if (kind == "display") {
                auto id = field(input);
                const auto group = field(input);
                auto profile = profile_path(field(input));
                const auto member = groups.find(group);
                if (id == "-" || bindings.size() == 16 || !selected.insert(identity_key(id)).second ||
                    (group != "-" && member == groups.end())) {
                    throw std::runtime_error("expected a unique display ID and a group declared above");
                }
                const auto inherited = member == groups.end() ? std::filesystem::path{} : member->second;
                bindings.push_back({std::move(id), inherited, std::move(profile)});
            } else {
                throw std::runtime_error("expected group or display");
            }
            input >> std::ws;
            if (!input.eof()) throw std::runtime_error("unexpected fields after assignment");
        } catch (const std::runtime_error& error) {
            throw std::runtime_error("display groups line " + std::to_string(number) + ": " + error.what());
        }
    }
    if (!file.eof() || file.bad()) throw std::runtime_error("display group line exceeds 1024 characters or cannot be read");
    if (bindings.empty()) throw std::runtime_error("select at least one explicit display");
    return bindings;
}

Config display_config(const DisplayBinding& binding, Config config, bool force_reduced_motion) {
    const auto global = config;
    const auto apply = [&](const std::filesystem::path& path) {
        if (path.empty()) return;
        config = read_config(path, config);
        if (config.power != global.power || config.away_action != global.away_action ||
            config.wake_route_port != global.wake_route_port || config.camera != global.camera ||
            config.linux_experimental_dpms != global.linux_experimental_dpms) {
            throw std::runtime_error("configure presence and display power actions only in the global profile");
        }
    };
    apply(binding.group_profile);
    apply(binding.display_profile);
    return system_motion(config, force_reduced_motion);
}

bool all_outputs_selected(std::span<const std::string> active, std::span<const std::string> selected) {
    if (active.empty() || active.size() != selected.size()) return false;
    std::unordered_set<std::string> remaining;
    for (const auto& id : active) {
        if (id.empty() || !remaining.emplace(identity_key(id)).second) return false;
    }
    return std::all_of(selected.begin(), selected.end(), [&](const auto& id) {
        return remaining.erase(identity_key(id)) == 1;
    });
}

DisplayFleet::DisplayFleet(Config defaults, Display& primary, std::vector<DisplayBinding> bindings,
                           const OpenDisplay& open, bool force_reduced_motion, PresenceActions* actions,
                           DisplayPower* power, const char* primary_id, CameraProbe* camera,
                           CameraGate::Report camera_report)
    : primary_(system_motion(defaults, force_reduced_motion), primary, power != nullptr),
      actions_(actions), power_(power), defaults_(defaults), camera_(camera, std::move(camera_report)) {
    if (primary_id) selected_.emplace_back(primary_id);
    if (actions_ && defaults.away_action == AwayAction::software_shade) {
        auto policy = defaults.power;
        policy.lock_ms = 0;
        actions_->configure(policy);
    }
    outputs_.reserve(bindings.size());
    for (auto& binding : bindings) {
        selected_.push_back(binding.id);
        const auto config = display_config(binding, defaults, force_reduced_motion);
        auto display = open(binding.id.c_str());
        if (!display) throw std::runtime_error("display factory returned no display");
        auto engine = Agent(config, *display, power != nullptr);
        outputs_.push_back({std::move(binding), std::move(display), std::move(engine)});
    }
}

DisplayFleet::~DisplayFleet() {
    camera_.cancel();
    wake();
}

void DisplayFleet::display_woke() {
    if (!sleeping_) return;
    camera_.cancel();
    sleeping_ = false;
    wake_vetoed_ = false;
}

void DisplayFleet::manual_pause(Millis now, bool value) {
    if (value) display_woke(); // Leave an already dark screen to ordinary OS input.
    pause(now, value);
}

void DisplayFleet::controls(Millis now, const Config& config) {
    if (defaults_.camera != config.camera) {
        camera_.cancel();
        wake_vetoed_ = false;
    }
    if (actions_ && (defaults_.power != config.power || defaults_.away_action != config.away_action)) {
        auto policy = config.power;
        if (config.away_action == AwayAction::software_shade) policy.lock_ms = 0;
        actions_->configure(policy);
    }
    if (defaults_.away_action != config.away_action) {
        camera_.cancel();
        stop_effect(now);
        if (config.away_action == AwayAction::os_idle) display_woke();
    }
    defaults_.camera = config.camera;
    defaults_.power = config.power;
    defaults_.away_action = config.away_action;
}

void DisplayFleet::reconfigure(Millis now, Config defaults, bool force_reduced_motion) {
    std::vector<Config> profiles;
    profiles.reserve(outputs_.size());
    for (const auto& output : outputs_) {
        profiles.push_back(display_config(output.binding, defaults, force_reduced_motion));
    }
    reset(now, Reason::reloaded);
    defaults_ = defaults;
    fallback_ = backend_failed_;
    if (actions_) {
        auto policy = defaults.power;
        if (defaults.away_action == AwayAction::software_shade) policy.lock_ms = 0;
        actions_->configure(policy);
    }
    primary_.reconfigure(now, system_motion(defaults, force_reduced_motion));
    for (std::size_t index = 0; index < outputs_.size(); ++index) {
        outputs_[index].engine.reconfigure(now, profiles[index]);
    }
}

void DisplayFleet::observe(Millis now, const Sample& sample) {
    // Give a stale session its own cancellation before a new sample can seed presence.
    if (presence().deadline() && now >= *presence().deadline()) reset(now, Reason::stale);
    primary_.observe(now, sample);
    for (auto& output : outputs_) output.engine.observe(now, sample);
    update_power(now, update_actions(now));
}

void DisplayFleet::observe_reading(Millis now, const PresenceReading& reading) {
    if (presence().deadline() && now >= *presence().deadline()) reset(now, Reason::stale);
    primary_.observe_reading(now, reading);
    for (auto& output : outputs_) output.engine.observe_reading(now, reading);
    update_power(now, update_actions(now));
}

void DisplayFleet::tick(Millis now) {
    primary_.tick(now);
    for (auto& output : outputs_) output.engine.tick(now);
    update_power(now, update_actions(now));
}

void DisplayFleet::reset(Millis now, Reason reason) {
    primary_.reset(now, reason);
    for (auto& output : outputs_) output.engine.reset(now, reason);
    update_power(now, update_actions(now));
}

void DisplayFleet::pause(Millis now, bool value) {
    primary_.pause(now, value);
    for (auto& output : outputs_) output.engine.pause(now, value);
    update_power(now, update_actions(now));
}

void DisplayFleet::session_locked(Millis now, bool value) {
    locked_ = value;
    if (!value) {
        reset(now, Reason::resumed);
        return;
    }
    if (!sleeping_) camera_.cancel();
    stop_effect(now);
    armed_ = false;
    update_actions(now);
}

bool DisplayFleet::update_actions(Millis now) {
    return actions_ && actions_->update(now, locked_ ? State::unknown : presence().state(), has_return_evidence(), !sleeping_);
}

bool DisplayFleet::has_return_evidence() const {
    return presence().has_return_evidence() || std::any_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
        return output.engine.presence().has_return_evidence();
    });
}

void DisplayFleet::stop_effect(Millis now) {
    shade_until_.reset();
    if (!pre_sleep_) return;
    pre_sleep_ = false;
    primary_.pre_sleep(now, false);
    for (auto& output : outputs_) output.engine.pre_sleep(now, false);
}

void DisplayFleet::wake() {
    if (!sleeping_) return;
    sleeping_ = false;
    wake_vetoed_ = false;
    if (!power_->wake_displays()) fallback_ = backend_failed_ = true;
}

bool DisplayFleet::sleep_eligible() const {
    return !backend_failed_ && defaults_.away_action == AwayAction::sleep &&
           !defaults_.wake_route_port.empty() && !selected_.empty() && power_->supports_sleep(selected_);
}

void DisplayFleet::update_power(Millis now, bool just_locked) {
    if (!power_) return;
    if (just_locked) suppress_effect_ = true;
    if (!power_->healthy()) {
        camera_.cancel();
        fallback_ = backend_failed_ = true;
        stop_effect(now);
        wake();
    }
    const auto state = presence().state();
    const bool all_away = state == State::away && std::all_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
        return output.engine.presence().state() == State::away;
    });
    const bool return_evidence = has_return_evidence();
    if (defaults_.away_action == AwayAction::software_shade) {
        if (!primary_.display_ok() || std::any_of(outputs_.begin(), outputs_.end(), [](const auto& output) { return !output.engine.display_ok(); })) {
            dismiss_software_shade(now);
            fallback_ = true;
            return;
        }
        if (backend_failed_ || locked_ || !all_away || return_evidence) {
            stop_effect(now);
            if (!locked_ && state == State::present) {
                armed_ = true;
                attempted_ = false;
            } else if (locked_ || state == State::unknown) {
                armed_ = false;
            }
        } else if (shade_until_ && now >= *shade_until_) {
            dismiss_software_shade(now);
        } else if (armed_ && !attempted_ && !selected_.empty() && power_->supports_software_shade()) {
            attempted_ = true;
            pre_sleep_ = true;
            shade_until_ = now + 300000;
            if (outputs_.empty()) primary_.pre_sleep(now, true);
            for (auto& output : outputs_) output.engine.pre_sleep(now, true);
            if (!primary_.display_ok() || std::any_of(outputs_.begin(), outputs_.end(), [](const auto& output) { return !output.engine.display_ok(); })) {
                dismiss_software_shade(now);
                fallback_ = true;
            }
        }
        return;
    }
    if (sleeping_ && defaults_.camera.master && defaults_.camera.before_wake && state != State::unknown) {
        const bool confirmed = state == State::present || std::any_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
            return output.engine.presence().state() == State::present;
        });
        if (!confirmed) {
            camera_.cancel();
            if (all_away && !return_evidence) wake_vetoed_ = false;
            return;
        }
        if (wake_vetoed_) return;
        const auto clear_return = [](const Presence& radar) {
            return radar.state() == State::present && !radar.borderline_gates();
        };
        const bool clear_radar = clear_return(presence()) || std::any_of(outputs_.begin(), outputs_.end(), [&](const auto& output) {
            return clear_return(output.engine.presence());
        });
        const auto decision = camera_.check(now, CameraPhase::wake, defaults_.camera, clear_radar);
        if (decision == CameraDecision::veto_wake) wake_vetoed_ = true;
        if (decision != CameraDecision::proceed) return;
    }
    if (!all_away || return_evidence) {
        camera_.cancel();
        stop_effect(now);
        wake();
        update_actions(now);
        if (state == State::unknown || state == State::present) {
            armed_ = state == State::present && !locked_;
            attempted_ = false;
            suppress_effect_ = false;
            fallback_ = backend_failed_;
        }
        return;
    }
    if (locked_ || sleeping_ || !armed_ || (attempted_ && !pre_sleep_)) return;

    if (!pre_sleep_) {
        // Let an opted-in lock finish its grace period before display sleep.
        if (actions_ && actions_->deadline()) return;
        if (!camera_.active() && !sleep_eligible()) {
            attempted_ = true;
            fallback_ = defaults_.away_action == AwayAction::sleep;
            return;
        }
        const bool clear_radar = !presence().borderline_gates() &&
            std::none_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
                return output.engine.presence().borderline_gates();
            });
        const auto camera = camera_.check(now, CameraPhase::sleep, defaults_.camera, clear_radar);
        if (camera == CameraDecision::waiting || camera == CameraDecision::hold) return;
        attempted_ = true;
        if (camera == CameraDecision::os_idle) {
            fallback_ = true;
            return;
        }
        if (!suppress_effect_ && !locked_) {
            pre_sleep_ = true;
            if (outputs_.empty()) primary_.pre_sleep(now, true);
            for (auto& output : outputs_) output.engine.pre_sleep(now, true);
        }
    }
    if (primary_.animating() || std::any_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
        return output.engine.animating();
    })) return;

    stop_effect(now);
    if (!sleep_eligible()) {
        fallback_ = true;
        return;
    }
    sleeping_ = true;
    if (!power_->sleep_displays()) {
        fallback_ = backend_failed_ = true;
        wake();
    }
}

void DisplayFleet::dismiss_software_shade(Millis now) {
    if (!software_shading()) return;
    stop_effect(now);
    armed_ = false;
    attempted_ = true;
}

std::optional<Millis> DisplayFleet::deadline() const {
    auto result = primary_.deadline();
    if (shade_until_ && (!result || *shade_until_ < *result)) result = shade_until_;
    if (const auto next = camera_.deadline(); next && (!result || *next < *result)) result = next;
    if (actions_) {
        const auto next = actions_->deadline();
        if (next && (!result || *next < *result)) result = next;
    }
    for (const auto& output : outputs_) {
        const auto next = output.engine.deadline();
        if (next && (!result || *next < *result)) result = next;
    }
    return result;
}

bool DisplayFleet::display_ok() const {
    if (power_) return !fallback_;
    return primary_.display_ok() && std::all_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
        return output.engine.display_ok();
    });
}

} // namespace pressense
