#pragma once
#include "developer_presence_tap.hpp"

#include "presence_actions.hpp"
#include "calibrated_controller.hpp"
#include "media_pause.hpp"

#include <functional>
#include <memory>
#include <iosfwd>
#include <span>
#include <vector>

namespace pressense {

struct DisplayBinding {
    std::string id;
    std::filesystem::path group_profile;
    std::filesystem::path display_profile;
};

std::vector<DisplayBinding> read_display_groups(const std::filesystem::path& path);
Config display_config(const DisplayBinding& binding, Config defaults, bool force_reduced_motion);

enum class LearnedHostPlatform { unsupported, windows, linux_kde };
int validate_learned_command(std::span<char*> args, LearnedHostPlatform platform,
                             std::ostream& out, std::ostream& error);

enum class SessionDisplay { unknown, on, dim, off, unsubscribed };
// Collapse a batch to its final observation. Dim does not confirm a wake.
class SessionPowerEvents {
public:
    SessionDisplay raw(bool subscribed) const { return subscribed ? raw_ : SessionDisplay::unsubscribed; }
    void topology_changed() {
        const auto previous = raw_;
        *this = {};
        raw_ = previous; // diagnostic only, never used as power evidence
        boundary_ = true;
    }
    void observe(unsigned value) {
        latest_ = value == 0 ? SessionDisplay::off : value == 1 ? SessionDisplay::on :
                  value == 2 ? SessionDisplay::dim : SessionDisplay::unknown;
        raw_ = latest_;
        off_report_ = latest_ == SessionDisplay::off;
        if (latest_ == SessionDisplay::on) boundary_ = true;
        if (latest_ == SessionDisplay::off) saw_off_ = true;
    }
    // The native loop drains this accumulator even without new messages.
    bool take_off_report() {
        const bool observed = off_report_;
        off_report_ = false;
        return observed;
    }
    bool fresh_on() const { return boundary_ && latest_ == SessionDisplay::on; }
    // A batched On can delimit episodes without being the effective power state.
    bool take_new_off() {
        if (latest_ != SessionDisplay::off && latest_ != SessionDisplay::on) return false;
        const bool fresh = boundary_ && latest_ == SessionDisplay::off;
        boundary_ = false;
        return fresh;
    }
    SessionDisplay latest(bool subscribed = true) const {
        return subscribed ? latest_ : SessionDisplay::unsubscribed;
    }
    bool take_wake() {
        if (!saw_off_ || latest_ != SessionDisplay::on) return false;
        saw_off_ = false;
        return true;
    }
private:
    SessionDisplay latest_ = SessionDisplay::unknown;
    SessionDisplay raw_ = SessionDisplay::unknown;
    bool saw_off_ = false;
    bool off_report_ = false;
    bool boundary_ = false;
};

enum class WakeCause { none, return_confirmed, early_evidence, recovery, manual };
// Tracks the one trusted saver-close request separately from an observed Off.
enum class InferredWake { none, unconfirmed, accepted };
enum class CustomWake { none, already_on, suppressed, requested, failed };

class DisplayPower {
public:
    virtual ~DisplayPower() = default;
    virtual bool healthy() const { return true; }
    // Advisory only. Never trigger fresh hardware probes or prime dispatch.
    virtual bool notification_route(AwayAction, std::span<const std::string>) const { return true; }
    virtual bool supports_sleep(std::span<const std::string> selected) const = 0;
    virtual bool sleep_displays() = 0;
    // Per-output adapters can restore individual owned routes even after a partial failure.
    virtual bool supports_wake(std::span<const std::string>) const { return true; }
    virtual bool wake_displays() = 0;
    virtual bool wake_displays_for(WakeCause) { return wake_displays(); }
    virtual bool supports_software_shade() const { return false; }
    virtual bool camera_session_unlocked() const { return true; }
    virtual bool saver_close_eligible(std::span<const std::string>) const { return false; }
    virtual bool saver_running() const { return false; }
    virtual MediaDeadline media_clock() const noexcept { return MediaClock::now(); }
    virtual void media_expired() noexcept {}
    virtual void pause_current_media(bool, MediaDeadline) noexcept {}
    virtual bool media_resume_supported() const noexcept { return false; }
    virtual void pause_media_with_resume(MediaDeadline cutoff, bool accepted_saver) noexcept {
        if (accepted_saver) pause_media_for_accepted_saver(false, cutoff);
        else pause_current_media(false, cutoff);
    }
    virtual void media_return_tentative() noexcept {}
    virtual void media_return_confirmed(MediaDeadline) noexcept {}
    virtual bool media_close_pending() const noexcept { return false; }
    virtual void pause_media_for_accepted_saver(bool toggle, MediaDeadline cutoff) noexcept { pause_current_media(toggle, cutoff); }
    virtual void cancel_media_pause() noexcept {}
    virtual void close_system_saver(std::span<const std::string>) {}
    // The same capability governs previews, camera admission and dispatch.
    virtual bool supports_system_saver() const { return false; }
    virtual bool request_system_saver_start(std::span<const std::string>) { return false; }
    // An optional one-shot check for a fresh Return without an Off notice.
    // Only an adapter that can bind the local departure and recheck the
    // interactive desktop, input, selected outputs and deadline opts in.
    using ReturnCheck = std::function<bool(std::span<const std::string>, Millis)>;
    virtual ReturnCheck bind_return(std::span<const std::string>) const { return {}; }
    virtual bool request_system_saver_start_for_idle(std::span<const std::string> displays, bool,
                                                      ReturnCheck* = nullptr) {
        return request_system_saver_start(displays);
    }
    virtual bool request_system_saver_close(std::span<const std::string>) { return false; }
    // While a saver is running only a trusted close can infer a wake.
    virtual void close_return_saver(std::span<const std::string> displays, bool, InferredWake&) {
        close_system_saver(displays);
    }
    virtual bool request_return_saver_close(std::span<const std::string> displays, bool, InferredWake&) {
        return request_system_saver_close(displays);
    }
};

// Windows power commands affect the complete console. Re-enumerate immediately
// before dispatch using the immutable set of targets that qualified for sleep.
class ConsoleDisplayPower : public DisplayPower {
public:
    bool supports_wake(std::span<const std::string> selected) const final {
        return !selected.empty() && supports_sleep(selected);
    }
};

// The platform adapters reject ambiguous identities before calling this helper.
bool all_outputs_selected(std::span<const std::string> active, std::span<const std::string> selected);

class DisplayFleet {
public:
    using OpenDisplay = std::function<std::unique_ptr<Display>(const char*)>;

    DisplayFleet(Config defaults, Display& primary, std::vector<DisplayBinding> bindings,
                 const OpenDisplay& open, bool force_reduced_motion = false,
                 PresenceActions* actions = nullptr, DisplayPower* power = nullptr,
                 const char* primary_id = nullptr, CameraProbe* camera = nullptr,
                 CameraGate::Report camera_report = {});
    ~DisplayFleet();
    DisplayFleet(const DisplayFleet&) = delete;
    DisplayFleet& operator=(const DisplayFleet&) = delete;

    void attach_developer_tap(void* sink, developer::QualifiedPresenceTap::CurrentStream stream,
                              developer::QualifiedPresenceTap::Offer offer) noexcept {
        developer_presence_.attach(sink, stream, offer);
    }

    void reconfigure(Millis now, Config defaults, bool force_reduced_motion);
    void observe(Millis now, const Sample& sample);
    void observe_verified(Millis now, const Sample& sample, std::uint64_t epoch);
    bool bind_learned(Millis now, std::uint64_t epoch, bool recover_stale = false);
    bool take_learned_stale_rebind() { return learned_.take_stale_rebind(); }
    void invalidate_learned();
    bool learned_supported() const;
    calibrated::LearnedController::Mode learned_mode() const { return learned_.mode(); }
    const calibrated::Observation& learned_evidence() const { return learned_.evidence(); }
    bool learned_owns_policy() const { return learned_.owns_policy(); }
    State learned_committed_state() const { return learned_render_; }
    auto learned_pending_direction() const { return learned_.pending_direction(); }
    Millis learned_pending_remaining() const { return learned_.pending_remaining(); }
    auto learned_verifying_phase() const { return learned_.verifying_phase(); }
    void observe_reading(Millis now, const PresenceReading& reading);
    void tick(Millis now);
    void reset(Millis now, Reason reason);
    void pause(Millis now, bool value);
    void session_locked(Millis now, bool value);
    void relinquish_sleep();
    void display_woke() { cancel_wake_recheck(); return_check_ = {}; relinquish_sleep(); }
    void session_display(SessionDisplay status);
    void session_power_events(SessionPowerEvents& events, bool subscribed);
    CustomWake last_custom_wake() const { return custom_wake_; }
    void escape_software_shade(Millis now) { restore_custom(now, WakeCause::manual); }
    bool wake_blocked() const { return wake_blocked_; }
    // Discard only the prior diagnostic decision. A capture boundary must
    // never clear a consumed wake, a camera veto or sensor evidence.
    void reset_wake_diagnostics() noexcept { wake_snapshot_ = {session_display_}; }
    std::array<unsigned, 7> wake_status(SessionDisplay raw) const;
    std::optional<SessionDisplay> last_wake_basis() const { return wake_basis_; }
    WakeCause last_wake_cause() const { return wake_cause_; }
    void manual_pause(Millis now, bool value);
    void controls(Millis now, const Config& config);
    std::optional<Millis> deadline() const;
    bool display_ok() const;
    // State, lock, sleep, camera, saver and shade. Times use the sensor clock.
    std::array<Millis, 6> notification_plan(Millis now) const;
    bool software_shading() const { return shade_until_.has_value(); }
    void dismiss_software_shade(Millis now);
    bool paused() const { return primary_.paused(); }
    const Presence& presence() const { return primary_.presence(); }

private:
    struct Output {
        DisplayBinding binding;
        std::unique_ptr<Display> display;
        Agent engine;
        bool radar_compatible = false;
        bool immediate_sleep = false;
    };

    bool update_actions(Millis now);
    bool current_wake_scope() const;
    bool learned_action_scope(calibrated::LearnedDirection);
    bool learned_external_return(Millis now);
    void clear_approved_render(Millis now);
    bool dispatch_learned(Millis now, calibrated::LearnedDirection direction);
    void render_learned(Millis now, State approved);
    bool learned_clear_away() const;
    bool learned_sleep_animated() const;
    void advance_learned_sleep(Millis now, bool just_locked, bool fresh_report);
    void update_power(Millis now, bool just_locked = false, bool report = false);
    // Latest diagnostic only. No field in this snapshot authorizes an action.
    enum class RadarEdge { none, away, learned_away, returned, learned_return, stationary, learned_stationary };
    enum class WakeCheck { none, no_off, confirming, scope, camera, veto, used, requested };
    enum class WakeSend { none, accepted, unconfirmed, inferred_accepted, inferred_unconfirmed };
    struct WakeSnapshot {
        SessionDisplay basis = SessionDisplay::unknown;
        RadarEdge radar = RadarEdge::none;
        bool rearmed = false;
        WakeCheck check = WakeCheck::none;
        WakeSend send = WakeSend::none;
    } wake_snapshot_;
    void note_return(bool learned);
    void note_request(bool accepted, bool inferred = false);
    void cancel_wake_recheck();
    void defer_wake_recheck(Millis now, bool await_off = false);
    void admit_wake_recheck(Millis now);
    void rearm_external_wake();
    void rearm_on_fresh_away();
    bool start_idle_saver();
    bool return_eligible(Millis now) const;
    void wake_on_return(Millis now);
    void cancel_dark_candidate();
    void cancel_saver_candidate();
    void stop_effect(Millis now);
    void wake(WakeCause cause = WakeCause::recovery);
    void restore_custom(Millis now, WakeCause cause);
    bool camera_allows_return(Millis now, bool confirmed, bool quiet);
    CameraDecision check_departure(Millis now);
    bool sleep_configured() const;
    bool sleep_eligible() const;
    bool sleep_deferred() const;
    bool outputs_ready() const;
    void fresh_legacy_media(Millis now, bool came_from_away);
    void fresh_learned_media(Millis now, const calibrated::Observation&);
    void media_evidence(Millis now, bool occupied, bool away, bool tentative_return,
                        bool held_return, Millis stale_ms, Millis return_ms);
    void publish_media_for_away() noexcept;
    void finish_media_report() noexcept;
    void cancel_media_pause() noexcept;
    bool has_return_evidence() const;
    std::optional<CameraPhase> capturing_phase() const { return camera_.capturing_phase(); }

    developer::QualifiedPresenceTap developer_presence_;
    Agent primary_;
    PresenceActions* actions_;
    DisplayPower* power_;
    Config defaults_;
    CameraGate camera_;
    calibrated::LearnedController learned_;
    State learned_render_ = State::present;
    bool learned_recovering_dark_ = false;
    bool pending_learned_sleep_ = false;
    std::vector<Output> outputs_;
    std::vector<std::string> selected_;
    bool locked_ = false;
    bool armed_ = false;
    bool attempted_ = false;
    bool pre_sleep_ = false;
    std::optional<bool> pending_media_mode_;
    bool media_pause_live_ = false;
    bool media_learned_ = false;
    bool media_resume_pending_ = false;
    bool media_resume_returned_ = false;
    std::optional<MediaDeadline> pending_media_return_;
    MediaDeadline media_report_start_{};
    MediaDeadline media_report_cutoff_{};
    bool media_saver_accepted_ = false;
    bool media_episode_consumed_ = false;
    bool media_primed_ = false;
    std::optional<Millis> media_authority_until_;
    std::optional<Millis> media_return_positive_since_;
    bool suppress_effect_ = false;
    bool sleeping_ = false;
    bool stale_sleep_ = false;
    std::optional<Millis> recovery_positive_;
    bool wake_vetoed_ = false;
    bool fallback_ = false;
    bool backend_failed_ = false;
    SessionDisplay session_display_ = SessionDisplay::unknown;
    bool wake_blocked_ = false;
    DisplayPower::ReturnCheck return_check_;
    bool ordinary_away_ = false;
    bool saver_start_attempted_ = false;
    bool saver_return_attempted_ = false;
    bool saver_absence_seen_ = false;
    InferredWake inferred_wake_ = InferredWake::none;
    bool saver_camera_checked_ = false;
    bool saver_cached_running_ = false;
    bool legacy_saver_running_ = false;
    std::optional<Millis> saver_sample_at_;
    std::optional<SessionDisplay> wake_basis_;
    WakeCause wake_cause_ = WakeCause::none;
    CustomWake custom_wake_ = CustomWake::none;
    bool wake_sent_ = false;
    // Power and topology notifications alone do not establish a new occupancy.
    bool external_wake_used_ = false;
    // A denial is not illumination. Retain only the original scope check,
    // never a radar verdict, camera result, saver close or media permit.
    using ReturnAttempt = calibrated::ReturnAttempt;
    struct WakeRetry {
        ReturnAttempt phase = ReturnAttempt::first;
        Millis attempted_at = 0;
        bool await_off = false;
        DisplayPower::ReturnCheck bound;
        bool clear_report = false;
        bool deferred() const { return phase == ReturnAttempt::waiting || phase == ReturnAttempt::backoff; }
        void observe_clear(bool clear) {
            // A short verified break can shorten the cooldown. Continued
            // eligible presence can still recover at the slower rate.
            if (phase != ReturnAttempt::backoff) return;
            if (clear && clear_report) phase = ReturnAttempt::waiting;
            clear_report = clear;
        }
    } wake_retry_;
    bool verifying_dark_ = false;
    std::optional<MediaDeadline> dark_media_deadline_;
    std::optional<Millis> dark_positive_;
    std::optional<Millis> saver_positive_;
    std::optional<Millis> shade_until_;
};

} // namespace pressense
