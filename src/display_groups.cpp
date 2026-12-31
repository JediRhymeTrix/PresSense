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

bool radar_compatible(const Config& shared, const Config& output) {
    return shared.motion == output.motion && shared.still == output.still &&
        shared.absence_ms == output.absence_ms && shared.return_ms == output.return_ms &&
        shared.stale_ms == output.stale_ms && shared.hysteresis == output.hysteresis;
}

bool immediate_sleep(const Config& config) {
    return config.reduced_motion || config.animation == Animation::instant || !config.fade_ms;
}

std::string_view learned_policy_refusal(const Config& config, bool saver_supported, bool lock_supported,
                                       bool outputs_compatible) {
    if (config.away_action == AwayAction::system_screensaver && !saver_supported) return "unsupported";
    if (!outputs_compatible) return "display-plan";
    if (config.power.lock_ms && (!lock_supported || config.away_action == AwayAction::software_shade))
        return "display-policy";
    return {};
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

int validate_learned_command(std::span<char*> args, LearnedHostPlatform platform,
                             std::ostream& out, std::ostream& error) {
    const auto denied = [&](std::string_view reason) {
        error << "PS-CALIBRATION-V1 denied " << reason << '\n';
        return 2;
    };
    if (platform == LearnedHostPlatform::unsupported) return denied("platform");
    if (args.size() != 4) return denied("display-selection");
    const std::string_view selection = args[2], selected = args[3];
    if ((selection != "--display" && selection != "--display-groups") || selected.empty() || selected == "-" ||
        std::ranges::any_of(selected, [](unsigned char c) { return c < 32 || c == 127; }))
        return denied("display-selection");
    Config config;
    try { config = read_config(args[0]); } catch (const std::exception&) { return denied("profile"); }
    if (!config.calibration.candidate) return denied("profile");
    const std::string_view port = args[1];
    if (port.empty() || port == "auto" || config.wake_route_port != port ||
        config.calibration.candidate->port != port) return denied("wake-route");
    if (platform == LearnedHostPlatform::windows &&
        (port.size() <= 3 || identity_key(std::string(port.substr(0, 3))) != "com" ||
         !std::ranges::all_of(port.substr(3), [](char c) { return c >= '0' && c <= '9'; })))
        return denied("wake-route");
    if (platform == LearnedHostPlatform::linux_kde && !port.starts_with("/dev/"))
        return denied("wake-route");
    if (platform == LearnedHostPlatform::linux_kde && !config.linux_experimental_dpms)
        return denied("display-policy");
    const auto& profile = *config.calibration.candidate;
    if (!calibrated::RadarHealthProbe::supports_route({profile.port, port, profile.board, profile.firmware, 1}))
        return denied("unsupported");
    bool all_compatible = true;
    if (selection == "--display-groups") {
        try {
            for (const auto& binding : read_display_groups(args[3]))
                all_compatible &= radar_compatible(config, display_config(binding, config, false));
        } catch (const std::exception&) { return denied("display-plan"); }
    }
    if (const auto reason = learned_policy_refusal(config, platform == LearnedHostPlatform::windows,
                                                   platform == LearnedHostPlatform::windows, all_compatible);
        !reason.empty()) return denied(reason);
    out << "PS-CALIBRATION-V1 ready\n";
    return 0;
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
      actions_(actions), power_(power), defaults_(defaults), camera_(camera, std::move(camera_report)), learned_(camera) {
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
        outputs_.push_back({std::move(binding), std::move(display), std::move(engine),
                            radar_compatible(defaults, config), immediate_sleep(config)});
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
    if (value) cancel_media_pause();
    if (value) {
        relinquish_sleep(); // Leave an already dark screen to ordinary OS input.
        rearm_external_wake();
    }
    pause(now, value);
}

void DisplayFleet::controls(Millis now, const Config& config) {
    cancel_wake_recheck();
    return_check_ = {};
    // A saved configuration refresh relinquishes prior media authorization, not the absence epoch.
    cancel_media_pause();
    media_return_positive_since_.reset();
    media_authority_until_.reset();
    if (defaults_.camera != config.camera || defaults_.power != config.power ||
        defaults_.away_action != config.away_action) invalidate_learned();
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
    defaults_.pause_media_on_idle = config.pause_media_on_idle;
    defaults_.media_pause_toggle = config.media_pause_toggle;
    defaults_.media_resume_on_return = config.media_resume_on_return;
    if (!learned_supported() && !sleeping_ && !pre_sleep_ && !shade_until_ &&
        (session_display_ == SessionDisplay::on || session_display_ == SessionDisplay::dim)) {
        learned_.release(true);
        clear_approved_render(now);
    }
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
        auto& output = outputs_[index];
        output.radar_compatible = radar_compatible(defaults_, profiles[index]);
        output.immediate_sleep = immediate_sleep(profiles[index]);
        output.engine.reconfigure(now, profiles[index]);
    }
    if (!learned_supported() && !sleeping_ && !pre_sleep_ && !shade_until_ &&
        (session_display_ == SessionDisplay::on || session_display_ == SessionDisplay::dim)) {
        // An explicit unsupported/removed learned profile returns to legacy
        // only from visibly lit, unowned state. The fresh frame will seed it.
        learned_.release(true);
    }
}

bool DisplayFleet::learned_supported() const {
    if (!power_ || !defaults_.calibration.candidate || selected_.empty() ||
        defaults_.wake_route_port.empty() || defaults_.wake_route_port != defaults_.calibration.candidate->port)
        return false;
    const auto& profile = *defaults_.calibration.candidate;
    if (!calibrated::RadarHealthProbe::supports_route(
            {profile.port, defaults_.wake_route_port, profile.board, profile.firmware, 1})) return false;
    return learned_policy_refusal(defaults_, power_->supports_system_saver(), actions_ && actions_->supports_lock(),
        std::ranges::all_of(outputs_, [](const auto& output) { return output.radar_compatible; })).empty();
}

bool DisplayFleet::bind_learned(Millis now, std::uint64_t epoch, bool recover_stale) {
    if (!learned_supported()) return false;
    const bool retain_owner = learned_.owns_policy();
    const bool owned_dark = retain_owner && (sleeping_ || software_shading());
    if (retain_owner && (owned_dark || pre_sleep_) && (!recover_stale || !owned_dark)) return false;
    if (!learned_.bind_attested(*defaults_.calibration.candidate, epoch, defaults_.camera,
            retain_owner && learned_.mode() == calibrated::LearnedController::Mode::frozen,
            owned_dark)) return false;
    cancel_wake_recheck();
    return_check_ = {};
    developer_presence_.reset_source();
    learned_recovering_dark_ = owned_dark;
    cancel_media_pause();
    media_authority_until_.reset();
    media_primed_ = false;
    media_return_positive_since_.reset();
    if (retain_owner && !owned_dark) clear_approved_render(now);
    return true;
}

void DisplayFleet::invalidate_learned() {
    if (learned_.owns_policy()) {
        cancel_wake_recheck();
        return_check_ = {};
    }
    developer_presence_.reset_source();
    if (media_learned_) {
        cancel_media_pause();
        media_authority_until_.reset();
        media_return_positive_since_.reset();
        media_primed_ = false;
        media_learned_ = false;
    }
    learned_.invalidate();
}

bool DisplayFleet::current_wake_scope() const {
    return power_ && power_->healthy() && !paused() && !backend_failed_ &&
           !selected_.empty() && power_->supports_wake(selected_);
}

bool DisplayFleet::learned_action_scope(calibrated::LearnedDirection direction) {
    const bool allowed = current_wake_scope();
    if (!allowed && direction == calibrated::LearnedDirection::returning)
        wake_snapshot_.check = WakeCheck::scope;
    return allowed;
}

void DisplayFleet::render_learned(Millis now, State approved) {
    learned_render_ = approved;
    primary_.approved_render_state(now, approved);
    for (auto& output : outputs_) output.engine.approved_render_state(now, approved);
}

void DisplayFleet::observe_verified(Millis now, const Sample& sample, std::uint64_t epoch) {
    if (power_ && defaults_.pause_media_on_idle) media_report_start_ = power_->media_clock();
    if (!learned_.owns_policy() && presence().deadline() && now >= *presence().deadline() &&
        learned_.mode() != calibrated::LearnedController::Mode::synchronizing) reset(now, Reason::stale);
    const bool came_from_away = presence().state() == State::away;
    primary_.observe(now, sample);
    for (auto& output : outputs_) output.engine.observe(now, sample);
    const bool was_active = learned_.mode() == calibrated::LearnedController::Mode::active;
    const bool matching_active_epoch = was_active && learned_.accepts_epoch(epoch);
    bool fresh_learned = false;
    if (matching_active_epoch && !locked_) admit_wake_recheck(now);
    learned_.external_return(learned_external_return(now));
    // No wake or departure on promotion, or while an older policy owns effects.
    const bool visibly_lit = session_display_ == SessionDisplay::on || session_display_ == SessionDisplay::dim;
    const bool recovering_owned = learned_recovering_dark_ && (sleeping_ || software_shading());
    const bool safe_present = learned_.mode() == calibrated::LearnedController::Mode::synchronizing &&
        !camera_.active() && current_wake_scope() && (recovering_owned ||
        ((visibly_lit || presence().state() == State::present) && !sleeping_ && !pre_sleep_ &&
        !locked_ && session_display_ != SessionDisplay::off && !wake_sent_ && !power_->saver_running()));
    learned_.frame(epoch, now, sample, safe_present, defaults_.camera,
        [&](auto direction) { return learned_action_scope(direction); },
        [&](auto direction) { return dispatch_learned(now, direction); },
        [&] { return !locked_ && power_ && power_->camera_session_unlocked(); },
        [&](const auto& evidence) {
            fresh_learned = true;
            if (matching_active_epoch) wake_retry_.observe_clear(learned_clear_away());
            // A running OS saver can route dispatch to Return while the
            // classifier independently confirms a new departure. Rearm only
            // on the attested edge. No display action is authorized here.
            if (matching_active_epoch && !locked_ &&
                evidence.transition == calibrated::Transition::enter_away &&
                evidence.phase == calibrated::Phase::away && learned_clear_away()) {
                wake_snapshot_ = {session_display_, RadarEdge::learned_away};
                rearm_on_fresh_away();
            }
            if (matching_active_epoch && evidence.transition == calibrated::Transition::confirm_return)
                note_return(true);
            fresh_learned_media(now, evidence);
        }, wake_retry_.phase);
    if (matching_active_epoch && !fresh_learned && media_learned_) {
        cancel_media_pause();
        media_authority_until_.reset();
        media_primed_ = false;
        media_return_positive_since_.reset();
    }
    if (!was_active && learned_.mode() == calibrated::LearnedController::Mode::active) {
        return_check_ = {};
        cancel_dark_candidate();
        cancel_saver_candidate();
        camera_.cancel();
        render_learned(now, recovering_owned ? State::away : State::present);
        learned_recovering_dark_ = false;
    }
    // For verified sources the synchronized learned lane alone owns media.
    // While it warms up, ordinary legacy presence remains authoritative.
    if (!learned_.owns_policy()) fresh_legacy_media(now, came_from_away);
    const bool just_locked = update_actions(now);
    if (just_locked) cancel_media_pause();
    if (defaults_.away_action != AwayAction::system_screensaver) publish_media_for_away();
    update_power(now, just_locked, true);
    finish_media_report();
}

bool DisplayFleet::learned_external_return(Millis now) {
    if (learned_.mode() != calibrated::LearnedController::Mode::active || !power_) return false;
    if (wake_retry_.phase == ReturnAttempt::recheck && return_check_) return true;
    if (session_display_ == SessionDisplay::off && !wake_sent_ && !external_wake_used_)
        return true;
    if (locked_ || defaults_.away_action != AwayAction::system_screensaver) return false;
    if (!saver_sample_at_ || (now >= *saver_sample_at_ && now - *saver_sample_at_ >= 250)) {
        saver_sample_at_ = now;
        saver_cached_running_ = power_->saver_running();
        if (!saver_cached_running_) saver_return_attempted_ = false;
    }
    return !saver_return_attempted_ && saver_cached_running_;
}

void DisplayFleet::clear_approved_render(Millis now) {
    primary_.approved_render_state(now, std::nullopt);
    for (auto& output : outputs_) output.engine.approved_render_state(now, std::nullopt);
}

bool DisplayFleet::learned_clear_away() const {
    const auto& live = learned_.evidence();
    return learned_.mode() == calibrated::LearnedController::Mode::active &&
        live.match.pose == calibrated::Pose::away && !live.match.overlap;
}

bool DisplayFleet::learned_sleep_animated() const {
    return outputs_.empty() ? !immediate_sleep(defaults_) :
        !std::ranges::all_of(outputs_, [](const auto& output) { return output.immediate_sleep; });
}

void DisplayFleet::advance_learned_sleep(Millis now, bool just_locked, bool fresh_report) {
    if (!pending_learned_sleep_) return;
    if (just_locked || locked_ || session_display_ == SessionDisplay::off) {
        stop_effect(now);
        return; // OS lock/off owns the output now.
    }
    if (!learned_clear_away() || !power_ || !power_->healthy() || paused() || backend_failed_ || selected_.empty()) {
        stop_effect(now);
        if (learned_.mode() == calibrated::LearnedController::Mode::active) {
            learned_.abandon_unperformed_departure();
            render_learned(now, State::present);
        }
        return;
    }
    if (!fresh_report || (actions_ && actions_->deadline())) return;
    if (!pre_sleep_ && learned_sleep_animated()) {
        if (!current_wake_scope()) {
            stop_effect(now);
            learned_.abandon_unperformed_departure();
            render_learned(now, State::present);
            return;
        }
        pre_sleep_ = true;
        if (outputs_.empty()) primary_.pre_sleep(now, true);
        for (auto& output : outputs_) output.engine.pre_sleep(now, true);
    }
    if (!outputs_ready()) {
        stop_effect(now);
        fallback_ = true;
        return;
    }
    if (primary_.animating() || std::ranges::any_of(outputs_, [](const auto& output) {
        return output.engine.animating();
    })) return;
    stop_effect(now);
    // Current proof + a fresh clear Away frame, not the initial logical
    // reservation nor the animation clock, qualify this downstream request.
    if (!current_wake_scope() || !sleep_eligible() || !power_->sleep_displays()) {
        fallback_ = true; return;
    }
    sleeping_ = true;
    wake_sent_ = false;
}

bool DisplayFleet::dispatch_learned(Millis now, calibrated::LearnedDirection direction) {
    if (!learned_action_scope(direction)) return false;
    using calibrated::LearnedDirection;
    if (direction == LearnedDirection::returning && wake_retry_.phase == ReturnAttempt::recheck &&
        (locked_ || !power_->camera_session_unlocked())) {
        cancel_wake_recheck();
        return false;
    }
    if (direction == LearnedDirection::away) {
        if (locked_) return false;
        if (wake_snapshot_.radar != RadarEdge::learned_away)
            wake_snapshot_ = {session_display_, RadarEdge::learned_away};
        // Only the attested edge may rearm, never a later display dispatch.
        // With no auto-lock competing for this report, order media before
        // the learned physical display action. Own saver proof is the only
        // exception, and may not extend the original report deadline.
        if (!defaults_.power.lock_ms && defaults_.away_action != AwayAction::system_screensaver)
            publish_media_for_away();
        if (session_display_ != SessionDisplay::off) {
            if (defaults_.away_action == AwayAction::sleep) {
                if (!sleep_eligible()) return false;
                if (sleep_deferred()) pending_learned_sleep_ = true;
                else {
                    if (!power_->sleep_displays()) return false;
                    sleeping_ = true;
                    wake_sent_ = false;
                }
            } else if (defaults_.away_action == AwayAction::system_screensaver) {
                if (!power_->saver_running()) {
                    saver_return_attempted_ = false;
                    if (!start_idle_saver()) return false;
                    media_saver_accepted_ = pending_media_mode_.has_value();
                }
            } else if (defaults_.away_action == AwayAction::software_shade) {
                if (!power_->supports_software_shade() || now > UINT64_MAX - 300000) return false;
                render_learned(now, State::away);
                pre_sleep_ = true;
                shade_until_ = now + 300000;
                if (outputs_.empty()) primary_.pre_sleep(now, true);
                for (auto& output : outputs_) output.engine.pre_sleep(now, true);
                if (!outputs_ready()) {
                    stop_effect(now);
                    render_learned(now, State::present);
                    return false;
                }
            }
        }
        render_learned(now, State::away);
        return true; // OS idle/already off does not claim a physical command.
    }

    pending_learned_sleep_ = false;
    if (!media_resume_pending_ && !media_resume_returned_) cancel_media_pause();
    const bool owned = sleeping_ || software_shading();
    const bool request_wake = session_display_ == SessionDisplay::off
        ? owned || !external_wake_used_
        : inferred_wake_ == InferredWake::none && owned &&
          session_display_ != SessionDisplay::on && session_display_ != SessionDisplay::dim;
    const bool had_overlay = software_shading();
    if (had_overlay && !request_wake) custom_wake_ = CustomWake::already_on;
    if (had_overlay) stop_effect(now); // accepted logical Return always releases our own overlay
    bool wake_accepted = false;
    if (request_wake && !wake_sent_) {
        wake_sent_ = true; // one scoped attempt for this off episode
        if (!owned) external_wake_used_ = true;
        wake_accepted = power_->wake_displays_for(WakeCause::return_confirmed);
        note_request(wake_accepted);
        wake_basis_ = session_display_;
        wake_cause_ = WakeCause::return_confirmed;
        if (!wake_accepted) {
            fallback_ = true;
            defer_wake_recheck(now);
        } else if (!owned && session_display_ == SessionDisplay::off) {
            defer_wake_recheck(now, true);
        }
        if (had_overlay) custom_wake_ = wake_accepted ? CustomWake::requested : CustomWake::failed;
    }
    // Display wake and a cooperative saver close are independent requests.
    // A denied wake must neither suppress the first eligible close nor turn
    // a successful close/overlay dismissal into a claim of illumination.
    const bool genuine_return = learned_render_ == State::away;
    const bool running = (defaults_.away_action == AwayAction::system_screensaver ||
                          (genuine_return && power_->supports_system_saver())) && power_->saver_running();
    if (!running) saver_return_attempted_ = false;
    bool close_accepted = false;
    if (running && !locked_ && !saver_return_attempted_) {
        saver_return_attempted_ = true;
        const auto previous = inferred_wake_;
        close_accepted = power_->request_return_saver_close(selected_,
            genuine_return && !request_wake && !wake_sent_ && !external_wake_used_ &&
                inferred_wake_ == InferredWake::none, inferred_wake_);
        if (inferred_wake_ != previous) note_request(inferred_wake_ == InferredWake::accepted, true);
        if (inferred_wake_ == InferredWake::accepted) external_wake_used_ = true;
        if (close_accepted) saver_cached_running_ = false;
    }
    // The learned dispatcher has already qualified the current epoch,
    // clear return, scope and configured camera. Never wake on resync.
    if ((genuine_return || wake_retry_.phase == ReturnAttempt::recheck) && !running && !request_wake && return_check_) {
        wake_on_return(now);
        if (had_overlay && inferred_wake_ != InferredWake::none)
            custom_wake_ = inferred_wake_ == InferredWake::accepted ? CustomWake::requested : CustomWake::failed;
    }
    return_check_ = {};
    if ((request_wake || running) && !wake_accepted && !close_accepted && !had_overlay) return false;
    stop_effect(now);
    if (!request_wake || wake_accepted) sleeping_ = false;
    render_learned(now, State::present);
    return true;
}

void DisplayFleet::observe(Millis now, const Sample& sample) {
    if (power_ && defaults_.pause_media_on_idle) media_report_start_ = power_->media_clock();
    // Give a stale session its own cancellation before a new sample can seed presence.
    if (presence().deadline() && now >= *presence().deadline()) reset(now, Reason::stale);
    const bool came_from_away = presence().state() == State::away;
    primary_.observe(now, sample);
    for (auto& output : outputs_) output.engine.observe(now, sample);
    if (!learned_.owns_policy()) fresh_legacy_media(now, came_from_away);
    const bool just_locked = update_actions(now);
    if (just_locked) cancel_media_pause();
    if (defaults_.away_action != AwayAction::system_screensaver) publish_media_for_away();
    update_power(now, just_locked, true);
    finish_media_report();
}

void DisplayFleet::observe_reading(Millis now, const PresenceReading& reading) {
    if (power_ && defaults_.pause_media_on_idle) media_report_start_ = power_->media_clock();
    if (presence().deadline() && now >= *presence().deadline()) reset(now, Reason::stale);
    const bool came_from_away = presence().state() == State::away;
    primary_.observe_reading(now, reading);
    for (auto& output : outputs_) output.engine.observe_reading(now, reading);
    if (!learned_.owns_policy()) fresh_legacy_media(now, came_from_away);
    const bool just_locked = update_actions(now);
    if (just_locked) cancel_media_pause();
    if (defaults_.away_action != AwayAction::system_screensaver) publish_media_for_away();
    update_power(now, just_locked, true);
    finish_media_report();
}

void DisplayFleet::tick(Millis now) {
    primary_.tick(now);
    for (auto& output : outputs_) output.engine.tick(now);
    learned_.external_return(learned_external_return(now));
    learned_.tick(now, defaults_.camera, [&](auto direction) { return learned_action_scope(direction); },
        [&](auto direction) { return dispatch_learned(now, direction); },
        [&] { return !locked_ && power_ && power_->camera_session_unlocked(); });
    if (media_learned_ && learned_.mode() != calibrated::LearnedController::Mode::active) {
        cancel_media_pause();
        media_authority_until_.reset();
        media_primed_ = false;
        media_return_positive_since_.reset();
    }
    if (learned_.owns_policy() && shade_until_ && now >= *shade_until_) dismiss_software_shade(now);
    update_power(now, update_actions(now));
    if (pending_media_return_) finish_media_report();
}

void DisplayFleet::reset(Millis now, Reason reason) {
    cancel_wake_recheck();
    // A same-handle timeout cancels radar evidence, not the dispatched saver.
    // Another full verified absence is required before a return can qualify.
    if (reason != Reason::stale || !saver_start_attempted_) return_check_ = {};
    cancel_media_pause();
    media_return_positive_since_.reset();
    media_primed_ = false;
    media_authority_until_.reset();
    invalidate_learned();
    if (learned_.owns_policy() && software_shading()) dismiss_software_shade(now);
    clear_approved_render(now);
    cancel_saver_candidate();
    primary_.reset(now, reason);
    for (auto& output : outputs_) output.engine.reset(now, reason);
    update_power(now, update_actions(now));
}

void DisplayFleet::pause(Millis now, bool value) {
    cancel_wake_recheck();
    return_check_ = {};
    if (value) cancel_media_pause();
    media_return_positive_since_.reset();
    media_primed_ = false;
    media_authority_until_.reset();
    invalidate_learned();
    if (learned_.owns_policy() && software_shading()) dismiss_software_shade(now);
    clear_approved_render(now);
    cancel_saver_candidate();
    primary_.pause(now, value);
    for (auto& output : outputs_) output.engine.pause(now, value);
    update_power(now, update_actions(now));
}

void DisplayFleet::session_locked(Millis now, bool value) {
    cancel_wake_recheck();
    return_check_ = {};
    developer_presence_.reset_source();
    if (value) cancel_media_pause();
    media_return_positive_since_.reset();
    // Unlock is not a departure. A spent wake stays spent across login.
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
    if (!actions_) return false;
    const bool owns = learned_.owns_policy();
    const auto due = actions_->deadline();
    const bool stop_lock = owns && (!learned_clear_away() || (due && now >= *due && !current_wake_scope()));
    return actions_->update(now,
        locked_ || (owns && learned_.mode() != calibrated::LearnedController::Mode::active) ? State::unknown :
            owns ? learned_render_ : presence().state(),
        owns ? stop_lock : has_return_evidence(), !sleeping_);
}

bool DisplayFleet::has_return_evidence() const {
    return presence().has_return_evidence() || std::any_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
        return output.engine.presence().has_return_evidence();
    });
}

void DisplayFleet::stop_effect(Millis now) {
    pending_learned_sleep_ = false;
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
    const bool accepted = power_->wake_displays_for(cause);
    note_request(accepted);
    if (!accepted) fallback_ = backend_failed_ = true;
}

bool DisplayFleet::sleep_configured() const {
    return !backend_failed_ && defaults_.away_action == AwayAction::sleep &&
           !defaults_.wake_route_port.empty() && !selected_.empty();
}

bool DisplayFleet::sleep_eligible() const {
    return sleep_configured() && power_->supports_sleep(selected_);
}

bool DisplayFleet::sleep_deferred() const {
    return defaults_.power.lock_ms || learned_sleep_animated();
}

std::array<unsigned, 7> DisplayFleet::wake_status(SessionDisplay raw) const {
    const auto& s = wake_snapshot_;
    const auto check = learned_.return_vetoed() ? WakeCheck::veto :
        learned_.verifying_phase() == CameraPhase::wake ? WakeCheck::camera : s.check;
    return {static_cast<unsigned>(raw), static_cast<unsigned>(s.basis), static_cast<unsigned>(s.radar),
            s.rearmed, static_cast<unsigned>(check), external_wake_used_, static_cast<unsigned>(s.send)};
}

void DisplayFleet::note_return(bool learned) {
    wake_snapshot_.radar = learned ? RadarEdge::learned_return : RadarEdge::returned;
    wake_snapshot_.basis = session_display_;
    wake_snapshot_.check = external_wake_used_ ? WakeCheck::used :
        session_display_ == SessionDisplay::off ? WakeCheck::confirming : WakeCheck::no_off;
}

void DisplayFleet::note_request(bool accepted, bool inferred) {
    // Retire the previous attempt. An accepted external request can be
    // revisited only on a subsequent independent Off, never a cached one.
    if (accepted) wake_retry_ = {};
    // A real Off also consumes this occupancy when a sleep or shade was
    // ours. Otherwise a delayed On/Off pair could send a second Wake.
    if (!inferred && (session_display_ == SessionDisplay::off || return_check_)) {
        external_wake_used_ = true;
        return_check_ = {};
    }
    if (wake_snapshot_.radar == RadarEdge::none || wake_snapshot_.radar == RadarEdge::away ||
        wake_snapshot_.radar == RadarEdge::learned_away)
        wake_snapshot_.radar = learned_.owns_policy() ? RadarEdge::learned_stationary : RadarEdge::stationary;
    wake_snapshot_.basis = session_display_;
    wake_snapshot_.check = WakeCheck::requested;
    wake_snapshot_.send = inferred ? (accepted ? WakeSend::inferred_accepted : WakeSend::inferred_unconfirmed)
                                   : (accepted ? WakeSend::accepted : WakeSend::unconfirmed);
}

void DisplayFleet::cancel_wake_recheck() {
    if (wake_retry_.phase == ReturnAttempt::recheck) {
        // Do not turn a cancelled recheck into a new first attempt.
        external_wake_used_ = true;
        return_check_ = {};
        cancel_dark_candidate();
        cancel_saver_candidate();
    }
    wake_retry_ = {};
}

void DisplayFleet::defer_wake_recheck(Millis now, bool await_off) {
    if (wake_retry_.deferred() || locked_ || paused() || sleeping_ || software_shading()) return;
    const bool saver = saver_camera_checked_ && legacy_saver_running_ && saver_absence_seen_;
    if (session_display_ != SessionDisplay::off &&
        ((session_display_ != SessionDisplay::on && session_display_ != SessionDisplay::dim) ||
         (!return_check_ && !saver))) return;
    wake_retry_.phase = !await_off && wake_retry_.phase == ReturnAttempt::first ?
        ReturnAttempt::waiting : ReturnAttempt::backoff;
    wake_retry_.await_off = await_off;
    wake_retry_.clear_report = false;
    wake_retry_.attempted_at = now;
    wake_retry_.bound = std::exchange(return_check_, {});
    cancel_dark_candidate();
    cancel_saver_candidate();
}

void DisplayFleet::admit_wake_recheck(Millis now) {
    // No timer, synthetic edge or cached Present. Only a fresh report may
    // start one more full Return hold, beyond the camera's capture cooldown.
    auto& retry = wake_retry_;
    const Millis interval = retry.phase == ReturnAttempt::backoff ? 20000 : 5000;
    if (!retry.deferred() || retry.await_off || now < retry.attempted_at ||
        now - retry.attempted_at < interval) return;
    if (!learned_.owns_policy() && defaults_.camera.master && defaults_.camera.before_wake &&
        camera_.cooling_down(now)) return;
    if (!current_wake_scope() || !power_->camera_session_unlocked()) {
        retry.attempted_at = now;
        return;
    }
    cancel_dark_candidate();
    cancel_saver_candidate();
    retry.phase = ReturnAttempt::recheck;
    wake_sent_ = external_wake_used_ = wake_vetoed_ = false;
    inferred_wake_ = InferredWake::none;
    if (retry.bound) {
        return_check_ = std::move(retry.bound);
        saver_absence_seen_ = true;
    }
    wake_snapshot_.check = WakeCheck::confirming;
}

void DisplayFleet::rearm_external_wake() {
    cancel_wake_recheck();
    if (external_wake_used_) {
        wake_sent_ = false;
        wake_snapshot_.rearmed = true;
    }
    external_wake_used_ = false;
    inferred_wake_ = InferredWake::none;
}

void DisplayFleet::rearm_on_fresh_away() {
    // Sample scope on the fresh edge only. Recovery of an output, desktop
    // or power subscription during the same absence cannot replay the edge.
    const bool known = session_display_ == SessionDisplay::on || session_display_ == SessionDisplay::off ||
                       session_display_ == SessionDisplay::dim;
    const bool bind = known && !defaults_.wake_route_port.empty() && session_display_ != SessionDisplay::off;
    const bool retry = wake_retry_.phase != ReturnAttempt::first;
    if (!bind && !external_wake_used_ && !retry && inferred_wake_ == InferredWake::none) return;
    if (!known || locked_ || !current_wake_scope() || !power_->camera_session_unlocked()) {
        cancel_wake_recheck();
        return_check_ = {};
        wake_snapshot_.check = WakeCheck::scope;
        return;
    }
    if (retry) wake_sent_ = false;
    rearm_external_wake();
    if (bind && !return_check_) return_check_ = power_->bind_return(selected_);
    if (return_check_) wake_vetoed_ = false; // a new qualified absence needs its own verdict
}

bool DisplayFleet::start_idle_saver() {
    // A launched saver narrows the ordinary check to its exact, nonsecure
    // image. Failure to acquire that proof must not fall back to Default.
    DisplayPower::ReturnCheck saver;
    if (!power_->request_system_saver_start_for_idle(selected_, pending_media_mode_.has_value(),
                                                    return_check_ ? &saver : nullptr)) return false;
    return_check_ = std::move(saver);
    return true;
}

bool DisplayFleet::return_eligible(Millis now) const {
    if (!return_check_ || (session_display_ != SessionDisplay::on && session_display_ != SessionDisplay::dim) ||
        locked_ || paused() || selected_.empty() || backend_failed_ ||
        !power_->healthy() || !power_->camera_session_unlocked() ||
        wake_sent_ || external_wake_used_ || inferred_wake_ != InferredWake::none ||
        !presence().fresh_at(now) || !power_->supports_wake(selected_)) return false;
    auto deadline = *presence().deadline();
    if (learned_.owns_policy()) {
        if (!defaults_.calibration.candidate || learned_.mode() != calibrated::LearnedController::Mode::active)
            return false;
        deadline = deadline - defaults_.stale_ms +
            std::min(defaults_.stale_ms, defaults_.calibration.candidate->timing.stale_ms);
    }
    return now < deadline && return_check_(selected_, deadline);
}

void DisplayFleet::wake_on_return(Millis now) {
    // On/Dim is only the last notification. A failed send may be
    // reconsidered only under the unchanged departure binding.
    if (!return_eligible(now)) {
        defer_wake_recheck(now);
        return_check_ = {};
        wake_snapshot_.check = WakeCheck::scope;
        return;
    }
    wake_basis_ = session_display_;
    wake_cause_ = WakeCause::return_confirmed;
    const bool accepted = power_->wake_displays_for(wake_cause_);
    if (!accepted) defer_wake_recheck(now);
    return_check_ = {};
    inferred_wake_ = accepted ? InferredWake::accepted : InferredWake::unconfirmed;
    if (accepted) external_wake_used_ = true;
    note_request(accepted, true);
}

void DisplayFleet::cancel_dark_candidate() {
    if (verifying_dark_) camera_.cancel();
    verifying_dark_ = false;
    dark_media_deadline_.reset();
    dark_positive_.reset();
}

void DisplayFleet::cancel_saver_candidate() {
    if (saver_positive_) camera_.cancel();
    saver_positive_.reset();
    saver_camera_checked_ = false;
}

void DisplayFleet::session_power_events(SessionPowerEvents& events, bool subscribed) {
    if (subscribed && events.fresh_on()) cancel_wake_recheck();
    if (subscribed && events.take_new_off()) {
        cancel_wake_recheck();
        cancel_dark_candidate();
        wake_sent_ = false;
        if (!sleeping_ && !software_shading()) wake_vetoed_ = false;
    }
    if (events.take_off_report() && subscribed && session_display_ == SessionDisplay::off)
        wake_retry_.await_off = false; // only a later, fresh radar hold can dispatch
    session_display(events.latest(subscribed));
}

void DisplayFleet::session_display(SessionDisplay status) {
    if (status == session_display_) return;
    // The unsubmitted On/Dim inference owns no actual Off. Discard its
    // binding and hold without spending the new dark episode.
    if (status == SessionDisplay::off && return_check_ && wake_retry_.phase == ReturnAttempt::recheck) {
        learned_.external_return(false);
        wake_retry_ = {};
    } else cancel_wake_recheck();
    if (status != SessionDisplay::dim && status != SessionDisplay::on) return_check_ = {};
    cancel_dark_candidate();
    cancel_saver_candidate();
    session_display_ = status;
    if (status == SessionDisplay::off) {
        wake_snapshot_.check = external_wake_used_ ? WakeCheck::used : WakeCheck::confirming;
    }
    if (status == SessionDisplay::on) {
        wake_sent_ = false;
        if (!software_shading()) wake_vetoed_ = false;
    }
}

void DisplayFleet::fresh_legacy_media(Millis now, bool came_from_away) {
    media_learned_ = false;
    const auto state = presence().state();
    if (state == State::unknown) media_primed_ = false;
    const bool returning = presence().has_return_evidence();
    if (came_from_away && state == State::present) note_return(false);
    media_evidence(now, state == State::present, state == State::away && !returning,
        returning, came_from_away && state == State::present, defaults_.stale_ms, defaults_.return_ms);
}

void DisplayFleet::fresh_learned_media(Millis now, const calibrated::Observation& evidence) {
    if (!defaults_.calibration.candidate) return;
    media_learned_ = true;
    const auto& timing = defaults_.calibration.candidate->timing;
    const auto pose = evidence.match.pose;
    const bool clear = pose && !evidence.match.overlap;
    const bool person = clear && (*pose == calibrated::Pose::sit || *pose == calibrated::Pose::lean);
    media_evidence(now, person && evidence.phase == calibrated::Phase::occupied,
        clear && *pose == calibrated::Pose::away && evidence.phase == calibrated::Phase::away,
        person, person && evidence.phase == calibrated::Phase::return_confirmed,
        timing.stale_ms, timing.return_ms);
}

void DisplayFleet::media_evidence(Millis now, bool occupied, bool away, bool tentative_return,
                                  bool held_return, Millis stale, Millis return_hold) {
    // Observe the same fresh classifier decision even when media or display effects are disabled.
    // A resume lease, camera-backed physical attempt, or re-arm isn't evidence of a new episode.
    if (locked_ || paused() || stale == 0 || now > UINT64_MAX - stale) developer_presence_.reset_source();
    else developer_presence_.update(now, occupied, away, held_return, stale);
    if (!power_ || locked_ || paused() || stale == 0 || now > UINT64_MAX - stale) {
        cancel_media_pause();
        media_authority_until_.reset();
        media_return_positive_since_.reset();
        media_primed_ = false;
        return;
    }
    if (!away) {
        if (media_resume_pending_ && held_return) {
            // Stop any unsealed Pause now. Release the worker only after this
            // report's cooperative saver close, with the original radar cutoff.
            power_->media_return_tentative();
            pending_media_return_ = media_report_start_ + std::chrono::milliseconds(std::min<Millis>(stale, 1300));
            media_resume_pending_ = false;
            media_resume_returned_ = true;
        } else if (media_resume_pending_ && tentative_return) {
            power_->media_return_tentative();
        } else if (!(media_resume_returned_ && (occupied || tentative_return))) {
            cancel_media_pause();
        }
        if (media_resume_pending_ || media_resume_returned_) media_authority_until_ = now + stale;
        else media_authority_until_.reset();
        if (occupied || (tentative_return && media_return_positive_since_) || held_return) {
            if (!media_episode_consumed_) {
                if (occupied || held_return) media_primed_ = true;
            } else if (held_return || (occupied && media_return_positive_since_ &&
                       now > *media_return_positive_since_ && now - *media_return_positive_since_ >= return_hold)) {
                media_episode_consumed_ = false;
                media_primed_ = true;
            } else if (occupied && !media_return_positive_since_) {
                media_return_positive_since_ = now;
            }
        } else {
            media_return_positive_since_.reset();
        }
        return;
    }
    if (media_resume_returned_) cancel_media_pause();
    media_return_positive_since_.reset();
    media_authority_until_ = now + stale;
    if (!media_primed_ || media_episode_consumed_) return;
    // Consume the episode even if opted out. Later enable never fabricates Away.
    media_episode_consumed_ = true;
    if (defaults_.pause_media_on_idle) {
        media_report_cutoff_ = media_report_start_ + std::chrono::milliseconds(std::min<Millis>(stale, 1300));
        pending_media_mode_ = defaults_.media_pause_toggle;
    }
}

void DisplayFleet::finish_media_report() noexcept {
    // A held radar Return can start an asynchronous wake check. Its verdict and
    // cooperative saver close may arrive on a tick, after the original report.
    // Keep that report's absolute cutoff, never a new lease from the callback.
    if (pending_media_return_ && !media_learned_) {
        if (wake_vetoed_ || power_->media_clock() >= *pending_media_return_) {
            cancel_media_pause();
            return;
        }
        if (camera_.capturing_phase() == CameraPhase::wake) return;
    }
    if (const auto cutoff = std::exchange(pending_media_return_, std::nullopt)) {
        power_->media_return_confirmed(*cutoff);
    }
    publish_media_for_away();
}

void DisplayFleet::publish_media_for_away() noexcept {
    const bool accepted_saver = std::exchange(media_saver_accepted_, false);
    if (!pending_media_mode_) return;
    const auto toggle = *pending_media_mode_;
    pending_media_mode_.reset();
    if (!power_ || locked_ || paused() || power_->media_clock() >= media_report_cutoff_) {
        if (power_ && !locked_ && !paused()) power_->media_expired();
        if (accepted_saver && power_) power_->cancel_media_pause();
        return;
    }
    media_pause_live_ = true;
    if (!toggle && defaults_.media_resume_on_return && power_->media_resume_supported()) {
        media_resume_pending_ = true;
        power_->pause_media_with_resume(media_report_cutoff_, accepted_saver);
        return;
    }
    if (accepted_saver) power_->pause_media_for_accepted_saver(toggle, media_report_cutoff_);
    else power_->pause_current_media(toggle, media_report_cutoff_);
}

void DisplayFleet::cancel_media_pause() noexcept {
    pending_media_return_.reset();
    pending_media_mode_.reset();
    media_resume_pending_ = media_resume_returned_ = false;
    const auto accepted_saver = std::exchange(media_saver_accepted_, false);
    if (!media_pause_live_ && !accepted_saver) return;
    media_pause_live_ = false;
    if (power_) power_->cancel_media_pause();
}

void DisplayFleet::update_power(Millis now, bool just_locked, bool report) {
    if (!power_) return;
    if ((media_pause_live_ || pending_media_mode_) &&
        (locked_ || paused() || just_locked || !media_authority_until_ ||
         now >= *media_authority_until_)) cancel_media_pause();
    if (learned_.owns_policy()) {
        if (learned_.mode() != calibrated::LearnedController::Mode::active || just_locked)
            cancel_wake_recheck();
        else if (learned_.return_vetoed() || learned_.recheck_denied()) defer_wake_recheck(now);
        advance_learned_sleep(now, just_locked, report);
        return;
    }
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
    if (report) wake_retry_.observe_clear(!confirmed && !return_evidence && state == State::pending);
    // Off is a session observation, independent of the overlay and sleep request.
    // Only fresh sensor reports accrue confirmation time. A tick can finish an
    // already-qualified verifier but cannot promote a cached Present reading.
    const bool dark = session_display_ == SessionDisplay::off;
    const bool system_saver = defaults_.away_action == AwayAction::system_screensaver &&
                              power_->supports_system_saver();
    if (paused() || locked_ || just_locked || state == State::unknown || backend_failed_) {
        if (!saver_start_attempted_ || paused() || locked_ || just_locked || backend_failed_ ||
            presence().reason() != Reason::stale) return_check_ = {};
        cancel_wake_recheck();
        ordinary_away_ = false;
        saver_absence_seen_ = false;
        inferred_wake_ = InferredWake::none;
        if (!system_saver) cancel_saver_candidate();
    } else if (report && quiet) {
        saver_absence_seen_ = true;
        if (!ordinary_away_) {
            ordinary_away_ = true;
            wake_snapshot_ = {session_display_, RadarEdge::away};
            rearm_on_fresh_away();
        }
    } else if (report && confirmed) {
        ordinary_away_ = false;
        admit_wake_recheck(now);
    }
    // Only a bound departure can admit a Return when Windows still says
    // On/Dim. Reuse the existing held-return and camera gate. Never poll
    // for a panel state, or infer permission from steady presence.
    const bool bound_return = return_check_ && saver_absence_seen_ && !dark && !sleeping_ &&
        !software_shading() && (confirmed || return_evidence);
    if (!system_saver && !confirmed && !bound_return) cancel_saver_candidate();
    const bool external_candidate = !system_saver && !dark && !sleeping_ && !software_shading() &&
        (confirmed || bound_return) && saver_absence_seen_ && inferred_wake_ == InferredWake::none &&
        (report || saver_positive_) && power_->supports_system_saver();
    // SPI_GETSCREENSAVERRUNNING can block across idle power transitions.
    // No polling after the one accepted start while continuously Away.
    const bool defer_probe = system_saver && quiet && saver_start_attempted_;
    const bool saver_running = system_saver ? !defer_probe && power_->saver_running() :
        external_candidate && (saver_positive_ ? legacy_saver_running_ : power_->saver_running());
    if (!defer_probe) {
        legacy_saver_running_ = saver_running;
        if (!saver_running) saver_return_attempted_ = false;
    }
    const auto close_saver = [&](bool infer_wake = false, bool probe_owned_return = false) {
        const bool running = saver_running || (probe_owned_return && !external_candidate &&
            power_->supports_system_saver() && power_->saver_running());
        if (!locked_ && !just_locked && !saver_return_attempted_ &&
            running && power_->supports_wake(selected_)) {
            saver_return_attempted_ = true;
            const auto previous = inferred_wake_;
            power_->close_return_saver(selected_,
                infer_wake && saver_absence_seen_ && !wake_sent_ && !external_wake_used_ &&
                    inferred_wake_ == InferredWake::none, inferred_wake_);
            if (inferred_wake_ != previous) note_request(inferred_wake_ == InferredWake::accepted, true);
            if (inferred_wake_ == InferredWake::accepted) external_wake_used_ = true;
            saver_absence_seen_ = false;
        }
    };
    // A real Off is independent of a failed inference.
    if (!dark || wake_retry_.deferred() || wake_sent_ || external_wake_used_ ||
        sleeping_ || software_shading() || paused() || state == State::unknown || !power_->healthy() || selected_.empty()) {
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
            // Native monitor power can hold USER32 while the media worker
            // is waiting for Default. Preserve this one qualified return,
            // without blocking sensor delivery or granting any extra time.
            const bool resuming = dark_media_deadline_.has_value();
            if (resuming) {
                // Only Resume expires here. A new report must still confirm
                // this uninterrupted, camera-approved Off episode.
                if (power_->media_clock() >= *dark_media_deadline_) cancel_media_pause();
                else if (power_->media_close_pending()) return;
                if (!report) return;
            } else if (!camera_allows_return(now, true, false)) return;
            stop_effect(now);
            const bool media_first = system_saver && pending_media_return_.has_value() &&
                !locked_ && !just_locked && power_->supports_wake(selected_);
            if (media_first) {
                const auto cutoff = *pending_media_return_;
                close_saver(false, saver_absence_seen_);
                finish_media_report();
                // Close can itself outlast the original report. Never wake
                // from that cached sample, even if the worker has retired.
                if (power_->media_clock() >= cutoff || power_->media_close_pending()) {
                    dark_media_deadline_ = cutoff;
                    return;
                }
            }
            cancel_dark_candidate();
            wake_sent_ = true;
            wake_blocked_ = !power_->supports_wake(selected_) ||
                (wake_retry_.phase == ReturnAttempt::recheck && (locked_ || just_locked || !power_->camera_session_unlocked()));
            if (!wake_blocked_) {
                external_wake_used_ = true;
                wake_cause_ = WakeCause::return_confirmed;
                wake_basis_ = session_display_;
                fallback_ = !power_->wake_displays_for(WakeCause::return_confirmed);
                note_request(!fallback_);
            } else {
                wake_snapshot_.check = WakeCheck::scope;
                fallback_ = true;
            }
            defer_wake_recheck(now, !fallback_);
            if (!media_first && !resuming) close_saver(false, saver_absence_seen_);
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
    if (system_saver || bound_return || (external_candidate && saver_running && !dark)) {
        if ((!confirmed && !return_evidence) || paused() || locked_ || just_locked || backend_failed_)
            cancel_saver_candidate();
        if (paused() || locked_ || just_locked || state == State::unknown || backend_failed_) {
            if (!verifying_dark_) camera_.cancel();
            return;
        }
        if (quiet) {
            cancel_saver_candidate();
            wake_vetoed_ = false;
            if (system_saver && !dark && !saver_start_attempted_ && power_->supports_wake(selected_)) {
                const auto decision = check_departure(now);
                if (decision != CameraDecision::waiting && decision != CameraDecision::hold) {
                    saver_start_attempted_ = true;
                    if (decision == CameraDecision::proceed) {
                        if (start_idle_saver())
                            media_saver_accepted_ = pending_media_mode_.has_value();
                    }
                }
            }
        } else if (confirmed || return_evidence) {
            if (confirmed) saver_start_attempted_ = false;
            if (!saver_absence_seen_) return_check_ = {};
            const bool ordinary = !saver_running && return_check_;
            if (!dark && (saver_running || ordinary) && !saver_return_attempted_) {
                if (report && !saver_positive_) saver_positive_ = now;
                if (confirmed && saver_positive_ && now - *saver_positive_ >= defaults_.return_ms &&
                    (report || camera_.active())) {
                    if (wake_vetoed_ || !power_->supports_wake(selected_)) {
                        if (ordinary) defer_wake_recheck(now);
                        return_check_ = {};
                        wake_snapshot_.check = wake_vetoed_ ? WakeCheck::veto : WakeCheck::scope;
                        cancel_saver_candidate();
                        return;
                    }
                    if (saver_running && return_check_) {
                        return_check_ = {};
                        if (saver_camera_checked_) {
                            cancel_saver_candidate();
                            return;
                        }
                    }
                    if (ordinary && defaults_.camera.master && defaults_.camera.before_wake &&
                        !saver_camera_checked_ && !return_eligible(now)) {
                        defer_wake_recheck(now);
                        return_check_ = {};
                        wake_snapshot_.check = WakeCheck::scope;
                        cancel_saver_candidate();
                        return;
                    }
                    // Check a running saver independently. A camera
                    // preflight never authorizes close or display wake.
                    if (defaults_.camera.master && defaults_.camera.before_wake && !saver_camera_checked_) {
                        if (!ordinary && !power_->saver_close_eligible(selected_)) {
                            saver_return_attempted_ = true;
                            cancel_saver_candidate();
                            return;
                        }
                        saver_camera_checked_ = true;
                    }
                    if (camera_allows_return(now, true, false)) {
                        if (ordinary) {
                            wake_on_return(now);
                            saver_absence_seen_ = false;
                        } else close_saver(true);
                        cancel_saver_candidate();
                    }
                }
            } else {
                if (confirmed && !dark) saver_absence_seen_ = false;
                cancel_saver_candidate();
            }
        } else if (!verifying_dark_) {
            camera_.cancel();
        }
        return;
    }
    if (defaults_.away_action == AwayAction::software_shade) {
        if (backend_failed_ || locked_ || state == State::unknown || !outputs_ready()) {
            camera_.cancel();
            stop_effect(now);
            armed_ = wake_vetoed_ = false;
            if (!outputs_ready()) fallback_ = true;
            return;
        }
        if (shade_until_) {
            if (now >= *shade_until_) {
                dismiss_software_shade(now);
                return;
            }
            if (!camera_allows_return(now, confirmed, quiet)) return;
            restore_custom(now, WakeCause::return_confirmed);
            if (confirmed && saver_absence_seen_) close_saver(true, true);
        }
        if (!quiet) {
            camera_.cancel();
            if (confirmed) {
                saver_absence_seen_ = false;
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
        if (!outputs_ready()) {
            dismiss_software_shade(now);
            fallback_ = true;
        }
        return;
    }
    // A UART outage on the same handle isn't evidence of a return.
    // Preserve only ownership, not a presence verdict. Explicit disconnect,
    // pause and other lifecycle resets retain their own fail-safe policy.
    if (sleeping_ && state == State::unknown && presence().reason() == Reason::stale) {
        camera_.cancel();
        stale_sleep_ = true;
        recovery_positive_.reset();
        wake_vetoed_ = false;
        armed_ = false;
        return;
    }
    if (sleeping_ && stale_sleep_ && state != State::unknown) {
        if (!confirmed && !return_evidence) {
            recovery_positive_.reset();
            camera_.cancel();
            return;
        }
        if (report && !recovery_positive_) recovery_positive_ = now;
        if (!confirmed || !report || !recovery_positive_ || now - *recovery_positive_ < defaults_.return_ms) return;
        stale_sleep_ = false;
        recovery_positive_.reset();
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
        if (confirmed && saver_absence_seen_) {
            close_saver(true, true);
            saver_absence_seen_ = false;
        }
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
    stale_sleep_ = false;
    recovery_positive_.reset();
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
            wake_snapshot_.check = WakeCheck::scope;
            if (session_display_ == SessionDisplay::off) wake_sent_ = true;
            defer_wake_recheck(now);
            return false;
        }
        if (locked_ || !power_->camera_session_unlocked()) {
            camera_.cancel();
            if (wake_retry_.phase == ReturnAttempt::recheck) {
                cancel_wake_recheck();
                return false;
            }
            return strong; // No verdict. Clear radar can wake to OS sign-in.
        }
    }
    // A renewed camera gate requires an actual positive verdict. An
    // unavailable/limited verifier cannot override an earlier denial.
    const bool recheck = wake_retry_.phase == ReturnAttempt::recheck;
    const auto result = camera_.check(now, CameraPhase::wake, defaults_.camera, strong && !recheck);
    if (recheck && result == CameraDecision::hold) {
        camera_.cancel();
        defer_wake_recheck(now);
    } else if (result == CameraDecision::veto_wake) {
        wake_vetoed_ = true;
        wake_snapshot_.check = WakeCheck::veto;
        defer_wake_recheck(now);
    } else if (result == CameraDecision::waiting) wake_snapshot_.check = WakeCheck::camera;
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
        if (cause == WakeCause::return_confirmed && !expired && return_check_) {
            wake_on_return(now);
            if (inferred_wake_ == InferredWake::accepted) custom_wake_ = CustomWake::requested;
            else if (inferred_wake_ == InferredWake::unconfirmed) custom_wake_ = CustomWake::failed;
        }
    } else if (expired || locked_ || paused() || (wake_sent_ && session_display_ == SessionDisplay::off) || !power_->healthy() ||
               !power_->supports_software_shade() || !power_->supports_sleep(selected_)) {
        // Session-wide power requires the same active-console/all-output scope as sleep.
        custom_wake_ = CustomWake::suppressed;
    } else {
        wake_cause_ = cause;
        wake_basis_ = session_display_;
        wake_sent_ = true;
        custom_wake_ = power_->wake_displays_for(cause) ? CustomWake::requested : CustomWake::failed;
        note_request(custom_wake_ == CustomWake::requested);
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
    if (const auto next = learned_.camera_deadline(); next && (!result || *next < *result)) result = next;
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

std::array<Millis, 6> DisplayFleet::notification_plan(Millis now) const {
    std::array<Millis, 6> plan{};
    if (paused() || locked_ || !presence().fresh_at(now)) return plan;
    const bool learned = learned_.owns_policy();
    if (learned && learned_.mode() != calibrated::LearnedController::Mode::active) return plan;
    auto state = learned ? learned_render_ : presence().state();
    if (state == State::unknown) return plan;
    const bool leaving = learned ? learned_.pending_direction() == calibrated::LearnedDirection::away :
        presence().pending_transition() == "away";
    if (leaving && state == State::present) state = State::pending;
    plan[0] = static_cast<Millis>(state);
    if (actions_) {
        if (const auto lock = actions_->deadline(); lock && *lock > now) plan[1] = *lock;
    }
    const bool primary_away = !learned && state == State::away && !presence().has_return_evidence();
    // A failed shade attempt remains in diagnostics until the next attempt.
    // Once presence rearms it, that history no longer describes the new deadline.
    const bool shade_retry = defaults_.away_action == AwayAction::software_shade &&
        !learned && armed_ && !attempted_ && (leaving || primary_away);
    if (!power_ || backend_failed_ || (fallback_ && !shade_retry) || selected_.empty()) return plan;
    // Check the advisory route only for a pending decision. Dispatch must still
    // recheck live scope and permissions and may decline at the deadline.
    const auto action = defaults_.away_action;
    const auto route = [&] { return power_->notification_route(action, selected_); };
    const bool returning = learned ? learned_.pending_direction() == calibrated::LearnedDirection::returning :
        presence().pending_transition() == "return";
    if (returning && defaults_.camera.master && defaults_.camera.before_wake && !wake_vetoed_ &&
        (sleeping_ || software_shading()) && !camera_.active() && !learned_verifying_phase()) {
        const auto left = learned ? learned_pending_remaining() : presence().transition_remaining(now);
        if (left && left <= UINT64_MAX - now && route()) plan[3] = now + left;
    }
    if (session_display_ == SessionDisplay::off || sleeping_ || software_shading()) return plan;
    if (pre_sleep_ && action == AwayAction::sleep) {
        if (!sleep_configured() || !route()) return plan;
        plan[2] = primary_.effect_end();
        for (const auto& output : outputs_) plan[2] = std::max(plan[2], output.engine.effect_end());
        if (plan[2] <= now) plan[2] = 0;
        return plan;
    }
    const bool saver = action == AwayAction::system_screensaver;
    if (saver && !power_->supports_system_saver()) return plan;
    if (saver && (learned ? saver_cached_running_ : legacy_saver_running_ || saver_start_attempted_)) return plan;
    if ((!leaving && !primary_away) || (!saver && !learned && (!armed_ || attempted_)) || camera_.active() ||
        learned_verifying_phase() || action == AwayAction::os_idle) return plan;
    auto left = learned ? learned_pending_remaining() : presence().transition_remaining(now);
    if (!left && !primary_away) return plan;
    if (!learned) for (const auto& out : outputs_) {
        const auto& p = out.engine.presence();
        if (p.state() == State::away && !p.has_return_evidence()) continue;
        if (p.pending_transition() != "away" || !p.transition_remaining(now)) return plan;
        left = std::max(left, p.transition_remaining(now));
    }
    if (!left || left > UINT64_MAX - now) return plan;
    if (action == AwayAction::software_shade && !outputs_ready()) return plan;
    if (action == AwayAction::sleep && (!sleep_configured() ||
        (defaults_.power.lock_ms && !learned))) return plan;
    if (!route()) return plan;
    // Only the next decision is timed. Never predict through a verifier or lock.
    const auto due = now + left;
    if (defaults_.camera.master && defaults_.camera.before_sleep) plan[3] = due;
    // A display rule covers the timed decision even when the verifier can veto it.
    // Both fields then denote one shared check, never a predicted completion time.
    if (action == AwayAction::sleep && !sleep_deferred()) plan[2] = due;
    else if (action == AwayAction::system_screensaver && !saver_start_attempted_) plan[4] = due;
    else if (action == AwayAction::software_shade) plan[5] = due;
    return plan;
}

bool DisplayFleet::display_ok() const {
    return power_ ? !fallback_ : outputs_ready();
}

bool DisplayFleet::outputs_ready() const {
    return primary_.display_ok() && std::all_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
        return output.engine.display_ok();
    });
}

} // namespace pressense
