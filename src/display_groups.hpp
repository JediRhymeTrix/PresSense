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
    void topology_changed() {
        *this = {};
        boundary_ = true;
    }
    void observe(unsigned value) {
        latest_ = value == 0 ? SessionDisplay::off : value == 1 ? SessionDisplay::on :
                  value == 2 ? SessionDisplay::dim : SessionDisplay::unknown;
        if (latest_ == SessionDisplay::on) boundary_ = true;
        if (latest_ == SessionDisplay::off) saw_off_ = true;
    }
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
    bool saw_off_ = false;
    bool boundary_ = false;
};

enum class WakeCause { none, return_confirmed, early_evidence, recovery, manual };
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
    virtual void pause_current_media(bool, MediaDeadline) noexcept {}
    virtual bool media_resume_supported() const noexcept { return false; }
    virtual void pause_media_with_resume(MediaDeadline cutoff, bool accepted_saver) noexcept {
        if (accepted_saver) pause_media_for_accepted_saver(false, cutoff);
        else pause_current_media(false, cutoff);
    }
    virtual void media_return_tentative() noexcept {}
    virtual void media_return_confirmed(MediaDeadline) noexcept {}
    virtual void pause_media_for_accepted_saver(bool toggle, MediaDeadline cutoff) noexcept { pause_current_media(toggle, cutoff); }
    virtual void cancel_media_pause() noexcept {}
    virtual void close_system_saver(std::span<const std::string>) {}
    virtual bool supports_learned_saver() const { return false; }
    virtual bool request_system_saver_start(std::span<const std::string>) { return false; }
    virtual bool request_system_saver_start_for_idle(std::span<const std::string> displays, bool) {
        return request_system_saver_start(displays);
    }
    virtual bool request_system_saver_close(std::span<const std::string>) { return false; }
    // Only a native backend with verified saver authority may infer a wake
    // without a display-off observation. Ordinary saver-close stays unchanged.
    virtual void close_return_saver(std::span<const std::string> displays, bool, bool&) {
        close_system_saver(displays);
    }
    virtual bool request_return_saver_close(std::span<const std::string> displays, bool, bool&) {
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
    void display_woke() { relinquish_sleep(); }
    void session_display(SessionDisplay status);
    void session_power_events(SessionPowerEvents& events, bool subscribed);
    CustomWake last_custom_wake() const { return custom_wake_; }
    void escape_software_shade(Millis now) { restore_custom(now, WakeCause::manual); }
    bool wake_blocked() const { return wake_blocked_; }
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
    bool learned_scope() const;
    bool learned_external_return(Millis now);
    void clear_approved_render(Millis now);
    bool dispatch_learned(Millis now, calibrated::LearnedDirection direction);
    void render_learned(Millis now, State approved);
    bool learned_clear_away() const;
    bool learned_sleep_animated() const;
    void advance_learned_sleep(Millis now, bool just_locked, bool fresh_report);
    void update_power(Millis now, bool just_locked = false, bool report = false);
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
    bool saver_start_attempted_ = false;
    bool saver_return_attempted_ = false;
    bool saver_absence_seen_ = false;
    bool saver_woke_this_return_ = false;
    bool saver_camera_checked_ = false;
    bool saver_cached_running_ = false;
    bool legacy_saver_running_ = false;
    std::optional<Millis> saver_sample_at_;
    std::optional<SessionDisplay> wake_basis_;
    WakeCause wake_cause_ = WakeCause::none;
    CustomWake custom_wake_ = CustomWake::none;
    bool wake_sent_ = false;
    bool verifying_dark_ = false;
    std::optional<Millis> dark_positive_;
    std::optional<Millis> saver_positive_;
    std::optional<Millis> shade_until_;
};

} // namespace pressense
