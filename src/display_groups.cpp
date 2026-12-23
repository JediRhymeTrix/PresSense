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
    if (software_shading()) stop_effect(0);
    wake();
}

void DisplayFleet::relinquish_sleep() {
    if (!sleeping_) return;
    camera_.cancel();
    sleeping_ = false;
    wake_vetoed_ = false;
}

void DisplayFleet::manual_pause(Millis now, bool value) {
    if (value) relinquish_sleep(); // Leave an already dark screen to ordinary OS input.
    pause(now, value);
}

void DisplayFleet::controls(Millis now, const Config& config) {
    cancel_saver_candidate();
    cancel_dark_candidate();
    if (defaults_.camera != config.camera) {
        if (software_shading()) dismiss_software_shade(now);
        camera_.cancel();
        wake_vetoed_ = false;
    }
    if (actions_ && (defaults_.power != config.power || defaults_.away_action != config.away_action)) {
        auto policy = config.power;
        if (config.away_action == AwayAction::software_shade) policy.lock_ms = 0;
        actions_->configure(policy);
    }
    if (defaults_.away_action != config.away_action) {
        saver_start_attempted_ = saver_return_attempted_ = false;
        camera_.cancel();
        stop_effect(now);
        relinquish_sleep(); // Switching policy relinquishes a previous sleep without waking.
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
    update_power(now, update_actions(now), true);
}

void DisplayFleet::observe_reading(Millis now, const PresenceReading& reading) {
    if (presence().deadline() && now >= *presence().deadline()) reset(now, Reason::stale);
    primary_.observe_reading(now, reading);
    for (auto& output : outputs_) output.engine.observe_reading(now, reading);
    update_power(now, update_actions(now), true);
}

void DisplayFleet::tick(Millis now) {
    primary_.tick(now);
    for (auto& output : outputs_) output.engine.tick(now);
    update_power(now, update_actions(now));
}

void DisplayFleet::reset(Millis now, Reason reason) {
    cancel_saver_candidate();
    primary_.reset(now, reason);
    for (auto& output : outputs_) output.engine.reset(now, reason);
    update_power(now, update_actions(now));
}

void DisplayFleet::pause(Millis now, bool value) {
    cancel_saver_candidate();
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
    camera_.cancel();
    cancel_dark_candidate();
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

void DisplayFleet::wake(WakeCause cause) {
    if (!sleeping_) return;
    sleeping_ = false;
    wake_vetoed_ = false;
    wake_blocked_ = !power_->supports_wake(selected_);
    if (wake_blocked_) {
        wake_cause_ = WakeCause::none;
        wake_basis_.reset();
        return; // Retire ownership. Never retry on a different console or topology.
    }
    wake_sent_ = true;
    wake_cause_ = cause;
    wake_basis_ = session_display_;
    if (!power_->wake_displays()) fallback_ = backend_failed_ = true;
}

bool DisplayFleet::sleep_eligible() const {
    return !backend_failed_ && defaults_.away_action == AwayAction::sleep &&
           !defaults_.wake_route_port.empty() && !selected_.empty() && power_->supports_sleep(selected_);
}

void DisplayFleet::cancel_dark_candidate() {
    if (verifying_dark_) camera_.cancel();
    verifying_dark_ = false;
    dark_positive_.reset();
}

void DisplayFleet::cancel_saver_candidate() {
    if (saver_positive_) camera_.cancel();
    saver_positive_.reset();
    saver_camera_checked_ = false;
}

void DisplayFleet::session_power_events(SessionPowerEvents& events, bool subscribed) {
    if (subscribed && events.take_new_off()) {
        cancel_dark_candidate();
        wake_sent_ = false;
        if (!sleeping_ && !software_shading()) wake_vetoed_ = false;
    }
    session_display(events.latest(subscribed));
}

void DisplayFleet::session_display(SessionDisplay status) {
    if (status == session_display_) return;
    cancel_dark_candidate();
    cancel_saver_candidate();
    session_display_ = status;
    if (status == SessionDisplay::on) {
        wake_sent_ = false;
        if (!software_shading()) wake_vetoed_ = false;
    }
}

void DisplayFleet::update_power(Millis now, bool just_locked, bool report) {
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
    const bool confirmed = state == State::present || std::any_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
        return output.engine.presence().state() == State::present;
    });
    const bool quiet = all_away && !return_evidence;
    // Off is a session observation, independent of the overlay and sleep request.
    // Only fresh sensor reports accrue confirmation time. A tick can finish an
    // already-qualified verifier but cannot promote a cached Present reading.
    const bool dark = session_display_ == SessionDisplay::off;
    const bool system_saver = defaults_.away_action == AwayAction::system_screensaver;
    const bool saver_running = system_saver && power_->saver_running();
    if (system_saver && !saver_running) saver_return_attempted_ = false;
    const auto close_saver = [&] {
        if (system_saver && !locked_ && !just_locked && !saver_return_attempted_ &&
            power_->supports_wake(selected_) && saver_running) {
            saver_return_attempted_ = true;
            power_->close_system_saver(selected_);
        }
    };
    if (!dark || wake_sent_ || sleeping_ || software_shading() || paused() ||
        state == State::unknown || !power_->healthy() || selected_.empty()) {
        cancel_dark_candidate();
    } else {
        if (quiet) wake_vetoed_ = false;
        if (!confirmed && !return_evidence) cancel_dark_candidate();
        if (report && (confirmed || return_evidence) && !dark_positive_) dark_positive_ = now;
        if (!confirmed && verifying_dark_) cancel_dark_candidate();
        if (confirmed && dark_positive_ &&
            (verifying_dark_ || (report && now - *dark_positive_ >= defaults_.return_ms))) {
            if (!verifying_dark_) {
                camera_.cancel(); // Discard a superseded departure check.
                verifying_dark_ = true;
            }
            if (!camera_allows_return(now, true, false)) return;
            cancel_dark_candidate();
            stop_effect(now);
            wake_sent_ = true; // No retry on a failed request or a changed selection.
            wake_blocked_ = !power_->supports_wake(selected_);
            if (!wake_blocked_) {
                wake_cause_ = WakeCause::return_confirmed;
                wake_basis_ = session_display_;
                fallback_ = !power_->wake_displays();
            } else fallback_ = true;
            close_saver();
            armed_ = !locked_;
            attempted_ = false;
            return;
        }
        if (defaults_.away_action == AwayAction::sleep && !confirmed) {
            camera_.cancel();
            stop_effect(now);
            return; // Do not issue redundant standby to an already dark console.
        }
    }
    if (system_saver) {
        if ((!confirmed && !return_evidence) || paused() || locked_ || just_locked || backend_failed_)
            cancel_saver_candidate();
        if (paused() || locked_ || just_locked || state == State::unknown || backend_failed_) {
            if (!verifying_dark_) camera_.cancel();
            return;
        }
        if (quiet) {
            cancel_saver_candidate();
            wake_vetoed_ = false;
            if (!dark && !saver_start_attempted_ && power_->supports_wake(selected_)) {
                const auto decision = check_departure(now);
                if (decision != CameraDecision::waiting && decision != CameraDecision::hold) {
                    saver_start_attempted_ = true;
                    if (decision == CameraDecision::proceed) power_->start_system_saver(selected_);
                }
            }
        } else if (confirmed || return_evidence) {
            if (confirmed) saver_start_attempted_ = false;
            if (!dark && saver_running && !saver_return_attempted_) {
                if (report && !saver_positive_) saver_positive_ = now;
                if (confirmed && saver_positive_ && now - *saver_positive_ >= defaults_.return_ms &&
                    (report || camera_.active())) {
                    if (wake_vetoed_ || !power_->supports_wake(selected_)) {
                        cancel_saver_candidate();
                        return;
                    }
                    // Only the lit-saver case needs this extra eligibility check.
                    // Cache a refusal until the running episode ends, and a positive
                    // only during this candidate. Neither authorizes dispatch.
                    if (defaults_.camera.master && defaults_.camera.before_wake && !saver_camera_checked_) {
                        if (!power_->saver_close_eligible(selected_)) {
                            saver_return_attempted_ = true;
                            cancel_saver_candidate();
                            return;
                        }
                        saver_camera_checked_ = true;
                    }
                    if (camera_allows_return(now, true, false)) {
                        close_saver();
                        cancel_saver_candidate();
                    }
                }
            } else {
                cancel_saver_candidate();
            }
        } else if (!verifying_dark_) {
            camera_.cancel();
        }
        return;
    }
    if (defaults_.away_action == AwayAction::software_shade) {
        const auto valid = [&] {
            return primary_.display_ok() && std::all_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
                return output.engine.display_ok();
            });
        };
        if (backend_failed_ || locked_ || state == State::unknown || !valid()) {
            camera_.cancel();
            stop_effect(now);
            armed_ = wake_vetoed_ = false;
            if (!valid()) fallback_ = true;
            return;
        }
        if (shade_until_) {
            if (now >= *shade_until_) {
                dismiss_software_shade(now);
                return;
            }
            if (!camera_allows_return(now, confirmed, quiet)) return;
            restore_custom(now, WakeCause::return_confirmed);
        }
        if (!quiet) {
            camera_.cancel();
            if (confirmed) {
                armed_ = true;
                attempted_ = false;
            }
            return;
        }
        if (!armed_ || attempted_ || selected_.empty()) return;
        if (!power_->supports_software_shade()) {
            camera_.cancel();
            fallback_ = attempted_ = true;
            return;
        }
        const auto decision = check_departure(now);
        if (decision == CameraDecision::waiting || decision == CameraDecision::hold) return;
        attempted_ = true;
        if (decision != CameraDecision::proceed) {
            fallback_ = true;
            return;
        }
        custom_wake_ = CustomWake::none;
        fallback_ = wake_vetoed_ = false;
        pre_sleep_ = true;
        shade_until_ = now + 300000;
        if (outputs_.empty()) primary_.pre_sleep(now, true);
        for (auto& output : outputs_) output.engine.pre_sleep(now, true);
        if (!valid()) {
            dismiss_software_shade(now);
            fallback_ = true;
        }
        return;
    }
    if (sleeping_ && dark && state != State::unknown && !confirmed) {
        camera_allows_return(now, false, quiet);
        return;
    }
    if (sleeping_ && defaults_.camera.master && defaults_.camera.before_wake && state != State::unknown &&
        !camera_allows_return(now, confirmed, quiet)) return;
    if (!all_away || return_evidence) {
        camera_.cancel();
        stop_effect(now);
        wake(state == State::unknown ? WakeCause::recovery :
             confirmed ? WakeCause::return_confirmed : WakeCause::early_evidence);
        update_actions(now);
        if (state == State::unknown || state == State::present) {
            armed_ = state == State::present && !locked_;
            attempted_ = false;
            suppress_effect_ = false;
            fallback_ = backend_failed_;
        }
        return;
    }
    if (dark || locked_ || sleeping_ || !armed_ || (attempted_ && !pre_sleep_)) return;

    if (!pre_sleep_) {
        // Let an opted-in lock finish its grace period before display sleep.
        if (actions_ && actions_->deadline()) return;
        if (!camera_.active() && !sleep_eligible()) {
            attempted_ = true;
            fallback_ = defaults_.away_action == AwayAction::sleep;
            return;
        }
        const auto camera = check_departure(now);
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
    wake_blocked_ = false;
    wake_sent_ = false;
    sleeping_ = true;
    if (!power_->sleep_displays()) {
        fallback_ = backend_failed_ = true;
        wake();
    }
}

CameraDecision DisplayFleet::check_departure(Millis now) {
    const bool clear = !presence().borderline_gates() &&
        std::none_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
            return output.engine.presence().borderline_gates();
        });
    return camera_.check(now, CameraPhase::sleep, defaults_.camera, clear);
}

bool DisplayFleet::camera_allows_return(Millis now, bool confirmed, bool quiet) {
    if (!confirmed) {
        camera_.cancel();
        if (quiet) wake_vetoed_ = false;
        return false;
    }
    if (wake_vetoed_) return false;
    const auto clear = [](const Presence& radar) {
        return radar.state() == State::present && !radar.borderline_gates();
    };
    const bool strong = clear(presence()) || std::any_of(outputs_.begin(), outputs_.end(), [&](const auto& output) {
        return clear(output.engine.presence());
    });
    if (defaults_.camera.master && defaults_.camera.before_wake) {
        // Recheck before starting or consuming a verifier, not just at power dispatch.
        if (!power_->supports_wake(selected_)) {
            camera_.cancel();
            cancel_dark_candidate();
            relinquish_sleep();
            if (software_shading()) {
                dismiss_software_shade(now);
                custom_wake_ = CustomWake::suppressed;
            }
            wake_blocked_ = true;
            if (session_display_ == SessionDisplay::off) wake_sent_ = true;
            return false;
        }
        if (locked_ || !power_->camera_session_unlocked()) {
            camera_.cancel();
            return strong; // No verdict. Clear radar can wake to OS sign-in.
        }
    }
    const auto result = camera_.check(now, CameraPhase::wake, defaults_.camera, strong);
    if (result == CameraDecision::veto_wake) wake_vetoed_ = true;
    return result == CameraDecision::proceed;
}

void DisplayFleet::restore_custom(Millis now, WakeCause cause) {
    if (!software_shading()) {
        if (cause == WakeCause::manual && defaults_.away_action == AwayAction::software_shade &&
            camera_.active()) {
            camera_.cancel();
            armed_ = false;
            attempted_ = true;
        }
        return;
    }
    const bool expired = now >= *shade_until_ || !presence().deadline() || now >= *presence().deadline();
    dismiss_software_shade(now); // Consume ownership before any fallible native request.
    if (session_display_ == SessionDisplay::on || session_display_ == SessionDisplay::dim) {
        custom_wake_ = CustomWake::already_on;
    } else if (expired || locked_ || paused() || (wake_sent_ && session_display_ == SessionDisplay::off) || !power_->healthy() ||
               !power_->supports_software_shade() || !power_->supports_sleep(selected_)) {
        // Session-wide power requires the same active-console/all-output scope as sleep.
        custom_wake_ = CustomWake::suppressed;
    } else {
        wake_cause_ = cause;
        wake_basis_ = session_display_;
        wake_sent_ = true;
        custom_wake_ = power_->wake_displays() ? CustomWake::requested : CustomWake::failed;
        if (custom_wake_ == CustomWake::failed) fallback_ = true;
    }
}

void DisplayFleet::dismiss_software_shade(Millis now) {
    if (!software_shading()) return;
    camera_.cancel();
    wake_vetoed_ = false;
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
