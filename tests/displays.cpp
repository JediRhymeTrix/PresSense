#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include "windows_outputs.hpp"
#undef near
#endif
#include "saver_status.hpp"
#include "media_resume_receipt.hpp"
#include "display_groups.hpp"
#include "desktop_bridge.hpp"
#include "session.hpp"
#include "media_pause.hpp"

#include <chrono>
#include <cstdlib>
#include <initializer_list>
#include <fstream>
#include <random>
#include <iostream>
#include <source_location>
#include <sstream>

#if defined(_WIN32) || defined(__linux__)
#include <semaphore>

namespace {
std::binary_semaphore media_entered{0}, media_release{0}, media_exited{0};
std::atomic<unsigned> media_dispatched{0};
}

namespace pressense {
#if defined(_WIN32)
void pause_exposed_media(std::stop_token stop, bool, MediaDeadline cutoff, MediaIdleOrigin,
                        std::shared_ptr<const SaverStartIdentity>, std::shared_ptr<MediaResumeSignal>, MediaReport) noexcept {
#else
void pause_exposed_media(std::stop_token stop, bool, MediaDeadline cutoff) noexcept {
#endif
    media_entered.release();
    if (media_release.try_acquire_for(std::chrono::seconds(2)) && !stop.stop_requested() && MediaClock::now() < cutoff)
        ++media_dispatched;
    media_exited.release();
}
}
#endif

namespace {

using namespace pressense;

void check(bool ok, std::source_location where = std::source_location::current()) {
    if (!ok) {
        std::cerr << where.file_name() << ':' << where.line() << " check failed\n";
        std::exit(EXIT_FAILURE);
    }
}

class DryDisplay final : public Display {
    bool shade(Shade) override { return true; }
};

class MockDisplay final : public Display {
public:
    bool shade(Shade value) override {
        if (!available && value.opacity > 0) {
            ++rejected;
            return false;
        }
        current = value.opacity;
        return true;
    }

    bool available = true;
    int current = 0;
    int rejected = 0;
};

void independent_outputs(const std::filesystem::path& fixtures) {
    Config defaults;
    defaults.absence_ms = 1000;
    defaults.return_ms = 0;
    defaults.stale_ms = 900;
    defaults.fade_ms = 200;
    defaults.animation = Animation::linear;
    const auto bindings = read_display_groups(fixtures / "displays.groups");
    check(bindings.size() == 3);
    check(bindings[1].id == R"(\\?\DISPLAY#SECOND)");
    const auto first = display_config(bindings[0], defaults, false);
    const auto second = display_config(bindings[1], defaults, false);
    const auto hdr = display_config(bindings[2], defaults, true);
    check(first.opacity == 29 && first.fade_ms == 400 && first.absence_ms == 1000);
    check(second.opacity == 52 && second.fade_ms == 200);
    check(hdr.opacity == 65 && hdr.reduced_motion);

    try {
        (void)read_display_groups(fixtures / "duplicate.groups");
        check(false);
    } catch (const std::runtime_error&) {}

    DryDisplay dry;
    std::vector<MockDisplay*> outputs;
    std::vector<std::string> selected;
    DisplayFleet fleet(defaults, dry, bindings, [&](const char* id) {
        auto output = std::make_unique<MockDisplay>();
        output->available = std::string_view(id) != "HDR-ID";
        selected.emplace_back(id);
        outputs.push_back(output.get());
        return output;
    });
    check(selected.size() == 3 && selected.front() == "First-ID");

    Sample present;
    present.motion[2] = 90;
    const auto leave = [&](Millis now) {
        fleet.observe(now, present);
        fleet.observe(now + 20, {});
        fleet.observe(now + 500, {});
        fleet.observe(now + 1020, {});
        fleet.tick(now + 1120);
    };
    leave(0);
    check(outputs[0]->current > 0 && outputs[0]->current < 29);
    check(outputs[1]->current > outputs[0]->current && outputs[1]->current < 52);
    check(outputs[2]->current == 0 && outputs[2]->rejected == 1 && !fleet.display_ok());
    fleet.observe(1150, present);
    check(outputs[0]->current == 0 && outputs[1]->current == 0);
    fleet.tick(1450);
    check(outputs[0]->current == 0 && outputs[1]->current == 0);

    outputs[0]->available = false;
    fleet.reset(1500, Reason::display_changed);
    leave(1550);
    check(outputs[0]->current == 0 && outputs[0]->rejected == 1);
    check(outputs[1]->current > 0);
    SensorSession sensor(fleet);
    const auto generation = sensor.connect(2671);
    check(outputs[1]->current == 0);
    sensor.disconnect(2680);
    check(!fleet.deadline() && !sensor.decode(generation, 0xf4));
    outputs[0]->available = true;
    check(sensor.connect(2750) != generation);
    check(outputs[0]->current == 0 && outputs[1]->current == 0);
    leave(2900);
    check(outputs[0]->current > 0 && outputs[1]->current > 0);
    fleet.pause(4021, true);
    check(outputs[0]->current == 0 && outputs[1]->current == 0 && !fleet.deadline());
}

class ScreenPower final : public DisplayPower {
public:
    bool supports_sleep(std::span<const std::string> selected) const override {
        return all_outputs_selected(active, selected);
    }
    bool sleep_displays() override {
        for (const auto* display : outputs) check(display->current == 0);
        ++sleeps;
        return sleep_ok;
    }
    bool wake_displays() override { ++wakes; return wake_ok; }
    bool wake_displays_for(WakeCause cause) override {
        native_wake_cause = cause;
        return wake_displays();
    }
    WakeCause native_wake_cause = WakeCause::none;

    std::vector<std::string> active{"desk"};
    std::vector<MockDisplay*> outputs;
    int sleeps = 0;
    int wakes = 0;
    bool sleep_ok = true;
    bool wake_ok = true;
};

Sample occupied() {
    Sample sample;
    sample.motion[2] = 90;
    return sample;
}

void departure(DisplayFleet& fleet, Millis start) {
    fleet.observe(start, occupied());
    fleet.observe(start + 80, occupied());
    fleet.observe(start + 100, {});
    fleet.observe(start + 500, {});
    fleet.observe(start + 900, {});
    fleet.observe(start + 1099, {});
}

void reversible_sleep(const std::filesystem::path& fixtures) {
    Config defaults;
    defaults.absence_ms = 1000;
    defaults.stale_ms = 500;
    defaults.wake_route_port = "replay";
    check(defaults.away_action == AwayAction::sleep && defaults.animation == Animation::instant);
    auto old = read_config(fixtures / "fast.conf");
    check(old.away_action == AwayAction::os_idle && old.animation == Animation::linear && old.stale_ms == 400);
    check(bind_wake_route(defaults, "other").wake_route_port.empty());
    check(bind_wake_route(defaults, "replay").wake_route_port == "replay");
    check(!all_outputs_selected(std::vector<std::string>{"desk", "DESK"}, std::vector<std::string>{"desk", "desk"}));

    MockDisplay desk;
    ScreenPower power;
    power.outputs = {&desk};
    DisplayFleet fleet(defaults, desk, {}, {}, false, nullptr, &power, "Desk");
    fleet.observe(0, {});
    fleet.observe(400, {});
    fleet.observe(800, {});
    fleet.observe(1100, {});
    check(fleet.presence().state() == State::away && power.sleeps == 0 && desk.current == 0);
    departure(fleet, 1200);
    check(power.sleeps == 0);
    fleet.observe(2300, {});
    check(power.sleeps == 1 && desk.current == 0);

    fleet.session_locked(2310, true);
    check(power.wakes == 0);
    fleet.observe(2320, occupied()); // First returning evidence wakes to the lock screen.
    check(power.wakes == 1 && fleet.presence().has_return_evidence());
    check(fleet.last_wake_cause() == WakeCause::early_evidence);
    check(power.native_wake_cause == WakeCause::early_evidence);
    fleet.observe(2340, {}); // A short reflection cannot reissue sleep.
    fleet.observe(2390, occupied());
    fleet.observe(2480, occupied());
    fleet.observe(2490, {});
    fleet.observe(2850, {});
    fleet.observe(3250, {});
    fleet.observe(3490, {});
    check(power.sleeps == 1);
    fleet.session_locked(3500, false);

    departure(fleet, 3600);
    fleet.observe(4700, {});
    fleet.pause(4710, true); // Manual, host suspend and session holds use the same release.
    check(power.sleeps == 2 && power.wakes == 2 && !fleet.deadline());
    check(fleet.last_wake_cause() == WakeCause::recovery);
    check(power.native_wake_cause == WakeCause::recovery);
    fleet.pause(4800, false);
    departure(fleet, 4900);
    fleet.observe(6000, {});
    fleet.tick(6500);
    check(power.sleeps == 3 && power.wakes == 2 && !fleet.deadline());
    check(fleet.presence().reason() == Reason::stale);
    fleet.observe(6510, {});
    fleet.observe(6520, occupied());
    fleet.tick(6600); // A timer alone cannot complete a recovered return.
    fleet.observe(6601, {});
    check(power.wakes == 2);
    departure(fleet, 6700);
    check(power.wakes == 3 && fleet.last_wake_cause() == WakeCause::return_confirmed);
    check(power.native_wake_cause == WakeCause::return_confirmed);
    fleet.observe(7800, {});
    SensorSession sensor(fleet);
    const auto obsolete = sensor.connect(7810); // A new local owner cancels an old request.
    sensor.disconnect(7815);
    check(power.sleeps == 4 && power.wakes == 4 && !sensor.decode(obsolete, 0xf4));
    auto fallback = defaults;
    fallback.wake_route_port.clear();
    fleet.reconfigure(7900, fallback, false);
    departure(fleet, 8000);
    fleet.observe(9100, {});
    check(power.sleeps == 4 && desk.current == 0 && !fleet.display_ok());
    old.stale_ms = 500;
    fleet.reconfigure(9200, old, false);
    departure(fleet, 9300);
    fleet.observe(10400, {});
    check(power.sleeps == 4 && desk.current == 0);
}

void transient_group_and_fail_open() {
    Config defaults;
    defaults.absence_ms = 1000;
    defaults.stale_ms = 500;
    defaults.animation = Animation::linear;
    defaults.fade_ms = 200;
    defaults.wake_route_port = "replay";
    ScreenPower power;
    power.active = {"desk", "hdr"};
    MockDisplay unused;
    std::vector<DisplayBinding> bindings{{"desk", {}, {}}, {"hdr", {}, {}}};
    DisplayFleet fleet(defaults, unused, bindings, [&](const char* id) {
        auto display = std::make_unique<MockDisplay>();
        display->available = std::string_view(id) != "hdr";
        power.outputs.push_back(display.get());
        return display;
    }, false, nullptr, &power);
    auto* desk = power.outputs[0];
    auto* hdr = power.outputs[1];

    departure(fleet, 0);
    fleet.observe(1100, {});
    fleet.tick(1180);
    check(desk->current > 0 && hdr->current == 0 && hdr->rejected == 1 && power.sleeps == 0);
    fleet.observe(1181, occupied());
    fleet.observe(1190, {});
    fleet.tick(1299);
    check(desk->current == 0 && power.sleeps == 0 && power.wakes == 0);

    // An added unselected output cancels a transition before any session-wide command.
    departure(fleet, 1400);
    fleet.observe(2500, {});
    fleet.tick(2580);
    power.active.push_back("projector");
    fleet.tick(2700);
    check(desk->current == 0 && power.sleeps == 0 && !fleet.display_ok());
    fleet.reset(2750, Reason::display_changed);
    departure(fleet, 2800);
    fleet.observe(3900, {});
    fleet.tick(3950);
    check(desk->current == 0 && power.sleeps == 0);

    power.active.pop_back();
    fleet.reset(4000, Reason::display_changed);
    departure(fleet, 4100);
    fleet.observe(5200, {});
    fleet.tick(5300);
    check(desk->current > 0);
    fleet.tick(5400);
    check(desk->current == 0 && hdr->current == 0 && power.sleeps == 1);
    fleet.reset(5410, Reason::disconnected);
    check(power.wakes == 1);

    power.sleep_ok = false;
    departure(fleet, 5500);
    fleet.observe(6600, {});
    fleet.tick(6800);
    check(desk->current == 0 && power.sleeps == 2 && power.wakes == 2 && !fleet.display_ok());
    departure(fleet, 6900);
    fleet.observe(8000, {});
    fleet.tick(8200);
    check(desk->current == 0 && power.sleeps == 2);
}

class LockCallback final : public ActionBackend {
public:
    bool set(IdleRequest, bool) override { return true; }
    bool supports_lock() const override { return true; }
    bool lock_session() override { ++attempts; return true; }
    int attempts = 0;
};

// Synthetic LD2410C reports traverse the live session/parser and normal fleet.
// Arrival times, not gate equality, define fresh observations.
void radar_continuity() {
    constexpr std::array<std::uint8_t, 23> basic{
        0xf4,0xf3,0xf2,0xf1,13,0,2,0xaa,0,0,0,0,0,0,0,0,0,0x55,0,0xf8,0xf7,0xf6,0xf5};
    constexpr std::array<std::uint8_t, 43> empty{
        0xf4,0xf3,0xf2,0xf1,33,0,1,0xaa,0,0,0,0,0,0,0,0,0,8,8,
        0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0x55,0,0xf8,0xf7,0xf6,0xf5};
    auto positive = empty;
    positive[21] = 90;
    Config config;
    config.absence_ms = 1000;
    config.wake_route_port = "replay";
    config.power.lock_ms = 1200;
    LockCallback lock;
    PresenceActions actions(config.power, lock);
    MockDisplay desk;
    ScreenPower power;
    DisplayFleet fleet(config, desk, {}, {}, false, &actions, &power, "desk");
    SensorSession sensor(fleet);
    auto id = sensor.connect(0);
    auto send = [&](Millis now, std::span<const std::uint8_t> bytes) {
        check(sensor.begin_batch(id, now));
        unsigned count = 0;
        for (auto byte : bytes) if (auto sample = sensor.decode(id, byte)) {
            fleet.observe(now, *sample);
            ++count;
        }
        fleet.tick(now);
        return count;
    };
    check(send(0, basic) == 0 && fleet.presence().state() == State::unknown);
    for (Millis i = 1; i <= 100; ++i) check(send(i * 100, positive) == 1);
    for (Millis i = 1; i <= 5; ++i) check(send(10000 + i * 100, basic) == 0);
    check(fleet.presence().state() == State::present && send(10600, positive) == 1);
    check(!sensor.begin_batch(id, 10599)); // old receipt
    auto report = std::span<const std::uint8_t>(positive);
    check(!send(10700, report.first(22)));
    fleet.tick(11499);
    check(fleet.presence().state() == State::present);
    check(!send(11500, report.subspan(22)));
    check(fleet.presence().state() == State::unknown && fleet.presence().reason() == Reason::stale);
    check(!send(11600, basic) && !send(12000, basic));
    check(!power.sleeps && !power.wakes && !lock.attempts && !desk.current);
    check(send(12100, positive) == 1 && fleet.presence().state() == State::present);
    check(send(12200, empty) == 1 && send(12700, empty) == 1 && send(13200, empty) == 1);
    check(actions.deadline() == 14400);
    check(fleet.notification_plan(13200)[1] == 14400);
    pressense::DesktopBridge alerts(true);
    std::ostringstream messages;
    alerts.frame(13200, fleet, {});
    alerts.drain(messages);
    check(messages.str().empty());
    alerts.enable_alerts();
    alerts.frame(13200, fleet, {});
    alerts.drain(messages);
    check(messages.str() == "PSN1 13200 3 14400 0 0 0 0\n");
    alerts.event(13201, pressense::Link::lost);
    alerts.drain(messages);
    check(messages.str().ends_with("PSN1 13201 4 0 0 0 0 0\n"));
    alerts.frame(13201, fleet, {});
    alerts.event(13202, pressense::Link::resumed);
    std::ostringstream reset;
    alerts.drain(reset);
    check(reset.str() == "PSN1 13202 0 0 0 0 0 0\n");
    alerts.frame(13203, fleet, {});
    alerts.disable_alerts();
    alerts.frame(13204, fleet, {});
    alerts.event(13205, pressense::Link::lost);
    alerts.enable_alerts();
    alerts.enable_alerts();
    alerts.frame(13206, fleet, {});
    std::ostringstream restarted;
    alerts.drain(restarted);
    check(restarted.str() == "PSN0\nPSN1 13206 3 14400 0 0 0 0\n");
    fleet.tick(14100);
    check(fleet.notification_plan(14100)[1] == 0);
    fleet.tick(14400);
    check(!lock.attempts && !actions.deadline() && !power.sleeps);
    check(!send(14500, report.first(22)));
    sensor.disconnect(14510);
    const auto old = id;
    id = sensor.connect(14600);
    check(!sensor.begin_batch(old, 14601) && !sensor.decode(old, 0xf4));
    check(!send(14602, report.subspan(22)));
    check(send(14700, positive) == 1 && fleet.presence().state() == State::present);
    check(!power.wakes && !power.sleeps && !desk.current);
}

void lock_grace_keeps_return_cancellable() {
    Config defaults;
    defaults.absence_ms = 1000;
    defaults.stale_ms = 500;
    defaults.animation = Animation::linear;
    defaults.fade_ms = 200;
    defaults.power.lock_ms = 100;
    defaults.wake_route_port = "replay";
    LockCallback lock;
    PresenceActions actions(defaults.power, lock);
    MockDisplay desk;
    ScreenPower power;
    power.outputs = {&desk};
    DisplayFleet fleet(defaults, desk, {}, {}, false, &actions, &power, "desk");

    departure(fleet, 0);
    fleet.observe(1100, {});
    check(actions.deadline() == 1200 && power.sleeps == 0 && desk.current == 0);
    fleet.observe(1199, occupied());
    fleet.tick(1200);
    check(lock.attempts == 0 && power.sleeps == 0 && !actions.deadline());
    fleet.observe(1290, occupied());
    departure(fleet, 1400);
    fleet.observe(2500, {});
    fleet.tick(2600);
    check(lock.attempts == 1 && power.sleeps == 1 && desk.current == 0);
    fleet.session_locked(2610, true);
    fleet.observe(2620, occupied());
    check(power.wakes == 1 && lock.attempts == 1);
}

class FakeCamera final : public CameraProbe {
public:
    VerifierCapabilities capabilities() const override {
        return {"fake-camera", VerifierConsent::synthetic, true, true};
    }
    bool start(std::string_view device, unsigned sensitivity) override {
        check(device == "test-camera" && !open);
        ++starts;
        level = sensitivity;
        open = true;
        return true;
    }
    std::optional<CameraResult> take_result() override { return result; }
    void cancel() override {
        if (open) ++closes;
        open = false;
        result.reset();
    }

    std::optional<CameraResult> result;
    unsigned level = 0;
    unsigned starts = 0;
    unsigned closes = 0;
    bool open = false;
};

Config camera_config(bool sleep, bool wake) {
    Config config;
    config.absence_ms = 1000;
    config.stale_ms = 2000;
    config.wake_route_port = "replay";
    config.camera.master = true;
    config.camera.device = "test-camera";
    config.camera.before_sleep = sleep;
    config.camera.before_wake = wake;
    config.camera.sleep_sensitivity = 73;
    config.camera.wake_sensitivity = 39;
    return config;
}

void camera_veto_and_cancellation() {
    auto config = camera_config(true, false);
    FakeCamera probe;
    MockDisplay desk;
    ScreenPower power;
    std::vector<std::pair<CameraResult, Millis>> reports;
    DisplayFleet fleet(config, desk, {}, {}, false, nullptr, &power, "desk", &probe,
        [&](Millis, CameraPhase phase, CameraResult result, Millis elapsed) {
            check(phase == CameraPhase::sleep);
            reports.emplace_back(result, elapsed);
        });
    departure(fleet, 0);
    check(probe.starts == 0);
    fleet.observe(1100, {});
    check(probe.open && probe.level == 73 && !power.sleeps);
    probe.result = CameraResult::person;
    fleet.tick(1170);
    check(!probe.open && !power.sleeps && reports.size() == 1);
    check(reports.back() == std::pair{CameraResult::person, Millis{70}});
    for (Millis now = 2000; now <= 16100; now += 1000) fleet.observe(now, {});
    check(probe.starts == 1);
    fleet.tick(16170);
    check(probe.starts == 2 && probe.open);
    probe.result = CameraResult::person;
    fleet.tick(16200);
    for (Millis now = 17000; now <= 39000; now += 1000) fleet.observe(now, {});
    check(probe.starts == 2 && probe.closes == 2 && !power.sleeps && !fleet.display_ok());

    departure(fleet, 40000);
    fleet.observe(41100, {});
    check(probe.open);
    fleet.observe(41120, occupied());
    check(!probe.open && reports.size() == 2);
    fleet.observe(41210, occupied());
    departure(fleet, 45000);
    fleet.observe(46100, {});
    check(probe.open);
    fleet.reset(46120, Reason::disconnected);
    check(!probe.open && !fleet.deadline() && !power.sleeps);
}

class ShadePower : public DisplayPower {
public:
    bool supports_sleep(std::span<const std::string>) const override { return false; }
    bool sleep_displays() override { std::abort(); }
    bool wake_displays() override { std::abort(); }
    bool supports_software_shade() const override { return true; }
};

class CustomBench : public ConsoleDisplayPower, public Display {
public:
    bool shade(Shade value) override {
        const bool visible = value.opacity > 0;
        if (visible != mounted) events += visible ? '+' : '-';
        mounted = visible;
        return true;
    }
    bool shade_supported = true;
    bool supports_software_shade() const override { return local && unlocked && shade_supported; }
    bool local_scope(std::span<const std::string> selected) const {
        return local && enumerated && !clone && all_outputs_selected(active, selected);
    }
    bool notification_route(AwayAction action, std::span<const std::string> selected) const override {
        return unlocked && (action == AwayAction::software_shade ? supports_software_shade() : local_scope(selected));
    }
    bool supports_sleep(std::span<const std::string> selected) const override {
        ++scope_checks;
        return local_scope(selected);
    }
    bool saver_running() const override { return saver; }
    bool saver_close_eligible(std::span<const std::string> selected) const override {
        ++preflights;
        return saver && trusted && !secure && unique && unlocked && supports_wake(selected);
    }
    bool trusted = true, secure = false, unique = true;
    mutable unsigned preflights = 0;
    bool request_system_saver_start(std::span<const std::string> selected) override {
        media_now += saver_delay;
        if (!supports_wake(selected) || saver || !saver_accepts) return false;
        events += 'A'; saver = true; return true;
    }
    bool input_changed = false;
    Millis checked_at = 0;
    ReturnCheck bind_return(std::span<const std::string> selected) const override {
        if (!layered_saver || !unlocked || !local_scope(selected)) return {};
        return [this](auto ids, Millis deadline) {
            return !input_changed && checked_at < deadline && !saver && unlocked && local_scope(ids);
        };
    }
    bool request_system_saver_start_for_idle(std::span<const std::string> selected, bool,
                                              ReturnCheck* gate = nullptr) override {
        if (!request_system_saver_start(selected)) return false;
        if (gate && layered_saver) {
            *gate = [this](auto targets, Millis deadline) {
                return !input_changed && checked_at < deadline && !saver && trusted && !secure &&
                    unique && unlocked && supports_wake(targets);
            };
        }
        return true;
    }
    void close_system_saver(std::span<const std::string> selected) override {
        if (supports_wake(selected) && saver && trusted && !secure && unique && unlocked) { events += 'C'; saver = false; }
    }
    bool supports_system_saver() const override { return true; }
    void close_return_saver(std::span<const std::string> selected, bool infer_wake, InferredWake& inferred) override {
        const bool trusted_attempt = layered_saver && infer_wake && saver_close_eligible(selected);
        close_system_saver(selected);
        if (trusted_attempt) {
            inferred = wake_displays_for(WakeCause::return_confirmed)
                ? InferredWake::accepted : InferredWake::unconfirmed;
        }
    }
    bool layered_saver = false;
    bool saver = false;
    mutable unsigned scope_checks = 0;
    bool healthy() const override { return good; }
    bool camera_session_unlocked() const override { return unlocked; }
    bool unlocked = true;
    bool local = true, enumerated = true;
    bool sleep_displays() override {
        media_calls_at_sleep = media_calls;
        media_now += saver_delay;
        events += 'S';
        return sleep_accepts;
    }
    MediaDeadline media_clock() const noexcept override { return media_now; }
    void media_expired() noexcept override { ++expired_reports; }
    unsigned expired_reports = 0;
    MediaDeadline media_now = MediaClock::now();
    std::chrono::milliseconds saver_delay{};
    unsigned media_calls_at_sleep = 0;
    void pause_current_media(bool toggle, MediaDeadline) noexcept override { ++media_calls; if (toggle) ++media_toggles; }
    void pause_media_for_accepted_saver(bool toggle, MediaDeadline cutoff) noexcept override {
        ++media_saver_calls;
        pause_current_media(toggle, cutoff);
    }
    bool media_resume_supported() const noexcept override { return resume_supported; }
    void pause_media_with_resume(MediaDeadline cutoff, bool accepted_saver) noexcept override {
        ++resume_arms;
        DisplayPower::pause_media_with_resume(cutoff, accepted_saver);
    }
    void media_return_tentative() noexcept override { ++tentative_returns; }
    void media_return_confirmed(MediaDeadline cutoff) noexcept override {
        check(cutoff > media_now);
        ++confirmed_returns;
    }
    bool resume_supported = false;
    unsigned resume_arms = 0, tentative_returns = 0, confirmed_returns = 0;
    unsigned media_saver_calls = 0;
    bool sleep_accepts = true, saver_accepts = true;
    void cancel_media_pause() noexcept override { ++media_cancels; }
    unsigned media_calls = 0, media_toggles = 0, media_cancels = 0;
    bool wake_displays() override {
        check(!mounted);
        events += 'W';
        return accepted;
    }
    std::vector<std::string> active{"desk"};
    bool mounted = false, accepted = true, clone = false, good = true;
    std::string events;
};

Config custom_config(bool away = false, bool returning = false) {
    auto c = camera_config(away, returning);
    c.away_action = AwayAction::software_shade;
    c.shade_blank = true;
    return c;
}

void slow_group_warning(const std::filesystem::path& fixtures) {
    auto cfg = camera_config(false, false);
    CustomBench os;
    DisplayFleet desk(cfg, os, {{"desk", fixtures / "slow-away.conf", {}}},
        [](const char*) { return std::make_unique<MockDisplay>(); }, false, nullptr, &os);
    departure(desk, 0);
    check(desk.notification_plan(1099)[2] == 5100);
    for (Millis t : {1100, 2000, 3100, 4000, 5099}) {
        desk.observe(t, {});
        check(desk.presence().state() == State::away);
        check(desk.notification_plan(t)[2] == 5100 && os.events.empty());
    }
    desk.observe(5100, {});
    check(os.events == "S" && !desk.notification_plan(5100)[2]);

    CustomBench shade;
    shade.active = {"desk", "side"};
    DisplayFleet retry(custom_config(), shade, {{"desk", {}, {}}, {"side", fixtures / "slow-away.conf", {}}},
        [](const char*) { return std::make_unique<MockDisplay>(); }, false, nullptr, &shade);
    retry.session_display(SessionDisplay::on);
    shade.shade_supported = false;
    departure(retry, 0);
    for (Millis t : {1100, 2000, 3100, 4000, 5100}) retry.observe(t, {});
    check(!retry.software_shading());
    shade.shade_supported = true;
    departure(retry, 5200);
    check(retry.notification_plan(6299)[5] == 10300);
    for (Millis t : {6300, 7200, 8300, 9200, 10299}) {
        retry.observe(t, {});
        check(retry.presence().state() == State::away);
        check(retry.notification_plan(t)[5] == 10300);
    }
    retry.observe(10300, {});
    check(retry.software_shading() && !retry.notification_plan(10300)[5]);
}

void alert_action_parity() {
    for (const auto action : {AwayAction::sleep, AwayAction::system_screensaver, AwayAction::software_shade}) {
        auto cfg = camera_config(true, false);
        cfg.away_action = action;
        CustomBench os;
        FakeCamera camera;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk", &camera);
        desk.session_display(SessionDisplay::on);
        departure(desk, 0);
        const auto slot = action == AwayAction::sleep ? 2 : action == AwayAction::system_screensaver ? 4 : 5;
        const auto checks = os.scope_checks;
        const auto pending = desk.notification_plan(1099);
        check(pending[slot] == 1100 && pending[3] == 1100);
        check(!desk.notification_plan(1098)[slot]); // before the latest report
        check(!desk.notification_plan(1100)[slot]); // expired
        check(!desk.notification_plan(1099 + cfg.stale_ms)[0]);
        os.unlocked = false;
        check(!desk.notification_plan(1099)[slot]);
        os.unlocked = true;
        check(desk.notification_plan(1099)[slot] == 1100);
        os.local = false;
        const auto blocked = desk.notification_plan(1099);
        check(!blocked[slot] && !blocked[3] && os.scope_checks == checks);
        desk.observe(1100, {});
        check(!camera.starts && os.events.empty());
    }
    {
        auto config = custom_config();
        CustomBench os;
        DisplayFleet desk(config, os, {}, {}, false, nullptr, &os, "desk");
        desk.session_display(SessionDisplay::on);
        os.shade_supported = false;
        departure(desk, 0);
        check(!desk.notification_plan(1099)[5]);
        desk.observe(1100, {});
        check(!desk.software_shading());
        os.shade_supported = true;
        departure(desk, 1200);
        check(desk.notification_plan(2299)[5] == 2300);
        desk.observe(2300, {});
        check(desk.software_shading());
    }
    for (const auto mode : {AwayAction::sleep, AwayAction::system_screensaver,
                            AwayAction::software_shade, AwayAction::os_idle}) {
        for (const bool camera : {false, true}) for (const bool cancel : {false, true}) {
            const auto run = [&](bool enabled) {
                auto config = camera_config(camera, false);
                config.away_action = mode;
                if (mode == AwayAction::os_idle) config.power.lock_ms = 300;
                CustomBench os;
                FakeCamera probe;
                LockCallback lock;
                PresenceActions actions(config.power, lock);
                DisplayFleet desk(config, os, {}, {}, false, &actions, &os, "desk", &probe);
                desk.session_display(SessionDisplay::on);
                pressense::DesktopBridge pipe(true);
                if (enabled) pipe.enable_alerts();
                std::ostringstream trace;
                const auto observe = [&](Millis time, bool present) {
                    const auto sample = present ? occupied() : Sample{};
                    desk.observe(time, sample);
                    pipe.frame(time, desk, sample);
                    std::ostringstream wire;
                    pipe.drain(wire);
                    check(wire.str().starts_with("PSN1 ") == enabled);
                    trace << time << ':' << os.events << ':' << probe.starts << ':' << probe.open
                          << ':' << lock.attempts << ':' << actions.deadline().value_or(0)
                          << ':' << desk.deadline().value_or(0) << ':' << os.scope_checks << '\n';
                };
                observe(0, true);
                observe(100, false);
                observe(600, false);
                observe(1099, cancel && mode != AwayAction::os_idle);
                check(!probe.starts && !lock.attempts && os.events.empty());
                observe(1100, cancel && mode != AwayAction::os_idle);
                if (mode == AwayAction::os_idle) check(actions.deadline() == 1400);
                else if (camera) check(probe.starts == unsigned(!cancel));
                if (probe.open) probe.result = CameraResult::clear;
                observe(1200, cancel);
                observe(1399, cancel);
                check(!lock.attempts);
                observe(1400, cancel);
                if (cancel) check(!probe.starts && os.events.empty() && !lock.attempts);
                else if (mode == AwayAction::os_idle) check(lock.attempts == 1);
                else check(!os.events.empty());
                return trace.str();
            };
            check(run(false) == run(true));
        }
    }
}

void scoped_sleep_restore() {
    for (int change = 0; change < 10; ++change) {
        CustomBench os;
        DisplayFleet desk(camera_config(false, false), os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        check(os.events == "S");
        switch (change) {
        case 0: os.active.push_back("projector"); break;
        case 1: os.active = {"replacement"}; break;
        case 2: os.clone = true; break;
        case 3: os.enumerated = false; break;
        case 4: os.local = false; break;
        case 5: desk.session_locked(1110, true); break;
        case 6: desk.manual_pause(1110, true); break;
        case 7: desk.relinquish_sleep(); break; // batched console handoff
        case 8: os.active.clear(); break;
        }
        if (change == 4) desk.pause(1120, true);
        else if (change == 5 || change == 1) desk.observe(1120, occupied());
        else desk.reset(1120, Reason::display_changed);
        const bool blocked = change < 5 || change == 8;
        check(desk.wake_blocked() == blocked);
        check(os.events == (change == 5 || change == 9 ? "SW" : "S"));
        os.active = {"desk"};
        os.clone = false;
        os.local = os.enumerated = true;
        desk.reset(1130, Reason::connected);
        desk.observe(1140, occupied());
        check(os.events == (change == 5 || change == 9 ? "SW" : "S"));
    }
    SessionPowerEvents signal;
    check(signal.latest(false) == SessionDisplay::unsubscribed);
    check(signal.latest(true) == SessionDisplay::unknown);
    for (auto basis : {signal.latest(false), signal.latest(true), SessionDisplay::off}) {
        for (bool scoped : {false, true}) {
            CustomBench os;
            DisplayFleet desk(custom_config(), os, {}, {}, false, nullptr, &os, "desk");
            departure(desk, 0);
            desk.observe(1100, {});
            desk.session_display(basis);
            if (!scoped) os.active.push_back("unrelated");
            desk.observe(1200, occupied());
            desk.observe(1280, occupied());
            check(os.events == (scoped ? "+-W" : "+-"));
            if (scoped) check(desk.last_wake_basis() == basis);
            else check(!desk.last_wake_basis());
        }
    }
}

// Mimic the Windows worker boundary: completion belongs to a process handle,
// not to the next probe opened after cancellation.
void custom_cancel_reopen() {
    struct Jobs final : CameraProbe {
        int next = 0, current = 0;
        std::array<std::optional<CameraResult>, 3> results{};
        VerifierCapabilities capabilities() const override {
            return {"job-fixture", VerifierConsent::synthetic, true, true};
        }
        bool start(std::string_view, unsigned) override { current = ++next; return true; }
        std::optional<CameraResult> take_result() override { return results.at(current); }
        void cancel() override { current = 0; }
    } camera;
    CustomBench os;
    DisplayFleet desk(custom_config(false, true), os, {}, {}, false, nullptr, &os, "desk", &camera);
    departure(desk, 0);
    desk.observe(1100, {});
    desk.observe(1200, occupied());
    desk.observe(1280, occupied());
    check(camera.current == 1);
    desk.reset(1290, Reason::disconnected);
    check(!camera.current && os.events == "+-");
    departure(desk, 5000);
    desk.observe(6100, {});
    desk.observe(6200, occupied());
    desk.observe(6280, occupied());
    check(camera.current == 2);
    camera.results[1] = CameraResult::person;
    desk.tick(6290);
    check(os.events == "+-+" && camera.current == 2);
    camera.results[2] = CameraResult::clear;
    desk.tick(6300);
    check(os.events == "+-+" && !camera.current);
    desk.dismiss_software_shade(6310);
}

void camera_requires_authorized_return() {
    for (int scenario = 0; scenario < 7; ++scenario) {
        CustomBench os;
        FakeCamera camera;
        auto config = camera_config(false, true);
        if (scenario == 5) config.away_action = AwayAction::software_shade;
        DisplayFleet desk(config, os, {}, {}, false, nullptr, &os, "desk", &camera);
        const bool owned = scenario >= 3;
        if (owned) {
            departure(desk, 0);
            desk.observe(1100, {});
        }
        desk.session_display(SessionDisplay::off);
        if (scenario == 6) os.unlocked = false; // Native state changes before queued lock notification.
        if (scenario == 0 || scenario == 5) os.active.push_back("unselected");
        if (scenario == 1 || scenario == 3) os.clone = true;
        if (scenario == 2 || scenario == 4) desk.session_locked(1110, true);
        desk.observe(1200, occupied());
        desk.observe(1280, occupied());
        check(!camera.open && camera.starts == 0);
        check(os.events == (scenario == 2 ? "W" : scenario == 3 ? "S" :
                            scenario == 4 || scenario == 6 ? "SW" : scenario == 5 ? "+-" : ""));
    }
    CustomBench os;
    FakeCamera camera;
    DisplayFleet desk(camera_config(false, true), os, {}, {}, false, nullptr, &os, "desk", &camera);
    departure(desk, 0);
    desk.observe(1100, {});
    desk.session_display(SessionDisplay::off);
    desk.observe(1200, occupied());
    desk.observe(1280, occupied());
    check(camera.open);
    desk.session_locked(1290, true);
    check(!camera.open && camera.closes == 1);
    desk.observe(1300, occupied());
    check(camera.starts == 1 && os.events == "SW");
}

// Exercise the independent review sequence on an already-spent return.
// A held Return can qualify without observing a saver. Neither a new
// Off nor unlocking starts a new occupancy.
void scoped_external_rearm() {
    enum class Trial { steady, unlock, lock_only, stale, partial, clone, nonlocal, unknown,
                       unsubscribed, locked_away, recovered, genuine, no_witness, failed_inference };
    using enum Trial;
    for (const auto test : {steady, unlock, lock_only, stale, partial, clone, nonlocal, unknown,
                            unsubscribed, locked_away, recovered, genuine, no_witness, failed_inference}) {
        CustomBench os;
        os.layered_saver = true;
        os.accepted = test != failed_inference;
        auto cfg = camera_config(false, false);
        cfg.away_action = AwayAction::system_screensaver;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        desk.session_display(SessionDisplay::on);
        departure(desk, 0);
        desk.observe(1100, {});
        check(os.events == "A");
        if (test != no_witness) desk.observe(1150, occupied());
        os.saver = false;
        desk.observe(1200, occupied());
        desk.observe(1300, occupied());
        check(os.events == "AW");
        if (test == steady || test == genuine) {
            // A new capture sees current power and the spent latch. The old
            // receipt, rearm flag and Return must not appear in the capture.
            check(desk.wake_status(SessionDisplay::on)[6] == 3);
            desk.reset_wake_diagnostics();
            check(desk.wake_status(SessionDisplay::on) == std::array<unsigned, 7>{1, 1, 0, 0, 0, 1, 0});
            check(desk.presence().state() == State::present && desk.last_wake_basis() == SessionDisplay::on);
        }
        if (test == unlock || test == lock_only || test == locked_away) desk.session_locked(1400, true);
        if (test == unlock) desk.session_locked(1450, false);
        if (test == stale) desk.tick(3400);
        if (test == partial) os.active.push_back("unselected");
        if (test == clone || test == recovered) os.clone = true;
        if (test == nonlocal) os.local = false;
        if (test == unknown) desk.session_display(SessionDisplay::unknown);
        if (test == unsubscribed) desk.session_display(SessionDisplay::unsubscribed);
        if (test >= partial && test <= genuine) {
            departure(desk, 1500);
            desk.observe(2600, {});
            os.active = {"desk"};
            os.local = true;
            os.clone = os.saver = false;
            if (test == recovered) desk.observe(2601, {}); // same Away, no new edge
        }
        const auto status = desk.wake_status(SessionDisplay::on);
        const bool next_wake = test == genuine || test == failed_inference;
        check(status[5] == unsigned(!next_wake) && status[3] == unsigned(test == genuine));
        os.accepted = true;
        const Millis start = test == stale ? 3500 : 2700;
        for (Millis t = start; t < start + 30000; t += 300) {
            desk.session_display(SessionDisplay::on);
            desk.session_display(SessionDisplay::off);
            desk.observe(t, occupied());
            desk.observe(t + 100, occupied());
        }
        check(std::count(os.events.begin(), os.events.end(), 'W') == (next_wake ? 2 : 1));
    }
}

// Same helper, two 60 s idle timeouts. A ten-second radar absence
// can already have bound Return before a new input stamp arrives.
// These are ordered inputs, not an attribution of a physical wake.
void idle_return_ordering() {
    for (bool off : {false, true}) for (bool changed : {false, true}) {
        auto cfg = camera_config(false, false);
        cfg.camera.master = false;
        cfg.away_action = AwayAction::os_idle;
        cfg.absence_ms = 10000;
        cfg.stale_ms = 900;
        cfg.return_ms = 80;
        CustomBench os;
        os.layered_saver = true;
        os.active.push_back("panel");
        DisplayFleet fleet(cfg, os, {{"panel", {}, {}}}, [](const char*) {
            return std::make_unique<MockDisplay>();
        }, false, nullptr, &os, "desk");
        fleet.session_display(SessionDisplay::on);
        for (Millis t = 0; t <= 193000; t += 100) {
            if (off && (t == 60000 || t == 135200)) fleet.session_display(SessionDisplay::off);
            if (t == 63500) fleet.session_display(SessionDisplay::on);
            if (t == 74600) os.input_changed = changed;
            const bool here = t < 200 || (t >= 63000 && t < 64000) || t >= 183000;
            fleet.observe(t, here ? occupied() : Sample{});
            if (t == 63500) check(os.events == "W");
        }
        std::cerr << "two cycles Off=" << off << " changed=" << changed << " calls=" << os.events << '\n';
        check(os.events == (off || !changed ? "WW" : "W"));
    }
}

// An API acceptance is not an On notification. Exercise the real power
// accumulator, including the empty drains between Windows messages.
void sustained_dark_returns() {
    enum class Trial { accepted, refused_twice, confirmed, refused_once, dropout, refused_on,
                       cached, single_report, batched_on, topology, locked, paused, stale };
    using enum Trial;
    for (auto test : {accepted, refused_twice, confirmed, refused_once, dropout, refused_on,
                      cached, single_report, batched_on, topology, locked, paused, stale}) {
        auto cfg = camera_config(false, false);
        cfg.camera.master = false;
        cfg.away_action = AwayAction::os_idle;
        cfg.absence_ms = 10000;
        cfg.stale_ms = 900;
        cfg.return_ms = 80;
        CustomBench os;
        os.layered_saver = true;
        DisplayFleet fleet(cfg, os, {}, {}, false, nullptr, &os, "desk");
        SessionPowerEvents power;
        const auto drain = [&] {
            fleet.session_power_events(power, true);
            if (power.take_wake()) fleet.display_woke();
        };
        power.observe(1);
        drain();
        fleet.observe(0, occupied());
        for (Millis t = 100; t < 11000; t += 100) fleet.observe(t, {});
        power.observe(0);
        drain();
        std::vector<Millis> calls;
        for (Millis t = 11000; t <= 101000; t += 100) {
            os.accepted = test == accepted || test == confirmed || test >= cached ||
                (test == refused_once && t > 12000) || t >= 18000;
            if (t == 12000) {
                if (test == confirmed || test == refused_on || test == batched_on) power.observe(1);
                if (test == batched_on) power.observe(0);
                if (test == topology) power.topology_changed();
                if (test == locked) fleet.session_locked(t, true);
                if (test == paused) fleet.pause(t, true);
                if (test == stale) fleet.reset(t, Reason::stale);
            }
            if (test != confirmed && test != refused_on && test != cached && t >= 13000 &&
                t % 2000 == 1000 && (test != single_report || t == 13000)) power.observe(0);
            const auto before = os.events.size();
            drain();
            fleet.tick(t);
            check(os.events.size() == before);
            fleet.observe(t, test == dropout && t == 27000 ? Sample{} : occupied());
            if (os.events.size() != before) {
                check(os.events.size() == before + 1 && os.events.back() == 'W');
                calls.push_back(t);
            }
        }
        const std::vector<Millis> sustained{11100, 31200, 51300, 71400, 91500};
        const std::vector<Millis> initially_refused{11100, 16200, 36300, 56400, 76500, 96600};
        const bool refused = test == refused_once || test == refused_twice || test == dropout;
        check(calls == (test == accepted ? sustained : refused ? initially_refused :
            test == single_report ? std::vector<Millis>{11100, 31200} : std::vector<Millis>{11100}));
    }
}

// A changed input stamp denies the On-only inference. A subsequent
// authoritative Off must qualify anew even if it interrupted that retry.
void observed_off_supersedes_inference() {
    for (unsigned visible : {1u, 2u}) {
        auto cfg = camera_config(false, false);
        cfg.away_action = AwayAction::os_idle;
        CustomBench os;
        os.layered_saver = true;
        DisplayFleet fleet(cfg, os, {}, {}, false, nullptr, &os, "desk");
        SessionPowerEvents power;
        power.observe(visible);
        fleet.session_power_events(power, true);
        departure(fleet, 0);
        fleet.observe(1100, {});
        os.input_changed = true;
        fleet.observe(1200, occupied());
        fleet.observe(1280, occupied());
        for (Millis t = 1380; t <= 6280; t += 100) fleet.observe(t, occupied());
        check(os.events.empty());
        power.observe(0);
        fleet.session_power_events(power, true);
        fleet.tick(6380);
        fleet.observe(6400, occupied());
        fleet.observe(6479, occupied());
        check(os.events.empty());
        fleet.observe(6480, occupied());
        check(os.events == "W");
    }
}

void fresh_wake_recheck() {
    enum class Case { failed, brief, partial, veto, negative, unavailable, acknowledged, accepted, paused,
                      locked, stale, topology, still_failed, input };
    using enum Case;
    bool passed = true;
    for (bool off : {true, false}) for (auto test : {failed, brief, partial, veto, negative, unavailable,
            acknowledged, accepted, paused, locked, stale, topology, still_failed, input}) {
        if (off && test == input) continue;
        const bool camera = test == veto || test == negative || test == unavailable;
        const bool sent = !camera && test != partial;
        auto cfg = camera_config(false, camera);
        cfg.away_action = AwayAction::os_idle;
        cfg.absence_ms = 10000;
        cfg.stale_ms = 900;
        cfg.return_ms = 80;
        CustomBench os;
        FakeCamera probe;
        os.layered_saver = true;
        os.accepted = test == acknowledged || test == accepted;
        DisplayFleet fleet(cfg, os, {}, {}, false, nullptr, &os, "desk", &probe);
        fleet.session_display(SessionDisplay::on);
        fleet.observe(0, occupied());
        for (Millis t = 100; t < 11000; t += 100) fleet.observe(t, {});
        if (off) fleet.session_display(SessionDisplay::off);
        os.clone = test == partial;
        fleet.observe(11000, occupied());
        fleet.observe(11080, occupied());
        if (camera) {
            check(probe.open);
            probe.result = CameraResult::clear;
            fleet.tick(11090);
            check(!probe.open);
        }
        check(os.events == (sent ? "W" : ""));
        os.clone = false;
        os.accepted = test != still_failed;
        if (test == input) os.input_changed = true;
        if (test == acknowledged) {
            fleet.session_display(SessionDisplay::on);
            fleet.display_woke();
            fleet.session_display(SessionDisplay::off);
        }
        if (test == paused) fleet.pause(11100, true);
        if (test == locked) fleet.session_locked(11100, true);
        if (test == topology) fleet.session_display(SessionDisplay::unknown);
        if (test == stale) fleet.tick(12000);
        for (Millis t = test == stale ? 12100 : 11200; t <= 16000; t += 100)
            fleet.observe(t, (test == brief || test == acknowledged) && t >= 15000 ? Sample{} : occupied());
        fleet.tick(16100);
        check(os.events == (sent ? "W" : "") && !probe.open);
        fleet.observe(16100, occupied());
        fleet.observe(16179, occupied());
        check(os.events == (sent ? "W" : "") && !probe.open);
        for (Millis t = 16180; t < 32000; t += 100) {
            fleet.observe(t, occupied());
            if (probe.open) {
                probe.result = test == negative ? CameraResult::clear :
                    test == unavailable ? CameraResult::unavailable : CameraResult::person;
                fleet.tick(t + 1);
            }
        }
        const bool retry = test == failed || test == brief || test == partial || test == veto || test == still_failed;
        const std::string expected(unsigned(sent) + unsigned(retry), 'W');
        std::cerr << "recheck Off=" << off << " case=" << int(test) << " calls=" << os.events << " starts=" << probe.starts << '\n';
        if (os.events != expected || probe.starts != (camera ? 2u : 0u) || probe.open) passed = false;
        if (test == still_failed || test == negative || test == unavailable || test == accepted || test == brief) {
            os.accepted = true;
            for (Millis t = 32000; t <= 39000; t += 100) {
                fleet.observe(t, t == 32000 || (t >= 33000 && t < 33300) ? Sample{} : occupied());
                if (probe.open) {
                    probe.result = CameraResult::person;
                    fleet.tick(t + 1);
                }
                // An unavailable probe has a longer, independent 20 s backoff.
                if (t < 33300 || (test == unavailable && t <= 36180))
                    check(os.events == expected && probe.starts == (camera ? 2u : 0u));
            }
            const bool denied = test == still_failed || test == negative || test == unavailable;
            check(os.events == expected + (denied ? "W" : "") && probe.starts == (camera ? 3u : 0u));
        }
    }
    check(passed);
    // Cancel a started recheck on a real On, topology change, lock,
    // control reload or stale radar, including while the camera is open.
    for (int stop = 0; stop < 6; ++stop) {
        auto cfg = camera_config(false, true);
        cfg.away_action = AwayAction::os_idle;
        CustomBench os;
        FakeCamera camera;
        DisplayFleet fleet(cfg, os, {}, {}, false, nullptr, &os, "desk", &camera);
        fleet.session_display(SessionDisplay::off);
        for (Millis t = 0; t <= 5400; t += 100) {
            fleet.observe(t, occupied());
            if (camera.open && camera.starts == 1) {
                camera.result = CameraResult::clear;
                fleet.tick(t + 1);
            }
        }
        check(camera.open && camera.starts == 2);
        if (stop == 0) fleet.session_display(SessionDisplay::on);
        if (stop == 1) fleet.session_display(SessionDisplay::unknown);
        if (stop == 2) fleet.session_locked(5450, true);
        if (stop == 3) fleet.controls(5450, cfg);
        if (stop == 4) fleet.reset(5450, Reason::stale);
        if (stop == 5) fleet.pause(5450, true);
        check(!camera.open);
        fleet.tick(5500);
        check(os.events.empty());
    }
}

void independent_dark_episode() {
    // A late Off after a native request must not cause another wake or standby.
    {
        CustomBench os;
        DisplayFleet desk(camera_config(false, false), os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        desk.observe(1200, occupied());
        check(os.events == "SW");
        desk.session_display(SessionDisplay::off);
        departure(desk, 1300);
        desk.observe(2400, {});
        desk.observe(2500, occupied());
        desk.observe(2580, occupied());
        check(os.events == "SW");
    }
    // The power backend receives no saver handle or authority to dismiss one.
    for (bool locked : {false, true}) {
        CustomBench os;
        DisplayFleet desk(custom_config(), os, {}, {}, false, nullptr, &os, "desk");
        desk.session_locked(0, locked);
        desk.session_display(SessionDisplay::off);
        desk.observe(100, occupied());
        desk.observe(150, {});
        desk.observe(200, occupied());
        desk.observe(279, occupied());
        check(os.events.empty());
        desk.observe(280, occupied());
        check(os.events == "W" && desk.last_wake_basis() == SessionDisplay::off);
        // Model the independent post-request observation of a still-running saver.
        check(saver_resume_guidance({true, true, false}, !locked).starts_with(
            locked ? "Windows owns sign-in" : "Normal dismissal"));
        desk.observe(380, occupied());
        check(os.events == "W");
    }
    for (unsigned seed = 1; seed <= 50; ++seed) {
        unsigned bits = seed;
        CustomBench os;
        auto config = custom_config();
        config.away_action = seed % 2 ? AwayAction::os_idle : AwayAction::sleep;
        DisplayFleet desk(config, os, {}, {}, false, nullptr, &os, "desk");
        desk.observe(0, occupied());
        for (Millis t = 100; t < 4100; t += 500) {
            bits = 1664525u * bits + 1013904223u;
            desk.session_display(SessionDisplay::on);
            desk.session_locked(t, bits & 1);
            desk.observe(t, occupied());
            desk.session_display(SessionDisplay::off);
            os.local = (bits & 2) != 0;
            os.clone = (bits & 4) != 0;
            os.accepted = (bits & 8) != 0;
            const auto before = os.events;
            desk.tick(t + 10);
            desk.observe(t + 20, occupied());
            desk.observe(t + 99, occupied());
            desk.tick(t + 100);
            check(os.events == before);
            desk.observe(t + 101, occupied());
            desk.session_display(SessionDisplay::off);
            desk.observe(t + 200, occupied());
            desk.observe(t + 400, occupied());
            // Unlock and power churn never grant another immediate request.
            check(os.events == before + (before.empty() && os.local && !os.clone ? "W" : ""));
        }
    }
    for (bool person : {false, true}) {
        CustomBench os;
        FakeCamera camera;
        DisplayFleet desk(custom_config(false, true), os, {}, {}, false, nullptr, &os, "desk", &camera);
        desk.session_display(SessionDisplay::off);
        desk.observe(10, occupied());
        desk.observe(90, occupied());
        check(camera.open && os.events.empty());
        camera.result = person ? CameraResult::person : CameraResult::clear;
        desk.tick(100);
        for (Millis t = 200; t < 5000; t += 100) desk.observe(t, occupied());
        check(camera.starts == 1 && os.events == (person ? "W" : ""));
    }
    CustomBench os;
    auto config = custom_config();
    config.away_action = AwayAction::os_idle;
    DisplayFleet desk(config, os, {}, {}, false, nullptr, &os, "desk");
    departure(desk, 0);
    desk.observe(1100, {});
    desk.session_display(SessionDisplay::off);
    desk.observe(1200, occupied());
    desk.observe(1280, occupied());
    check(os.events == "W");
    desk.session_display(SessionDisplay::on);
    desk.session_display(SessionDisplay::off);
    desk.observe(1300, occupied());
    desk.manual_pause(1310, true);
    desk.observe(1400, occupied());
    desk.manual_pause(1500, false);
    desk.observe(1600, occupied());
    desk.reset(1610, Reason::disconnected);
    desk.observe(1700, occupied());
    check(os.events == "W");
    desk.observe(1780, occupied());
    check(os.events == "WW");
}

void batched_dark_episodes() {
    {
        CustomBench os;
        DisplayFleet desk(custom_config(), os, {}, {}, false, nullptr, &os, "desk");
        SessionPowerEvents batch;
        batch.observe(0);
        desk.session_power_events(batch, true);
        desk.observe(0, occupied());
        batch.observe(1);
        batch.observe(0);
        desk.session_power_events(batch, true);
        desk.observe(80, occupied());
        check(os.events.empty()); // A positive from the old episode cannot qualify.
        desk.observe(160, occupied());
        check(os.events == "W");
    }
    {
        CustomBench os;
        DisplayFleet desk(camera_config(false, false), os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        SessionPowerEvents batch;
        for (unsigned raw : {0u, 1u, 0u}) batch.observe(raw);
        desk.session_power_events(batch, true);
        if (batch.take_wake()) desk.display_woke();
        check(os.events == "S");
        desk.reset(1200, Reason::disconnected);
        check(os.events == "SW" && desk.last_wake_cause() == WakeCause::recovery);
    }
    for (bool accepted : {true, false}) {
        CustomBench os;
        os.accepted = accepted;
        auto config = custom_config();
        config.away_action = AwayAction::os_idle; // isolate external power from owned shade
        DisplayFleet desk(config, os, {}, {}, false, nullptr, &os, "desk");
        SessionPowerEvents batch;
        auto drain = [&](std::initializer_list<unsigned> values) {
            for (auto value : values) batch.observe(value);
            desk.session_power_events(batch, true);
            check(!batch.take_wake());
        };
        drain({0});
        desk.observe(0, occupied());
        desk.observe(80, occupied());
        check(os.events == "W");
        drain({0, 2, 0});
        desk.observe(100, occupied());
        desk.observe(180, occupied());
        drain({99, 0});
        desk.observe(200, occupied());
        desk.observe(280, occupied());
        check(os.events == "W");
        drain({1, 0});
        desk.tick(400);
        desk.observe(410, occupied());
        drain({0});
        desk.observe(489, occupied());
        check(os.events == "W");
        desk.observe(490, occupied());
        check(os.events == "W");
        drain({0});
        desk.observe(600, occupied());
        desk.observe(700, occupied());
        check(os.events == "W");
        drain({1, 0});
        desk.observe(800, occupied());
        desk.tick(2800);
        desk.observe(2810, occupied());
        desk.observe(2890, occupied());
        check(os.events == "W"); // stale and reseeded Present is still one occupancy

        departure(desk, 3000);
        desk.observe(4100, {});
        desk.observe(4200, occupied());
        desk.observe(4279, occupied());
        check(os.events == "W");
        desk.observe(4280, occupied());
        check(os.events == "WW"); // confirmed Away and fresh Return
        drain({1, 0});
        departure(desk, 4400);
        desk.observe(5500, {});
        desk.observe(5600, occupied());
        os.active.push_back("unselected");
        desk.observe(5680, occupied());
        check(os.events == "WW" && desk.wake_blocked());
    }
}

void topology_event_order() {
    for (bool prior_wake : {false, true}) {
        for (bool off_last : {false, true}) {
            for (bool clone : {false, true}) {
                CustomBench os;
                DisplayFleet desk(custom_config(), os, {}, {}, false, nullptr, &os, "desk");
                SessionPowerEvents batch;
                batch.observe(prior_wake ? 0 : 1);
                desk.session_power_events(batch, true);
                desk.observe(0, occupied());
                desk.observe(80, occupied());
                check(os.events == (prior_wake ? "W" : ""));
                if (!off_last) batch.observe(0);
                batch.topology_changed();
                if (off_last) batch.observe(0);
                desk.session_power_events(batch, true);
                check(!batch.take_wake());
                desk.reset(100, Reason::display_changed);
                desk.observe(110, occupied());
                desk.observe(189, occupied());
                check(os.events == (prior_wake ? "W" : ""));
                os.clone = clone;
                desk.observe(190, occupied());
                check(os.events == (prior_wake || (off_last && !clone) ? "W" : ""));
                check(desk.wake_blocked() == (!prior_wake && off_last && clone));
            }
        }
    }
}

void independent_power_notifications() {
    SessionPowerEvents batch;
    batch.observe(0);
    batch.observe(2);
    check(batch.latest() == SessionDisplay::dim && !batch.take_wake());
    batch.observe(1);
    check(batch.latest() == SessionDisplay::on && batch.take_wake() && !batch.take_wake());
    batch.observe(0);
    batch.observe(99);
    check(batch.latest() == SessionDisplay::unknown && !batch.take_wake());
    ScreenPower power;
    MockDisplay display;
    DisplayFleet desk(camera_config(false, false), display, {}, {}, false, nullptr, &power, "desk");
    departure(desk, 0);
    desk.observe(1100, {});
    check(power.sleeps == 1);
    for (unsigned raw : {0u, 1u, 0u}) batch.observe(raw);
    desk.session_power_events(batch, true);
    if (batch.take_wake()) desk.display_woke();
    check(batch.latest() == SessionDisplay::off);
    desk.observe(1200, occupied());
    check(power.wakes == 0);
    desk.observe(1280, occupied());
    check(power.wakes == 1); // Intermediate On did not silently discard owned sleep.

    CustomBench os;
    DisplayFleet overlay(custom_config(), os, {}, {}, false, nullptr, &os, "desk");
    departure(overlay, 0);
    overlay.observe(1100, {});
    overlay.session_display(SessionDisplay::off);
    for (Millis now = 2100; now < 301100; now += 1000) overlay.observe(now, {});
    overlay.observe(301099, {});
    check(os.events == "+");
    overlay.tick(301100);
    overlay.observe(301101, occupied());
    check(os.events == "+-");
}

void custom_return_matrix() {
    for (auto status : {SessionDisplay::on, SessionDisplay::dim, SessionDisplay::off, SessionDisplay::unknown})
    for (bool accepted : {false, true})
    for (int action = 0; action < 12; ++action) {
        CustomBench os;
        os.accepted = accepted;
        {
            auto config = custom_config();
            if (action == 10) config.animation = Animation::linear;
            DisplayFleet desk(config, os, {}, {}, false, nullptr, &os, "desk");
            desk.session_display(SessionDisplay::on);
            departure(desk, 0);
            if (action == 9) desk.session_display(SessionDisplay::off);
            desk.observe(1100, {});
            desk.tick(1150);
            check(os.events == "+");
            desk.session_display(status);
            switch (action) {
            case 1: desk.escape_software_shade(1200); break;
            case 2: desk.manual_pause(1200, true); break;
            case 3: desk.session_locked(1200, true); break;
            case 4: desk.reset(1200, Reason::disconnected); break;
            case 5: desk.tick(3100); break;
            case 6: desk.reset(1200, Reason::display_changed); break;
            case 7: os.active.push_back("unselected"); break;
            case 8: os.clone = true; break;
            case 11: break; // Destruction alone must restore, never wake.
            }
            if (action != 11) {
                const Millis t = action == 5 ? 3200 : 1200;
                desk.observe(t, occupied());
                desk.observe(t + 79, occupied());
                check(os.events.find('W') == std::string::npos || action == 1);
                desk.observe(t + 80, occupied());
                desk.observe(t + 81, occupied());
                desk.escape_software_shade(t + 82);
                desk.reset(t + 83, Reason::connected);
                desk.observe(t + 84, occupied());
                const bool custom = action == 0 || action == 1 || action == 9 || action == 10;
                const bool should_request = (custom && status == SessionDisplay::unknown) ||
                    (status == SessionDisplay::off && action != 2 && action != 7 && action != 8);
                check(os.events == (should_request ? "+-W" : "+-"));
                if (custom && should_request) check(desk.last_custom_wake() ==
                    (accepted ? CustomWake::requested : CustomWake::failed));
            }
        }
        check(!os.mounted && os.events.starts_with("+-"));
    }
}

void custom_camera() {
    {
        CustomBench os;
        FakeCamera camera;
        DisplayFleet desk(custom_config(true), os, {}, {}, false, nullptr, &os, "desk", &camera);
        departure(desk, 0);
        desk.observe(1100, {});
        check(camera.open);
        desk.escape_software_shade(1110);
        desk.observe(1200, {});
        check(!camera.open && os.events.empty());
    }
    for (bool returning : {false, true}) {
        auto c = custom_config(!returning, returning);
        c.motion = {20, 0, 20};
        c.still = {};
        c.hysteresis = 0;
        CustomBench os;
        FakeCamera camera;
        DisplayFleet desk(c, os, {}, {}, false, nullptr, &os, "desk", &camera);
        Sample near{};
        near.motion[0] = returning ? 21 : 19;
        desk.observe(0, occupied());
        desk.observe(100, returning ? Sample{} : near);
        desk.observe(1100, returning ? Sample{} : near);
        if (returning) {
            desk.observe(1200, near);
            desk.observe(1280, near);
        }
        check(camera.open);
        camera.result = CameraResult::uncertain;
        desk.tick(1300);
        check(!camera.open && os.events == (returning ? "+" : ""));
        desk.observe(1350, returning ? occupied() : Sample{});
        check(os.events == (returning ? "+-W" : "+"));
    }
    for (auto at : {3099, 3100, 3101}) {
        CustomBench os;
        DisplayFleet desk(custom_config(), os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        desk.escape_software_shade(at);
        check(os.events == (at < 3100 ? "+-W" : "+-"));
    }
    {
        CustomBench os;
        DisplayFleet desk(custom_config(), os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        desk.session_display(SessionDisplay::off);
        os.good = false;
        desk.tick(1150);
        check(os.events == "+-" && !desk.display_ok());
    }
    for (bool away : {true, false})
    for (auto outcome : {CameraResult::person, CameraResult::clear, CameraResult::denied,
                         CameraResult::timeout, CameraResult::uncertain, CameraResult::dark}) {
        CustomBench os;
        FakeCamera camera;
        DisplayFleet desk(custom_config(away, !away), os, {}, {}, false, nullptr, &os, "desk", &camera);
        departure(desk, 0);
        desk.observe(1100, {});
        if (!away) {
            check(os.events == "+");
            desk.session_display(SessionDisplay::off);
            desk.observe(1200, occupied());
            desk.observe(1280, occupied());
        }
        check(camera.open && camera.starts == 1);
        const Millis start = away ? 1100 : 1280;
        if (outcome == CameraResult::timeout) {
            desk.tick(start + camera_capture_limit - 1);
            check(camera.open);
            desk.tick(start + camera_capture_limit);
        } else {
            camera.result = outcome;
            desk.tick(start + 1);
        }
        check(!camera.open && camera.closes == 1);
        if (away) {
            check(os.events == (outcome == CameraResult::person ? "" : "+"));
        } else {
            check(os.events == (outcome == CameraResult::clear ? "+" : "+-W"));
            if (outcome == CameraResult::clear) {
                desk.observe(1500, occupied());
                check(os.events == "+");
                desk.escape_software_shade(1510);
                check(os.events == "+-W");
            }
        }
    }
}

// Each seed has five independently replayable episodes with fake time. Print the
// shortest failing episode (seed + epoch) rather than any sensor payload.
void saver_camera_privacy() {
    auto cfg = custom_config(false, true);
    cfg.away_action = AwayAction::system_screensaver;
    for (int reason : {1, 2, 3, 0, 4}) {
        CustomBench os;
        os.saver = reason != 0;
        os.trusted = reason != 1;
        os.secure = reason == 2;
        os.unique = reason != 3;
        FakeCamera camera;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk", &camera);
        desk.session_display(SessionDisplay::on);
        for (Millis t = 0; t <= 500; t += 100) desk.observe(t, occupied());
        check(camera.starts == (reason == 4 ? 1u : 0u));
        check(os.preflights == (reason == 0 ? 0u : 1u) && os.events.empty());
        if (reason == 4) {
            os.secure = true; // Eligibility cannot authorize later dispatch.
            camera.result = CameraResult::person;
            desk.tick(501);
            check(!camera.open && os.events.empty());
        }
        os.saver = false;
        desk.observe(600, occupied());
        os.saver = true;
        os.trusted = os.unique = true;
        os.secure = false;
        desk.observe(1700, occupied());
        desk.observe(1800, occupied());
        check(os.preflights == (reason == 0 ? 1u : 2u));
    }
    CustomBench os;
    os.saver = os.secure = true;
    FakeCamera camera;
    DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk", &camera);
    desk.session_display(SessionDisplay::off);
    desk.observe(0, occupied());
    desk.observe(80, occupied());
    check(camera.open && os.preflights == 0); // Independent power wake still has a purpose.
    camera.result = CameraResult::person;
    desk.tick(81);
    check(os.events == "W" && !camera.open);
}

void media_pause_follows_confirmed_away_not_display_dispatch() {
    for (const auto action : {AwayAction::sleep, AwayAction::system_screensaver, AwayAction::software_shade, AwayAction::os_idle}) {
        for (const bool opted_in : {false, true}) {
            for (const bool dispatch_ok : {false, true}) {
                auto cfg = custom_config();
                cfg.away_action = action;
                cfg.pause_media_on_idle = opted_in;
                cfg.media_pause_toggle = true;
                CustomBench os;
                os.sleep_accepts = dispatch_ok;
                os.saver_accepts = dispatch_ok;
                os.shade_supported = dispatch_ok;
                DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
                desk.session_display(SessionDisplay::on);
                departure(desk, 0);
                check(os.media_calls == 0);
                desk.observe(1100, {});
                desk.tick(1199);
                desk.observe(1200, {});
                const unsigned expected = opted_in;
                check(os.media_calls == expected && os.media_toggles == expected);
                check(os.media_saver_calls == (action == AwayAction::system_screensaver && dispatch_ok ? expected : 0));
                desk.observe(1300, occupied());
                desk.observe(2000, occupied());
                desk.tick(2100);
                check(os.media_calls == expected);
            }
        }
    }

    auto cfg = custom_config();
    cfg.away_action = AwayAction::system_screensaver;
    cfg.pause_media_on_idle = true;
    CustomBench os;
    DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
    departure(desk, 0);
    os.saver = true; // An external saver starting before dispatch is not owned.
    desk.observe(1100, {});
    desk.tick(1199);
    // Presence confirmed Away even though an ambient saver was not started by
    // us. This is an ordinary request, not authority on its alternate desktop.
    check(os.media_calls == 1 && os.media_saver_calls == 0);
}

void media_pause_does_not_inherit_display_coverage_or_camera() {
    auto cfg = custom_config(true, false);
    cfg.away_action = AwayAction::system_screensaver;
    cfg.pause_media_on_idle = true;
    {
        CustomBench os;
        os.active.push_back("not-selected");
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        check(os.events.empty() && os.media_calls == 1 && os.media_saver_calls == 0);
    }
    {
        CustomBench os;
        FakeCamera camera;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk", &camera);
        departure(desk, 0);
        desk.observe(1100, {});
        check(os.media_calls == 1 && os.media_saver_calls == 0 && camera.open);
        camera.result = CameraResult::person;
        desk.tick(1101);
        desk.observe(1200, {});
        check(os.events.empty() && os.media_calls == 1 && !camera.open);
    }
}

void same_port_recovery_is_bounded_until_a_new_report() {
    pressense::SerialReconnect retry;
    check(!retry.remaining(100, true));
    for (const auto delay : {0u, 250u, 1000u, 4000u}) {
        retry.failed(100);
        check(!retry.remaining(5000, false));
        check(retry.remaining(100, true) == delay);
        check(retry.remaining(100 + delay, true) == 0);
        retry.opened();
        check(!retry.remaining(5000, true));
    }
    retry.failed(5000);
    check(!retry.remaining(10000, true));
    retry.report();
    retry.failed(10001);
    check(retry.remaining(10001, true) == 0);
}

void latest_media_result_requires_current_local_subscription() {
    pressense::DesktopBridge bridge(true);
    const auto report = bridge.media_report();
    std::ostringstream initial, output;
    bridge.subscribe(41);
    bridge.drain(initial);
    report(pressense::MediaResult::accepted);
    const auto unobserved = report.bound();
    for (const auto* invalid : {"M 40 1", "M 41", "M 41 0", "M 41 01", "M 41 +1", "M 41 2 3",
                                "M 41 18446744073709551616", "M 0 1", "m 41 1"})
        bridge.diagnostics_request(invalid);
    bridge.drain(output);
    check(output.str().empty());
    check(!bridge.diagnostics_active());
    for (int i = 0; i < 10000; ++i) {
        report(pressense::MediaResult::declined);
        bridge.wake_status({1, 3, 4, 1, 7, 1, 1});
    }
    bridge.diagnostics_request("M 41 1");
    check(bridge.diagnostics_generation() == 1);
    unobserved(pressense::MediaResult::accepted);
    bridge.wake_status({1, 3, 4, 1, 7, 1, 1}); // no originating lease
    bridge.drain(output);
    check(output.str().empty()); // No history from before capture.
    report(pressense::MediaResult::accepted);
    bridge.drain(output);
    check(output.str() == "PSM2 41 1 7\n");
    report(pressense::MediaResult::checking);
    report(pressense::MediaResult::declined);
    bridge.drain(output);
    check(output.str() == "PSM2 41 1 7\nPSM2 41 1 8\n");
    bridge.wake_status({3, 3, 2, 1, 2, 0, 0}, 1);
    bridge.wake_status({1, 3, 4, 1, 7, 1, 1}, 1);
    bridge.drain(output);
    check(output.str().ends_with("PSW2 41 1 1 3 4 1 7 1 1\n"));
    output.str("");
    report(pressense::MediaResult::no_player);
    const auto first_report = report.bound();
    const auto wake_id = bridge.diagnostics_generation();
    bridge.diagnostics_request("m 40 1");
    check(bridge.diagnostics_active());
    bridge.diagnostics_request("m 41 1");
    check(!bridge.diagnostics_active());
    bridge.drain(output);
    check(output.str().empty());
    bridge.diagnostics_request("M 41 1"); // stale start cannot renew
    check(!bridge.diagnostics_active());
    bridge.diagnostics_request("M 41 2");
    bridge.diagnostics_request("m 41 1"); // stale cancel cannot revoke the successor
    bridge.diagnostics_request("M 41 1");
    check(bridge.diagnostics_generation() == 2);
    first_report(pressense::MediaResult::accepted);
    bridge.wake_status({1, 3, 4, 1, 7, 1, 1}, wake_id);
    bridge.drain(output);
    check(output.str().empty());

    // Stop and restart after the writer popped each record and checked its
    // generation. The in-flight bytes must still identify the original lease.
    struct Restart final : std::stringbuf {
        pressense::DesktopBridge& bridge;
        const char* next;
        Restart(pressense::DesktopBridge& owner, const char* command) : bridge(owner), next(command) {}
        std::streamsize xsputn(const char* data, std::streamsize size) override {
            if (next) {
                bridge.request_media_status(41, bridge.diagnostics_generation(), false);
                bridge.diagnostics_request(next);
                next = nullptr;
            }
            return std::stringbuf::xsputn(data, size);
        }
    };
    Restart media(bridge, "M 41 3");
    std::ostream media_pipe(&media);
    report(pressense::MediaResult::accepted);
    bridge.drain(media_pipe);
    check(bridge.diagnostics_generation() == 3);
    check(media.str() == "PSM2 41 2 7\n");
    Restart wake(bridge, "M 41 4");
    std::ostream wake_pipe(&wake);
    bridge.wake_status({1, 3, 4, 1, 7, 1, 1}, 3);
    bridge.drain(wake_pipe);
    check(bridge.diagnostics_generation() == 4);
    check(wake.str() == "PSW2 41 3 1 3 4 1 7 1 1\n");
    report(pressense::MediaResult::no_player);
    bridge.subscribe(0);
    bridge.diagnostics_request("M 41 5");
    bridge.drain(output);
    check(output.str().empty());
}

void media_pause_never_renews_report_freshness_after_display_work() {
    auto cfg = custom_config();
    cfg.pause_media_on_idle = true;
    cfg.away_action = AwayAction::system_screensaver;
    for (const bool accepted : {false, true}) {
        CustomBench os;
        os.saver_accepts = accepted;
        os.saver_delay = std::chrono::seconds(5);
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        check(os.saver == accepted && os.media_calls == 0 && os.media_saver_calls == 0);
        desk.observe(1200, {});
        check(os.media_calls == 0 && os.expired_reports == 1);
    }
    cfg.away_action = AwayAction::sleep;
    CustomBench os;
    os.sleep_accepts = false;
    os.saver_delay = std::chrono::seconds(5);
    DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
    desk.session_display(SessionDisplay::on);
    departure(desk, 0);
    desk.observe(1100, {});
    check(os.events.find('S') != std::string::npos && os.media_calls == 1 && os.media_calls_at_sleep == 1);
}

void media_pause_cannot_learn_an_away_episode_from_an_empty_room() {
    auto cfg = custom_config();
    cfg.away_action = AwayAction::os_idle;
    cfg.pause_media_on_idle = true;
    CustomBench os;
    DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
    for (Millis t : {0, 500, 1000, 1200}) desk.observe(t, {});
    check(desk.presence().state() == State::away && os.media_calls == 0);

    auto disabled = cfg;
    disabled.pause_media_on_idle = false;
    DisplayFleet opted_out(disabled, os, {}, {}, false, nullptr, &os, "desk");
    departure(opted_out, 0);
    opted_out.tick(1100); // A timer is not a fresh report.
    check(os.media_calls == 0);
    opted_out.observe(1100, {}); // Confirmed yet opted out; consume the interval.
    opted_out.controls(1101, cfg);
    opted_out.observe(1200, {});
    check(os.media_calls == 0);
}

void media_pause_once_across_away_effects() {
    for (const bool toggle : {false, true}) {
        for (const auto next : {AwayAction::system_screensaver, AwayAction::sleep}) {
            auto cfg = custom_config();
            cfg.pause_media_on_idle = true;
            cfg.media_pause_toggle = toggle;
            CustomBench os;
            DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
            desk.session_display(SessionDisplay::on);
            departure(desk, 0);
            desk.observe(1100, {});
            check(desk.software_shading() && os.media_calls == 1);
            cfg.away_action = next;
            desk.controls(1120, cfg);
            if (next == AwayAction::sleep) {
                desk.session_locked(1150, true);
                desk.session_locked(1160, false);
                desk.observe(1200, occupied()); // one noisy frame after Unknown, not a return
                desk.observe(1210, {});
                desk.observe(2210, {});
                check(os.events.ends_with("S"));
            } else {
                desk.observe(1200, {});
                check(os.events.ends_with("A"));
            }
            check(os.media_calls == 1 && os.media_toggles == static_cast<unsigned>(toggle));

            // A genuine held return lets the next departure try once again.
            desk.observe(2400, occupied());
            desk.observe(2600, occupied());
            desk.observe(2800, occupied());
            desk.observe(2900, {});
            desk.observe(3900, {});
            check(os.media_calls == 2 && os.media_toggles == (toggle ? 2u : 0u));
        }
    }
}

void media_resume_requires_same_episode_held_return() {
    // The media worker must not race the owner thread while it is still
    // preparing the cooperative close. Account for close time in the same lease.
    {
        struct SaverBench final : CustomBench {
            MediaDeadline deadline{};
            void close_system_saver(std::span<const std::string> selected) override {
                CustomBench::close_system_saver(selected);
                media_now += std::chrono::milliseconds(450);
            }
            void media_return_confirmed(MediaDeadline cutoff) noexcept override {
                events += 'R';
                deadline = cutoff;
                ++confirmed_returns;
            }
        } os;
        auto cfg = custom_config();
        cfg.away_action = AwayAction::system_screensaver;
        cfg.pause_media_on_idle = cfg.media_resume_on_return = os.resume_supported = true;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        check(os.resume_arms == 1 && os.media_saver_calls == 1 && os.events == "A");
        desk.observe(1200, occupied());
        const auto original = os.media_now + std::chrono::milliseconds(1300);
        desk.observe(1300, occupied());
        desk.observe(1400, occupied());
        if (os.events != "ACR") std::cerr << "Synchronous order (A start, C close, R return): " << os.events << '\n';
        check(os.events == "ACR" && os.confirmed_returns == 1 && os.deadline == original);
    }
    // A departure camera delays the saver until after ordinary Pause. A
    // second camera on Return must finish before handing off that one receipt.
    enum class ReturnCase { lit, veto, expired, ready, stalled, slow_close, stale, lost_scope, pause_off, resume_off, no_worker };
    using enum ReturnCase;
    for (const auto outcome : {lit, veto, expired, ready, stalled, slow_close, stale, lost_scope, pause_off, resume_off, no_worker}) {
        struct AsyncSaver final : CustomBench {
            MediaDeadline received{};
            bool closing = false;
            std::chrono::milliseconds close_delay{};
            void close_system_saver(std::span<const std::string> selected) override {
                CustomBench::close_system_saver(selected);
                media_now += close_delay;
            }
            bool media_close_pending() const noexcept override { return closing; }
            mutable unsigned probes = 0;
            bool saver_running() const override {
                ++probes;
                return CustomBench::saver_running();
            }
            void media_return_confirmed(MediaDeadline cutoff) noexcept override {
                CustomBench::media_return_confirmed(cutoff);
                received = cutoff;
                events += 'R';
            }
        } os;
        FakeCamera probe;
        auto cfg = camera_config(true, true);
        cfg.away_action = AwayAction::system_screensaver;
        const bool dark = outcome != lit && outcome != veto && outcome != expired;
        cfg.pause_media_on_idle = outcome != pause_off;
        cfg.media_resume_on_return = cfg.pause_media_on_idle && outcome != resume_off;
        os.resume_supported = true;
        cfg.stale_ms = 900;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk", &probe);
        departure(desk, 0);
        desk.observe(1100, {});
        check(probe.open && os.resume_arms == unsigned(cfg.media_resume_on_return) &&
              os.media_calls == unsigned(cfg.pause_media_on_idle) && !os.media_saver_calls && os.events.empty());
        probe.result = CameraResult::clear;
        desk.tick(1300);
        check(os.events == "A");
        if (dark) {
            os.closing = outcome != no_worker;
            if (outcome == slow_close) os.close_delay = std::chrono::milliseconds(620);
            desk.session_display(SessionDisplay::off);
        }
        const auto probes = os.probes;
        for (Millis t : {1500, 2000, 2500, 3000, 3500, 4000}) {
            desk.observe(t, {});
            desk.tick(t + 10);
        }
        check(os.probes == probes);
        desk.observe(4200, occupied());
        check(os.probes > probes);
        const auto original = os.media_now + std::chrono::milliseconds(900);
        desk.observe(4300, occupied());
        check(probe.open && os.confirmed_returns == 0);
        desk.observe(4500, occupied());
        check(os.confirmed_returns == 0);
        os.media_now += std::chrono::milliseconds(outcome == expired ? 900 : 280);
        probe.result = outcome == veto ? CameraResult::clear : CameraResult::person;
        desk.tick(4580);
        if (outcome == pause_off || outcome == resume_off) {
            check(os.events == "AWC" && !os.confirmed_returns);
        } else if (outcome == no_worker) {
            check(os.events == "ACRW" && os.confirmed_returns == 1 && os.received == original);
        } else if (outcome == ready) {
            check(os.events == "ACR");
            desk.observe(4585, occupied());
            os.closing = false;
            desk.tick(4590);
            check(os.events == "ACR"); // a tick cannot spend the deferred wake
            desk.observe(4600, occupied());
            check(os.events == "ACRW" && os.confirmed_returns == 1 && os.received == original);
        } else if (dark) {
            // The original Return lease expires while later radar reports are
            // still fresh. Only a current report may spend the verified wake.
            const std::string before = outcome == slow_close ? "AC" : "ACR";
            check(os.events == before);
            if (outcome != slow_close && outcome != stale) desk.observe(4900, occupied());
            const auto cancels = os.media_cancels;
            os.media_now = original;
            desk.tick(outcome == stale ? 5400 : 5200);
            check(os.events == before);
            if (outcome == lost_scope) os.local = false;
            desk.observe(outcome == stale ? 5410 : 5210, occupied());
            const bool wake = outcome != stale && outcome != lost_scope;
            check(os.events == (wake ? before + "W" : before));
            check(os.confirmed_returns == unsigned(outcome != slow_close));
            if (outcome != slow_close) check(os.media_cancels == cancels + 1 && os.received == original);
            if (wake) {
                desk.observe(5320, occupied());
                check(os.events == before + "W");
            }
        } else {
            desk.observe(4600, occupied());
            if (outcome == lit) check(os.events == "ACR" && os.confirmed_returns == 1 && os.received == original);
            else check(os.confirmed_returns == 0);
        }
    }
    // 0 valid; gated by opt-in, Pause, explicit (not toggle), platform,
    // then revoke on lock and config reload even when still physically away.
    for (int change = 0; change != 7; ++change) {
        CustomBench os;
        os.resume_supported = change != 4;
        auto cfg = custom_config();
        cfg.away_action = AwayAction::os_idle;
        cfg.pause_media_on_idle = change != 2;
        cfg.media_resume_on_return = change != 1;
        cfg.media_pause_toggle = change == 3;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        const bool armed = change == 0 || change >= 5;
        check(os.resume_arms == static_cast<unsigned>(armed));
        // Unsupported adapters still Pause on Away, without acquiring a Return receipt.
        if (change == 4) check(os.media_calls == 1 && os.media_toggles == 0);
        if (change == 5) {
            desk.session_locked(1130, true);
            desk.session_locked(1135, false);
            check(os.media_cancels == 1);
        } else if (change == 6) {
            desk.controls(1130, cfg);
            check(os.media_cancels == 1);
        }
        desk.observe(1150, occupied());
        check(os.confirmed_returns == 0);
        desk.observe(1350, occupied());
        desk.observe(1550, occupied());
        desk.observe(1700, occupied());
        check(os.confirmed_returns == static_cast<unsigned>(change == 0));
        if (change == 0) check(os.tentative_returns > 0);
        if (change == 4) check(os.media_calls == 1 && os.tentative_returns == 0);
    }
}

void media_confirmed_round_trip_keeps_other_sessions_untouched() {
    using namespace std::chrono_literals;
    using StateOfPlayer = MediaResumeReceipt::State;
    struct Bench final : CustomBench {
        struct Player {
            StateOfPlayer state;
            bool controllable;
            std::optional<MediaResumeReceipt> receipt;
            unsigned pauses = 0, plays = 0;
        };
        std::array<Player, 3> players{{
            {StateOfPlayer::playing, true, std::nullopt},
            {StateOfPlayer::paused, true, std::nullopt},
            {StateOfPlayer::playing, false, std::nullopt}
        }};
        void pause_players(bool retain, MediaDeadline cutoff) noexcept {
            for (auto& p : players) {
                if (!p.controllable || p.state != StateOfPlayer::playing) continue;
                ++p.pauses;
                p.state = StateOfPlayer::paused;
                if (retain) {
                    p.receipt.emplace(cutoff + 30s);
                    check(p.receipt->seal(true, true, media_now));
                }
            }
        }
        void pause_current_media(bool toggle, MediaDeadline cutoff) noexcept override {
            check(!toggle);
            pause_players(false, cutoff);
        }
        void pause_media_with_resume(MediaDeadline cutoff, bool accepted_saver) noexcept override {
            check(!accepted_saver);
            pause_players(true, cutoff);
        }
        void media_return_confirmed(MediaDeadline cutoff) noexcept override {
            for (auto& p : players) {
                if (!p.receipt || !p.receipt->confirmed_return(media_now, cutoff)) continue;
                if (p.receipt->consume(p.controllable, p.state, true, media_now)) {
                    ++p.plays;
                    p.state = StateOfPlayer::playing;
                }
            }
        }
        void cancel_media_pause() noexcept override {
            for (auto& p : players) if (p.receipt) p.receipt->revoke();
        }
    };
    for (bool opted_in : {false, true}) {
        for (bool resume_supported : {false, true}) {
            auto cfg = custom_config();
            cfg.away_action = AwayAction::os_idle;
            cfg.pause_media_on_idle = opted_in;
            cfg.media_resume_on_return = true;
            Bench os;
            os.resume_supported = resume_supported;
            const auto start = os.media_clock();
            DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
            const auto report = [&](Millis t, bool person) {
                os.media_now = start + std::chrono::milliseconds(t);
                desk.observe(t, person ? occupied() : Sample{});
            };
            for (Millis t : {0, 500, 1000, 1200}) report(t, false);
            check(os.players[0].pauses == 0); // empty boot is not a departure
            for (Millis t : {1300, 1500, 1700}) report(t, true);
            for (Millis t : {1800, 2300, 2799}) report(t, false);
            check(os.players[0].pauses == 0);
            report(2800, false);
            report(2850, false);
            check(os.players[0].pauses == static_cast<unsigned>(opted_in));
            report(2900, true);
            check(os.players[0].plays == 0); // provisional return cannot resume
            for (Millis t : {3000, 3100, 3200, 3300, 3400}) report(t, true);
            check(os.players[0].plays == static_cast<unsigned>(opted_in && resume_supported));
            check(os.players[1].state == StateOfPlayer::paused && !os.players[1].pauses && !os.players[1].plays);
            check(os.players[2].state == StateOfPlayer::playing && !os.players[2].pauses && !os.players[2].plays);
            check(os.events.empty()); // media control is independent from display actions.
        }
    }
}

void media_pause_requires_fresh_local_unlocked_scope() {
    for (unsigned change = 0; change < 5; ++change) {
        std::string current = "c1";
        bool authorized = true;
        bool unlocked = true;
        unsigned locker_reads = 0;
        if (change == 0) current = "c2"; // Active seat changed during player discovery.
        if (change == 1) unlocked = false; // Locked or the locker reply was unknown.
        const auto allowed = media_session_dispatch_permitted("c1", [&] { return current; }, [&] {
            ++locker_reads;
            if (change == 2) current = "c2"; // Switched while the locker probe was outstanding.
            if (change == 3) authorized = false; // Canceled after the locker received the query.
            return unlocked;
        }, [&] { return authorized; });
        check(allowed == (change == 4));
        check(locker_reads == (change == 0 ? 0u : 1u));
    }
}

void media_pause_epoch_is_revocable() {
#if defined(_WIN32) || defined(__linux__)
    for (const bool toggle : {false, true}) {
        MediaPauseWorker worker;
        check(!media_entered.try_acquire());
        worker.request(toggle, MediaClock::now() + std::chrono::seconds(1));
        check(media_entered.try_acquire_for(std::chrono::seconds(2)));
        worker.request(toggle, MediaClock::now() + std::chrono::seconds(1)); // One worker while discovery is blocked.
        worker.cancel();
        media_release.release();
        check(media_exited.try_acquire_for(std::chrono::seconds(2)));
        check(!media_entered.try_acquire() && media_dispatched.load() == 0);
    }
    {
        MediaPauseWorker worker;
        const auto cutoff = MediaClock::now() + std::chrono::milliseconds(100);
        worker.request(false, cutoff);
        check(media_entered.try_acquire_for(std::chrono::seconds(2)));
        std::this_thread::sleep_until(cutoff);
        media_release.release();
        check(media_exited.try_acquire_for(std::chrono::seconds(2)) && media_dispatched.load() == 0);
    }
#endif
    for (unsigned reason = 0; reason < 5; ++reason) {
        auto cfg = custom_config();
        cfg.away_action = AwayAction::sleep;
        cfg.pause_media_on_idle = true;
        CustomBench os;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        check(os.media_calls == 1 && os.media_cancels == 0);
        switch (reason) {
        case 0: desk.observe(1200, occupied()); break;
        case 1: desk.pause(1200, true); break;
        case 2: desk.session_locked(1200, true); break;
        case 3: cfg.pause_media_on_idle = false; desk.controls(1200, cfg); break;
        case 4: desk.reset(1200, Reason::display_changed); break;
        }
        check(os.media_calls == 1 && os.media_cancels == 1);
    }
    for (unsigned change = 0; change < 4; ++change) {
        auto cfg = custom_config();
        cfg.animation = Animation::ease;
        cfg.fade_ms = 300;
        cfg.pause_media_on_idle = change != 0;
        CustomBench os;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        check(desk.software_shading() && os.media_calls == (change == 0 ? 0u : 1u));
        if (change == 0 || change == 1) cfg.pause_media_on_idle = !cfg.pause_media_on_idle;
        if (change == 2) cfg.media_pause_toggle = true;
        if (change != 3) desk.controls(1150, cfg);
        desk.tick(1500);
        check(os.media_calls == (change == 0 ? 0u : 1u));
    }
}

// Natural timeout on Windows, 2026-12-30. Replay the observed decision edges
// and gaps, with neutral samples between them. The session only reported On.
// The camera outcome on Return is a controlled input: the old code
// never reached it. There is no claim of a physical panel acknowledgement.
void qualified_return_after_system_saver_exit() {
    enum class Path { normal, input, locked, partial, veto, invalidated, lost, early, secure, unbound, acknowledged, expired };
    using enum Path;
    for (const auto path : {normal, input, locked, partial, veto, invalidated, lost, early, secure, unbound, acknowledged, expired}) {
        CustomBench os;
        os.layered_saver = true;
        os.active = {"desk", "panel"};
        FakeCamera camera;
        auto cfg = camera_config(true, true);
        cfg.away_action = AwayAction::system_screensaver;
        cfg.absence_ms = 10000;
        cfg.return_ms = 80;
        cfg.stale_ms = 900;
        if (path == unbound) cfg.wake_route_port.clear();
        DisplayFleet fleet(cfg, os, {{"panel", {}, {}}},
            [](const char*) { return std::make_unique<MockDisplay>(); }, false, nullptr, &os, "desk", &camera);
        SessionPowerEvents session;
        session.observe(1);
        fleet.session_power_events(session, true);
        fleet.observe(138362690, occupied());
        for (Millis t = 138362796; t < 138372796; t += 100) fleet.observe(t, {});
        fleet.observe(138372859, {});
        check(camera.open);
        for (Millis t = 138372959; t < 138374659; t += 100) fleet.observe(t, {});
        fleet.tick(138374672);
        check(os.events == "A" && camera.starts == 1);
        for (Millis t = 138374796; t <= 138428796; t += 100) fleet.observe(t, {});
        fleet.tick(138430031); // actual 1,235 ms gap exceeds the 900 ms radar lease
        check(fleet.presence().state() == State::unknown && os.saver);
        os.saver = false; // the OS saver has exited without any Off or sampled user input
        if (path == early) {
            for (Millis t = 138430093; t < 138431093; t += 100) fleet.observe(t, occupied());
            check(os.events == "A" && camera.starts == 1);
            continue;
        }
        for (Millis t = 138430093; t <= 138458593; t += 100) fleet.observe(t, {});
        check(fleet.presence().state() == State::away);
        if (path == invalidated) fleet.controls(138458620, cfg);
        if (path == partial) os.active.pop_back();
        if (path == locked) fleet.session_locked(138458620, true);
        if (path == input) os.input_changed = true;
        if (path == secure) os.secure = true;
        if (path == acknowledged) fleet.display_woke();
        if (path == expired) os.checked_at = 138459696; // at the radar cutoff
        fleet.observe(138458703, occupied());
        check(os.events == "A");
        fleet.observe(138458796, occupied());
        if (path == normal || path == veto || path == lost) {
            check(camera.open && camera.starts == 2 && os.events == "A");
            if (path == lost) os.clone = true;
            camera.result = path == veto ? CameraResult::clear : CameraResult::person;
        }
        if (path == partial) os.active.push_back("panel"); // scope recovery cannot replay it
        fleet.observe(138458906, occupied());
        if (path == lost) os.clone = false;
        fleet.observe(138459000, {});
        for (Millis t = 138459203; t < 138465203; t += 100) fleet.observe(t, occupied());
        check(os.events == (path == normal ? "AW" : "A"));
        if (path == normal) {
            check(fleet.last_wake_basis() == SessionDisplay::on);
            check(fleet.wake_status(SessionDisplay::on)[6] == 3); // inferred accepted
            fleet.session_display(SessionDisplay::off);
            fleet.observe(138465300, occupied());
            fleet.observe(138465410, occupied());
            check(os.events == "AW"); // late Off cannot replay this return
        }
    }
}

// Windows may leave the last power report at On after the saver exits.
// An uninterrupted radar stream must not need a stale frame to observe it.
void continuous_saver_departures() {
    enum class Exit { observed, late_start, never_ran, veto, input, topology, actual_off };
    using enum Exit;
    for (auto outcome : {observed, late_start, never_ran, veto, input, topology, actual_off}) {
        struct Witness final : CustomBench {
            mutable unsigned samples = 0;
            bool saver_running() const override { ++samples; return saver; }
        } os;
        os.layered_saver = os.resume_supported = true;
        os.active = {"desk", "panel"};
        FakeCamera camera;
        auto cfg = camera_config(true, true);
        cfg.away_action = AwayAction::system_screensaver;
        cfg.pause_media_on_idle = cfg.media_resume_on_return = true;
        cfg.absence_ms = 10000;
        cfg.return_ms = 80;
        cfg.stale_ms = 900;
        DisplayFleet fleet(cfg, os, {{"panel", {}, {}}},
            [](const char*) { return std::make_unique<MockDisplay>(); }, false, nullptr, &os, "desk", &camera);
        fleet.session_display(SessionDisplay::on);
        // Keep the same owner and no intervening input across both returns.
        for (Millis t = 0; t < 200000; t += 100) {
            const auto offset = t % 100000;
            const bool second = t >= 100000;
            if (offset == 0) camera.result.reset();
            if (offset == 60000) {
                os.saver = false;
                if (!second || outcome == actual_off) fleet.session_display(SessionDisplay::off);
                else if (outcome == input) os.input_changed = true;
                else if (outcome == topology) {
                    fleet.session_display(SessionDisplay::unknown);
                    fleet.session_display(SessionDisplay::on);
                }
            }
            if (offset == 80000)
                camera.result = second && outcome == veto ? CameraResult::clear : CameraResult::person;
            if (offset == 82000) fleet.session_display(SessionDisplay::on);
            fleet.observe(t, offset < 1000 || offset >= 80000 ? occupied() : Sample{});
            if (offset == 13000) {
                check(os.saver && os.events == (second ? "AWA" : "A"));
                if (second) {
                    auto state = fleet.wake_status(SessionDisplay::on);
                    check(state[3] && !state[5]);
                    if (outcome == late_start || outcome == never_ran) os.saver = false;
                }
                os.samples = 0;
            }
            if (second && offset == 13300 && outcome == late_start) os.saver = true;
            if (offset == 79700) check(os.samples == 0);
        }
        const bool eligible = outcome == observed || outcome == late_start || outcome == never_ran ||
                              outcome == actual_off;
        check(os.events == (eligible ? "AWAW" : "AWA"));
        check(os.resume_arms == 2 && os.confirmed_returns == (outcome == veto ? 1u : 2u));
        fleet.session_display(SessionDisplay::off);
        if (eligible) {
            fleet.observe(200000, occupied());
            fleet.observe(200100, occupied());
            check(os.events == "AWAW"); // no third wake on late Off
        }
    }
}

void layered_saver_return() {
    auto cfg = custom_config();
    cfg.away_action = AwayAction::system_screensaver;
    // The saver closes while the last Windows observation is still On.
    // A failed inferred wake cannot consume the later independent Off.
    for (const unsigned path : {0u, 1u, 2u, 3u}) {
        CustomBench os;
        os.layered_saver = true;
        os.accepted = path == 1;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        SessionPowerEvents batch;
        batch.observe(1);
        desk.session_power_events(batch, true);
        departure(desk, 0);
        desk.observe(1100, {});
        check(os.events == "A");
        desk.observe(1200, occupied());
        desk.observe(1300, occupied());
        desk.observe(1400, occupied());
        check(os.events == "ACW" && !os.saver);
        os.accepted = true;
        desk.observe(1500, occupied());
        desk.tick(1600);
        check(os.events == "ACW"); // no repeat on continued Present
        batch.observe(0);
        desk.session_power_events(batch, true);
        desk.tick(1700);
        check(os.events == "ACW"); // cached presence never qualifies
        if (path == 2) os.clone = true;
        if (path == 3) desk.reset(1740, Reason::disconnected);
        else {
            desk.observe(1800, occupied());
            desk.observe(1800 + cfg.return_ms - 1, occupied());
            check(os.events == "ACW");
            desk.observe(1800 + cfg.return_ms, occupied());
        }
        desk.tick(2100);
        check(os.events == (path == 0 ? "ACWW" : "ACW"));
        if (path == 0) {
            check(desk.last_wake_basis() == SessionDisplay::off);
            batch.observe(0);
            desk.session_power_events(batch, true);
            desk.observe(2200, occupied());
            desk.observe(2400, occupied());
            check(os.events == "ACWW"); // no repeat for the same Off
        }
    }
    // The original saver ran before Windows' Off notification was delivered.
    for (const bool secure : {false, true}) {
        CustomBench os;
        os.layered_saver = true;
        os.secure = secure;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        desk.session_display(SessionDisplay::on);
        departure(desk, 0);
        os.saver = true; // independently started, not owned by PresSense
        desk.observe(1100, {});
        for (Millis now = 1200; now < 1800; now += 100) desk.observe(now, occupied());
        check(os.events == (secure ? "" : "CW"));
    }
    // Known Off wake is independent: a secure saver must never cause it
    // to fail or receive a close, even when the configured action was OS idle.
    cfg.away_action = AwayAction::os_idle;
    {
        CustomBench os;
        os.layered_saver = true;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        os.saver = true;
        desk.observe(1200, occupied());
        desk.observe(1300, occupied());
        const auto due = 1300 + cfg.return_ms;
        desk.observe(due - 1, occupied());
        check(os.events.empty()); // qualifying return is not enough before the saver delay
        desk.observe(due, occupied());
        for (Millis now = 1500; now < 1800; now += 100) desk.observe(now, occupied());
        check(os.events == "CW");
        desk.session_display(SessionDisplay::off); // delayed notification, same return
        for (Millis now = 1800; now < 2400; now += 100) desk.observe(now, occupied());
        check(os.events == "CW");
    }
    {
        CustomBench os;
        os.layered_saver = true;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        os.saver = true;
        desk.observe(1200, occupied());
        desk.observe(1300, occupied()); // first provisional saver return
        desk.observe(1301, {}); // fresh quiet invalidates it
        desk.observe(1302, occupied());
        const auto due = 1302 + cfg.return_ms;
        desk.observe(due - 1, occupied());
        check(os.events.empty());
        desk.observe(due, occupied());
        check(os.events == "CW");
    }
    for (const bool secure : {false, true}) {
        CustomBench os;
        os.layered_saver = true;
        os.secure = secure;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        desk.observe(1100, {});
        os.saver = true;
        desk.session_display(SessionDisplay::off);
        for (Millis now = 1200; now < 1800; now += 100) desk.observe(now, occupied());
        check(os.events == (secure ? "W" : "WC"));
    }
}

void system_saver_transitions() {
    // A Windows profile can be opened on a host with no native saver.
    // Retain the radar lifecycle without predicting or opening a camera for
    // an action that this platform can never perform.
    {
        ScreenPower no_saver;
        MockDisplay panel;
        FakeCamera camera;
        auto imported = camera_config(true, true);
        imported.away_action = AwayAction::system_screensaver;
        DisplayFleet desk(imported, panel, {}, {}, false, nullptr, &no_saver, "desk", &camera);
        departure(desk, 0);
        const auto plan = desk.notification_plan(1099);
        desk.observe(1100, {});
        check(desk.presence().state() == State::away && camera.starts == 0);
        check(!plan[3] && !plan[4]);
        desk.observe(1200, occupied());
        desk.observe(1500, occupied());
        check(desk.presence().state() == State::present && camera.starts == 0);
        check(no_saver.sleeps == 0 && no_saver.wakes == 0);
    }
    auto cfg = custom_config();
    cfg.away_action = AwayAction::system_screensaver;
    {
        auto with_camera = custom_config(true, false);
        with_camera.away_action = AwayAction::system_screensaver;
        CustomBench os;
        FakeCamera camera;
        DisplayFleet desk(with_camera, os, {}, {}, false, nullptr, &os, "desk", &camera);
        departure(desk, 0);
        const auto pending = desk.notification_plan(1099);
        check(pending[3] == 1100 && pending[4] == pending[3] && camera.starts == 0);
        desk.observe(1100, {});
        check(camera.starts == 1 && !desk.notification_plan(1100)[3] && !desk.notification_plan(1100)[4]);
    }
    {
        CustomBench os;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        os.saver = true;
        desk.observe(1099, {});
        check(!desk.notification_plan(1099)[4]);
    }
    {
        CustomBench os;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        desk.session_display(SessionDisplay::on);
        for (Millis now = 0; now < 3000; now += 100) desk.observe(now, occupied());
        check(os.scope_checks == 0 && os.events.empty());
        os.saver = true;
        desk.observe(3000, occupied());
        check(os.scope_checks == 0 && os.events.empty());
        desk.observe(3200, occupied());
        check(os.scope_checks != 0 && os.events == "C");
    }
    for (const bool external : {false, true}) {
        CustomBench os;

        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        departure(desk, 0);
        check(desk.notification_plan(1099)[4] == 1100);
        os.clone = true;
        check(!desk.notification_plan(1099)[4]);
        os.clone = false;
        os.saver = external;
        desk.observe(1100, {});
        check(os.events == (external ? "" : "A"));
        desk.observe(1200, occupied());
        desk.observe(1300, occupied());
        desk.observe(1400, occupied());
        check(os.events == (external ? "C" : "AC"));
    }
    {
        CustomBench os;
        os.saver = true;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        desk.observe(0, occupied());
        desk.tick(100);
        check(os.events.empty());
        desk.observe(110, {});
        desk.observe(120, occupied());
        desk.pause(130, true);
        desk.pause(140, false);
        desk.observe(150, occupied());
        desk.observe(160, occupied());
        check(os.events.empty());
        desk.observe(350, occupied());
        check(os.events == "C");
    }
    for (int configuration = 0; configuration < 3; ++configuration) {
        CustomBench os;
        LockCallback lock;
        auto initial = cfg;
        if (configuration != 0) initial.away_action = AwayAction::software_shade;
        cfg.power.lock_ms = 100;
        initial.power = cfg.power;
        PresenceActions actions(initial.power, lock);
        DisplayFleet desk(initial, os, {}, {}, false, &actions, &os, "desk");
        if (configuration == 1) desk.controls(0, cfg);
        if (configuration == 2) desk.reconfigure(0, cfg, false);
        departure(desk, 0);
        desk.observe(1100, {});
        check(actions.deadline() == 1200 && os.events == "A");
        desk.tick(1200);
        check(lock.attempts == 1);
    }
    for (const bool locked : {false, true}) {
        CustomBench os;
        os.saver = true;
        DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
        desk.session_locked(0, locked);
        desk.session_display(SessionDisplay::off);
        desk.observe(10, occupied());
        desk.observe(100, occupied());
        desk.observe(200, occupied());
        check(os.events == (locked ? "W" : "WC"));
    }
    CustomBench os;
    os.saver = true;
    os.active = {"desk", "other"};
    DisplayFleet desk(cfg, os, {}, {}, false, nullptr, &os, "desk");
    desk.observe(0, occupied());
    desk.observe(100, occupied());
    check(os.events.empty());
}

void custom_sequences() {
    for (unsigned seed = 1; seed <= 50; ++seed) {
        unsigned bits = seed;
        const auto draw = [&] { bits = bits * 1664525u + 1013904223u; return bits >> 16; };
        CustomBench os;
        FakeCamera camera;
        auto c = custom_config(false, true);
        DisplayFleet desk(c, os, {}, {}, false, nullptr, &os, "desk", &camera);
        for (unsigned epoch = 0; epoch < 5; ++epoch) {
            const Millis t = epoch * 30000;
            const auto power = static_cast<SessionDisplay>(draw() % 4);
            const unsigned interrupt = draw() % 9;
            const unsigned result = draw() % 3;
            const unsigned offset = draw() % 3;
            os.accepted = draw() % 2 != 0;
            const bool clone_after_start = draw() % 5 == 0;
            os.clone = false;
            os.events.clear();
            desk.pause(t, false);
            desk.session_display(SessionDisplay::on);
            departure(desk, t);
            desk.observe(t + 1100, {});
            desk.session_display(power);
            desk.observe(t + 1200, occupied());
            desk.observe(t + 1279 + offset, occupied());
            if (offset == 0) {
                check(!camera.open && os.events == "+");
                desk.observe(t + 1280, occupied());
            }
            check(camera.open && os.events == "+");
            const auto previous = camera.starts;
            os.clone = clone_after_start; // Exercise loss of scope during a pending check.
            const auto when = t + 1300;
            switch (interrupt) {
            case 0: desk.pause(when, true); break;
            case 1: desk.reset(when, Reason::display_changed); break;
            case 2: desk.session_locked(when, true); desk.session_locked(when + 1, false); break;
            case 3: desk.reset(when, Reason::disconnected); break;
            case 4: desk.observe(when, {}); break;
            case 5: desk.escape_software_shade(when); break;
            default: break;
            }
            // A late result cannot cross a link, camera or topology epoch.
            if (camera.open) camera.result = result == 0 ? CameraResult::clear :
                result == 1 ? CameraResult::person : CameraResult::denied;
            desk.tick(when + 2);
            desk.tick(when + 3);
            const bool eligible = (interrupt == 5 || (interrupt >= 6 && result != 0)) &&
                !os.clone && (power == SessionDisplay::off || power == SessionDisplay::unknown);
            desk.reset(t + 4000, Reason::connected);
            if (os.events != (eligible ? "+-W" : "+-") || camera.open || previous != camera.starts) {
                std::cerr << "seed=" << seed << " epoch=" << epoch << " action=" << interrupt
                          << " result=" << result << " effects=" << os.events << '\n';
                check(false);
            }
        }
    }
}

void software_shade_dismiss_and_rearm() {
    auto config = camera_config(false, false);
    config.away_action = AwayAction::software_shade;
    config.shade_blank = true;
    MockDisplay display;
    ShadePower power;
    DisplayFleet agent(config, display, {}, {}, false, nullptr, &power, "desk");
    departure(agent, 0);
    agent.observe(1100, {});
    check(agent.software_shading());
    agent.dismiss_software_shade(1110);
    check(!agent.software_shading());
    agent.observe(1190, {});
    check(!agent.software_shading());
    agent.reset(1200, Reason::stale);
    agent.observe(1300, {});
    check(!agent.software_shading());
    departure(agent, 2100);
    agent.observe(3200, {});
    check(agent.software_shading());
    agent.reset(3210, Reason::disconnected);
    check(!agent.software_shading());
    departure(agent, 4000);
    agent.observe(5100, {});
    check(agent.software_shading());
    for (Millis now = 5600; now <= 305100; now += 500) agent.observe(now, {});
    check(!agent.software_shading());
    agent.observe(305200, {});
    check(!agent.software_shading());
}

void camera_failure_follows_radar_and_stale_cancel() {
    auto config = camera_config(true, true);
    FakeCamera probe;
    MockDisplay desk;
    ScreenPower power;
    DisplayFleet fleet(config, desk, {}, {}, false, nullptr, &power, "desk", &probe);
    departure(fleet, 0);
    fleet.observe(1100, {});
    check(probe.open && power.sleeps == 0);
    probe.result = CameraResult::dark;
    fleet.tick(1130);
    check(!probe.open && power.sleeps == 1);
    // A previous failure puts the camera in backoff. Qualified return still wakes.
    fleet.observe(1200, occupied());
    fleet.observe(1280, occupied());
    check(!probe.open && power.wakes == 1);

    departure(fleet, 25000);
    fleet.observe(26100, {});
    check(probe.open && power.sleeps == 1);
    fleet.reset(26120, Reason::disconnected);
    check(!probe.open && power.sleeps == 1);
    fleet.tick(27000);
    check(power.sleeps == 1);
}

void camera_wake_cannot_trap() {
    auto config = camera_config(false, true);
    FakeCamera probe;
    MockDisplay desk;
    ScreenPower power;
    std::optional<CameraResult> last;
    DisplayFleet fleet(config, desk, {}, {}, false, nullptr, &power, "desk", &probe,
        [&](Millis, CameraPhase phase, CameraResult result, Millis) {
            check(phase == CameraPhase::wake);
            last = result;
        });
    departure(fleet, 0);
    fleet.observe(1100, {});
    check(power.sleeps == 1 && !probe.starts);
    fleet.observe(1200, occupied());
    check(!probe.open && !power.wakes);
    fleet.observe(1280, occupied());
    check(probe.open && probe.level == 39);
    probe.result = CameraResult::person;
    fleet.tick(1300);
    check(last == CameraResult::person && power.wakes == 1 && !probe.open && probe.starts == 1);

    departure(fleet, 4800);
    fleet.observe(5900, {});
    fleet.observe(6000, occupied());
    fleet.observe(6080, occupied());
    check(probe.open && power.sleeps == 2);
    probe.result = CameraResult::denied;
    fleet.tick(6120);
    check(power.wakes == 2 && last == CameraResult::denied);

    departure(fleet, 28000);
    fleet.observe(29100, {});
    fleet.observe(29200, occupied());
    fleet.observe(29280, occupied());
    check(probe.open);
    fleet.manual_pause(29300, true);
    check(fleet.paused() && !probe.open && power.wakes == 2 && !fleet.deadline());
    fleet.observe(29400, occupied());
    fleet.tick(31000);
    check(power.wakes == 2);
    fleet.manual_pause(31001, false);
    check(fleet.presence().state() == State::unknown && power.wakes == 2);

    departure(fleet, 32000);
    fleet.observe(33100, {});
    fleet.observe(33200, occupied());
    fleet.observe(33280, occupied());
    check(probe.open);
    fleet.display_woke(); // Ordinary keyboard/user wake cancels a pending confirmation.
    check(!probe.open);
    fleet.tick(35090);
    check(power.wakes == 2);
}

struct BinarySource {
    static constexpr SourceCapabilities capabilities() { return {"fake-binary", false, false, false}; }
    void reset() {}
};

class IdleBackend final : public ActionBackend {
public:
    bool set(IdleRequest action, bool enabled) override {
        if (action == IdleRequest::display) display = enabled;
        if (action == IdleRequest::system) system = enabled;
        return true;
    }
    bool supports_lock() const override { return false; }
    bool lock_session() override { return false; }

    bool display = false;
    bool system = false;
};

void camera_clear_vetoes_repeated_source_presence() {
    auto config = camera_config(false, true);
    config.power = {true, true, 0};
    FakeCamera camera;
    MockDisplay desk;
    ScreenPower power;
    IdleBackend idle;
    PresenceActions actions(config.power, idle);
    DisplayFleet fleet(config, desk, {}, {}, false, &actions, &power, "desk", &camera);
    SensorSession<DisplayFleet, BinarySource> source(fleet);
    check(source.capabilities().adapter == "fake-binary" && !source.capabilities().gate_energy);
    const auto generation = source.connect(0, "desk-sensor");
    check(source.device_identity() == "desk-sensor");
    const auto send = [&](Millis now, Occupancy occupancy) {
        PresenceReading reading;
        reading.occupancy = occupancy;
        check(source.accept(generation, now, reading));
    };
    send(0, Occupancy::present);
    check(!fleet.presence().gate() && idle.display && idle.system);
    send(100, Occupancy::absent);
    send(1100, Occupancy::absent);
    check(power.sleeps == 1 && !idle.display && !idle.system);
    send(1200, Occupancy::present);
    send(1280, Occupancy::present);
    check(camera.open && !idle.display && idle.system);
    camera.result = CameraResult::clear;
    fleet.tick(1300);
    check(!camera.open && !power.wakes);
    for (Millis now = 1900; now <= 11900; now += 1000) {
        send(now, Occupancy::present);
        check(!power.wakes && !idle.display && camera.starts == 1);
    }
    send(12100, Occupancy::absent);
    send(12200, Occupancy::present); // A single dropped report cannot clear the veto.
    check(!power.wakes && camera.starts == 1);
    send(12500, Occupancy::absent);
    send(13500, Occupancy::absent);
    send(13600, Occupancy::present);
    send(13680, Occupancy::present);
    check(camera.open && camera.starts == 2 && !power.wakes);
    camera.result = CameraResult::clear;
    fleet.tick(13720);
    check(!power.wakes && !idle.display);
    fleet.display_woke(); // The OS already lit the display on ordinary input.
    fleet.tick(13800);
    check(!power.wakes && idle.display);

    send(14000, Occupancy::absent);
    send(15000, Occupancy::absent);
    check(power.sleeps == 2);
    send(15100, Occupancy::unknown);
    check(power.wakes == 1 && !idle.display && !idle.system);
    source.disconnect(15200);
    check(source.device_identity().empty());
    PresenceReading late;
    late.occupancy = Occupancy::present;
    check(!source.accept(generation, 15201, late));
}

void borderline_camera_uses_current_candidate() {
    auto config = camera_config(true, true);
    config.motion = {20, 0, 20};
    config.still = {};
    config.hysteresis = 0;
    Sample near_away{};
    near_away.motion[0] = 19;
    Sample near_return{};
    near_return.motion[0] = 21;
    MockDisplay desk;
    ScreenPower power;
    FakeCamera camera;
    {
        DisplayFleet fleet(config, desk, {}, {}, false, nullptr, &power, "desk", &camera);
        fleet.observe(0, occupied());
        fleet.observe(100, near_away);
        fleet.observe(1100, near_away);
        check(camera.open && !power.sleeps);
        fleet.observe(2100, near_away);
        fleet.observe(2900, near_away);
        check(!camera.open && !power.sleeps && camera.starts == 1);
        fleet.observe(3000, near_away);
        check(camera.starts == 1 && !power.sleeps);
        fleet.observe(3100, {});
        check(power.sleeps == 1);
        fleet.observe(23100, {}); // stale + fresh empty input cannot imply return
        check(power.wakes == 0);
        fleet.observe(23920, occupied());
        fleet.observe(23999, occupied());
        check(power.wakes == 0);
        fleet.observe(24000, occupied());
        check(camera.open && !power.wakes);
        camera.result = CameraResult::person;
        fleet.tick(24010);
        check(power.wakes == 1);
        fleet.observe(25000, occupied());
        fleet.observe(26000, occupied());
        fleet.observe(27100, {});
        fleet.observe(28100, {});
        check(camera.open);
        camera.result = CameraResult::clear;
        fleet.tick(28110);
        check(power.sleeps == 2);
        for (Millis now = 29000; now <= 31000; now += 1000) fleet.observe(now, {});
        fleet.observe(31200, near_return);
        fleet.observe(31300, near_return);
        check(camera.open && power.wakes == 1);
        camera.result = CameraResult::uncertain;
        fleet.tick(31310);
        check(!camera.open && power.wakes == 1);
        fleet.observe(31400, occupied());
        check(power.wakes == 2);
        fleet.observe(52000, occupied());
        fleet.observe(52100, {});
        fleet.observe(53100, {});
        check(camera.open);
    }
    check(!camera.open);
}

void screensaver_resume_is_owned_by_windows() {
    check(saver_resume_guidance({true, true, true}, true) == "Windows owns sign-in after normal dismissal.");
    check(saver_resume_guidance({true, true, false}, false) == "Windows owns sign-in after normal dismissal.");
    check(saver_resume_guidance({true, true, false}, true) ==
          "Normal dismissal can return to the desktop while Windows stays unlocked.");
    check(saver_resume_guidance({true, std::nullopt, false}, true).starts_with("Screen saver state or policy unavailable."));
    check(saver_resume_guidance({false, false, false}, true) == "Windows screen saving is disabled.");
}

void frozen_gate_evidence_equality() {
    Config config;
    config.motion = {14};
    config.still = {};
    config.hysteresis = 1;
    Sample frame{};
    frame.motion[0] = 14;
    for (int report = 0; report < 24; ++report) check(strongest(config, frame, false).margin >= 0);
    frame.motion[0] = 13;
    check(strongest(config, frame, false).margin < 0);
    check(strongest(config, frame, true).margin >= 0);
    check(config.motion[0] == 14);
}

void camera_radar_evidence_matrix() {
    for (const auto phase : {CameraPhase::sleep, CameraPhase::wake}) {
        for (const auto verdict : {CameraResult::dark, CameraResult::uncertain, CameraResult::denied,
                                  CameraResult::busy, CameraResult::missing, CameraResult::timeout,
                                  CameraResult::unavailable, CameraResult::limited}) {
            check(camera_decision(phase, verdict, true) == CameraDecision::proceed);
            check(camera_decision(phase, verdict, false) == CameraDecision::hold);
        }
        for (const bool clear : {false, true}) {
            check(camera_decision(phase, CameraResult::person, clear) ==
                  (phase == CameraPhase::sleep ? CameraDecision::os_idle : CameraDecision::proceed));
            check(camera_decision(phase, CameraResult::clear, clear) ==
                  (phase == CameraPhase::wake ? CameraDecision::veto_wake : CameraDecision::proceed));
        }
    }
}

void camera_failures_and_independent_switches() {
    const std::string device_id(64, 'a');
    check(camera_sensitivity(device_id, "1") == 1u && camera_sensitivity(device_id, "100") == 100u);
    for (const auto invalid : {"", "0", "101", "65x", "4294967296"}) {
        check(!camera_sensitivity(device_id, invalid));
    }
    check(!camera_sensitivity(std::string(64, 'A'), "65"));
    FakeCamera probe;
    auto settings = camera_config(true, true).camera;
    std::vector<CameraResult> reports;
    CameraGate gate(&probe, [&](Millis, CameraPhase, CameraResult result, Millis) { reports.push_back(result); });
    check(gate.check(0, CameraPhase::sleep, settings) == CameraDecision::waiting);
    check(gate.check(1800, CameraPhase::sleep, settings) == CameraDecision::proceed);
    check(reports.back() == CameraResult::timeout && !probe.open);
    check(gate.check(2000, CameraPhase::wake, settings) == CameraDecision::proceed);
    check(reports.back() == CameraResult::limited && probe.starts == 1);
    for (auto result : {CameraResult::dark, CameraResult::busy, CameraResult::missing, CameraResult::uncertain}) {
        const auto now = 22000 * (reports.size() + 1);
        check(gate.check(now, CameraPhase::sleep, settings) == CameraDecision::waiting);
        probe.result = result;
        check(gate.check(now + 20, CameraPhase::sleep, settings) == CameraDecision::proceed);
        check(reports.back() == result && !probe.open);
    }
    settings.master = false;
    check(gate.check(200000, CameraPhase::sleep, settings) == CameraDecision::proceed);
    check(gate.check(200001, CameraPhase::wake, settings) == CameraDecision::proceed);
    check(settings.before_sleep && settings.before_wake);
    settings.master = true;
    check(gate.check(200010, CameraPhase::wake, settings) == CameraDecision::waiting);
    gate.cancel();
    check(!probe.open && !gate.deadline());
}

void verified_learned_fleet(const std::filesystem::path& fixtures) {
    using namespace pressense::calibrated;
    static constexpr std::array<std::uint8_t, classes> movers{30, 12, 2, 82};
    static constexpr std::array<std::uint8_t, classes> stills{68, 37, 2, 30};
    std::array<std::vector<Row>, classes> rows;
    for (std::size_t pose = 0; pose < classes; ++pose) {
        for (std::size_t i = 0; i < 16; ++i) {
            Energies energy{};
            energy[1] = static_cast<std::uint8_t>(movers[pose] + i % 3);
            energy[12] = static_cast<std::uint8_t>(stills[pose] + i % 3);
            rows[pose].push_back({8000 * pose + 400 * i, pose * 16 + i, 8, energy});
        }
    }
    const auto fitting = fit(Windows{rows[0], rows[1], rows[2], rows[3]});
    check(bool(fitting.model));
    const auto sample = [&](Pose pose) {
        Sample data;
        data.motion[1] = movers[index(pose)] + 1;
        data.still[3] = stills[index(pose)] + 1;
        return data;
    };
    struct Backend : DisplayPower {
        bool supports_sleep(std::span<const std::string> ids) const override {
            return scope && ids.size() == 1 && ids[0] == "desk";
        }
        bool supports_wake(std::span<const std::string> ids) const override { return supports_sleep(ids); }
        bool supports_software_shade() const override { return true; }
        bool supports_system_saver() const override { return saver_supported; }
        bool saver_running() const override { return saver; }
        bool request_system_saver_start(std::span<const std::string>) override { ++starts; return saver = true; }
        bool request_system_saver_start_for_idle(std::span<const std::string> selected, bool,
                                                  ReturnCheck* gate = nullptr) override {
            if (gate && ended_allowed)
                *gate = [this](auto ids, Millis) { return scope && !saver && supports_wake(ids); };
            return request_system_saver_start(selected);
        }
        ReturnCheck bind_return(std::span<const std::string> selected) const override {
            if (!ended_allowed || !supports_wake(selected)) return {};
            return [this](auto ids, Millis) { return !saver && supports_wake(ids); };
        }
        bool ended_allowed = false;
        bool request_system_saver_close(std::span<const std::string>) override {
            ++closes;
            if (close_accepts) saver = false;
            return close_accepts;
        }
        bool sleep_displays() override { ++sleeps; return true; }
        bool wake_displays() override { ++wakes; return wake_accepts; }
        void pause_current_media(bool toggle, MediaDeadline) noexcept override { ++media_calls; if (toggle) ++media_toggles; }
        void cancel_media_pause() noexcept override { ++media_cancels; }
        int media_calls = 0, media_toggles = 0, media_cancels = 0;
        int sleeps = 0, wakes = 0, starts = 0, closes = 0;
        bool scope = true, saver = false, saver_supported = true, wake_accepts = true, close_accepts = true;
    };
    const Timing timing{30, 20, 5, 100, 125};
    // One fleet, two real classifier cycles. Keep Windows reporting On
    // throughout, or deliver Off before/after the configured effect.
    enum class Notice { on_only, early_off, late_off };
    for (auto action : {AwayAction::os_idle, AwayAction::sleep, AwayAction::software_shade,
                        AwayAction::system_screensaver}) {
        for (bool learned : {false, true}) for (auto notice : {Notice::on_only, Notice::early_off, Notice::late_off}) {
            CustomBench power;
            power.layered_saver = true;
            auto cfg = camera_config(false, false);
            cfg.away_action = action;
            cfg.fade_ms = 0;
            cfg.shade_blank = true;
            cfg.wake_route_port = "COM9";
            if (learned)
                cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
            DisplayFleet fleet(cfg, power, {}, {}, false, nullptr, &power, "desk");
            SessionPowerEvents events;
            const auto power_event = [&](unsigned value) {
                events.observe(value);
                fleet.session_power_events(events, true);
                if (events.take_wake()) fleet.display_woke();
            };
            const auto frame = [&](Millis t, bool occupied_here) {
                if (learned) fleet.observe_verified(t, sample(occupied_here ? Pose::sit : Pose::away), 4);
                else fleet.observe(t, occupied_here ? occupied() : Sample{});
            };
            power_event(1);
            if (learned) check(fleet.bind_learned(0, 4));
            frame(1, true);
            frame(6, true);
            std::string expected;
            const auto verify = [&] {
                if (power.events != expected)
                    std::cerr << "mode=" << int(action) << " learned=" << learned << " notice=" << int(notice)
                              << " expected=" << expected << " observed=" << power.events << '\n';
                check(power.events == expected);
            };
            for (Millis start : {10, 2430}) {
                frame(start, false);
                if (notice == Notice::early_off) power_event(0);
                for (Millis t = start + 20; t <= start + 1500; t += 20) frame(t, false);
                if (notice == Notice::late_off) power_event(0);
                if (action == AwayAction::software_shade && (!learned || notice != Notice::early_off))
                    expected += "+-";
                if (notice != Notice::early_off && action == AwayAction::sleep) expected += 'S';
                if (notice != Notice::early_off && action == AwayAction::system_screensaver) expected += 'A';
                power.saver = false; // no active saver to close, including on OS idle
                for (Millis t = start + 1520; t <= start + 2000; t += 20) frame(t, true);
                expected += 'W';
                verify();
                // No input, new absence or new permission between these notices.
                power_event(1);
                power_event(0);
                for (Millis t = start + 2020; t <= start + 2400; t += 20) frame(t, true);
                power_event(1);
                verify();
            }
        }
    }
    // A recheck cannot turn a failed camera into a radar-only learned
    // dispatch. The original model, epoch, hold and ticket still apply.
    for (bool off : {false, true}) for (int test = 0; test < 4; ++test) {
        CustomBench os;
        os.layered_saver = true;
        os.accepted = test != 0;
        FakeCamera camera;
        auto cfg = camera_config(false, test != 0);
        cfg.away_action = AwayAction::os_idle;
        cfg.wake_route_port = "COM9";
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, os, {}, {}, false, nullptr, &os, "desk", &camera);
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 4));
        for (Millis t = 0; t < 12500; t += 20) {
            if (t == 1900 && off) fleet.session_display(SessionDisplay::off);
            if (t == 3000) os.accepted = true;
            if (camera.open) camera.result = camera.starts == 1 || test == 3 ? CameraResult::clear :
                test == 1 ? CameraResult::person : CameraResult::unavailable;
            fleet.observe_verified(t, sample(t >= 500 && t < 2000 ? Pose::away : Pose::sit), 4);
            if (t == 6800) check(os.events == (test == 0 ? "W" : "") && camera.starts == unsigned(test != 0));
        }
        std::cerr << "learned Off=" << off << " case=" << test << " calls=" << os.events << " starts=" << camera.starts << '\n';
        check(os.events == (test == 0 ? "WW" : test == 1 ? "W" : ""));
        check(camera.starts == (test == 0 ? 0u : 2u) && !camera.open);
        // Two negative reports shorter than the learned Away hold.
        for (Millis t = 12500; t < 13300; t += 20) {
            if (camera.open) camera.result = CameraResult::person;
            fleet.observe_verified(t, sample(t < 12540 ? Pose::away : Pose::sit), 4);
        }
        check(os.events == (test == 0 ? "WW" : "W"));
        check(camera.starts == (test == 0 ? 0u : test == 1 ? 2u : 3u) && !camera.open);
    }
    // A held Return on an ordinary desktop needs a new, eligible departure.
    enum class Scope { allowed, denied_away, partial, cloned, locked, stale, input, unsupported, topology, veto };
    for (bool learned : {false, true}) {
        for (auto test : {Scope::allowed, Scope::denied_away, Scope::partial, Scope::cloned, Scope::locked,
                          Scope::stale, Scope::input, Scope::unsupported, Scope::topology, Scope::veto}) {
            CustomBench os;
            os.layered_saver = test != Scope::unsupported;
            FakeCamera camera;
            auto cfg = camera_config(false, true);
            cfg.away_action = AwayAction::os_idle;
            cfg.wake_route_port = "COM9";
            if (learned)
                cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
            DisplayFleet fleet(cfg, os, {}, {}, false, nullptr, &os, "desk", &camera);
            fleet.session_display(SessionDisplay::on);
            if (learned) check(fleet.bind_learned(0, 4));
            const auto frame = [&](Millis t, bool here) {
                if (learned) fleet.observe_verified(t, sample(here ? Pose::sit : Pose::away), 4);
                else fleet.observe(t, here ? occupied() : Sample{});
            };
            for (Millis t = 0; t < 500; t += 10) frame(t, true);
            check(os.events.empty() && !camera.open); // steady Present
            if (test == Scope::denied_away) os.local = false;
            for (Millis t = 500; t < 2000; t += 10) frame(t, false);
            os.local = true;
            if (test == Scope::partial) os.active.push_back("additional");
            if (test == Scope::cloned) os.clone = true;
            if (test == Scope::locked) fleet.session_locked(2000, true);
            if (test == Scope::input) os.input_changed = true;
            if (test == Scope::topology) {
                fleet.session_display(SessionDisplay::unknown);
                fleet.session_display(SessionDisplay::on);
            }
            const Millis start = test == Scope::stale ? 4500 : 2010;
            frame(start, true);
            fleet.tick(start + 15);
            check(os.events.empty() && !camera.open); // no single report or timer
            for (Millis t = start + 20; t <= start + 400; t += 20) {
                if (camera.open) camera.result = test == Scope::veto ? CameraResult::clear : CameraResult::person;
                frame(t, true);
            }
            os.clone = false;
            os.active = {"desk"};
            for (Millis t = start + 420; t < start + 600; t += 20) frame(t, true);
            if (os.events != (test == Scope::allowed ? "W" : ""))
                std::cerr << "scope=" << int(test) << " learned=" << learned << " observed=" << os.events << '\n';
            check(os.events == (test == Scope::allowed ? "W" : ""));
            if (test == Scope::allowed || test == Scope::veto) check(camera.starts == 1);
            if (test == Scope::veto) {
                // The veto holds through the cooldown. A distinct,
                // qualified departure must earn its own camera decision.
                for (Millis t = start + 600; t < start + 4000; t += 20) frame(t, false);
                for (Millis t = start + 4000; t < start + 4300; t += 20) {
                    if (camera.open) camera.result = CameraResult::person;
                    frame(t, true);
                }
                check(camera.starts == 2 && os.events == "W");
            }
        }
    }
    for (const bool toggle : {false, true}) {
        Backend power;
        MockDisplay monitor;
        Config cfg;
        cfg.away_action = AwayAction::software_shade;
        cfg.fade_ms = 0;
        cfg.wake_route_port = "COM9";
        cfg.pause_media_on_idle = true;
        cfg.media_pause_toggle = toggle;
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, monitor, {}, {}, false, nullptr, &power, "desk");
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 2));
        fleet.observe_verified(1, sample(Pose::sit), 2);
        fleet.observe_verified(6, sample(Pose::sit), 2);
        fleet.observe_verified(10, sample(Pose::away), 2);
        fleet.observe_verified(40, sample(Pose::away), 2);
        check(fleet.software_shading() && power.media_calls == 1);

        fleet.session_locked(41, true);
        fleet.session_locked(42, false);
        check(!fleet.software_shading() && fleet.bind_learned(43, 3));
        fleet.observe_verified(44, sample(Pose::sit), 2); // retired epoch
        fleet.observe_verified(45, sample(Pose::away), 3);
        fleet.observe_verified(46, sample(Pose::lean), 3); // isolated occupied noise
        fleet.observe_verified(47, sample(Pose::away), 3);
        fleet.observe_verified(77, sample(Pose::away), 3);
        check(fleet.learned_mode() == LearnedController::Mode::synchronizing);
        check(!fleet.software_shading() && power.media_calls == 1);

        fleet.observe_verified(78, sample(Pose::lean), 3);
        fleet.observe_verified(83, sample(Pose::lean), 3);
        check(fleet.learned_mode() == LearnedController::Mode::active);
        fleet.observe_verified(102, sample(Pose::lean), 3); // posture + 19 < return hold
        fleet.observe_verified(103, sample(Pose::lean), 2); // stale epoch can't finish hold
        fleet.observe_verified(104, sample(Pose::away), 3);
        fleet.observe_verified(134, sample(Pose::away), 3);
        check(fleet.software_shading() && power.media_calls == 1);

        fleet.session_locked(135, true);
        fleet.session_locked(136, false);
        check(!fleet.software_shading() && fleet.bind_learned(137, 4));
        fleet.observe_verified(138, sample(Pose::lean), 4);
        fleet.observe_verified(143, sample(Pose::lean), 4);
        fleet.observe_verified(163, sample(Pose::lean), 4); // full configured return hold
        fleet.observe_verified(164, sample(Pose::away), 4);
        fleet.observe_verified(194, sample(Pose::away), 4);
        check(fleet.software_shading() && power.media_calls == 2);
        check(power.media_toggles == (toggle ? 2 : 0));
    }

    // Coverage succeeds while the learned classifier synchronizes, then
    // fails on its confirmed Away report. Display dispatch refuses, but
    // the same fresh, settled learned evidence still admits media once.
    {
        Backend power;
        MockDisplay monitor;
        Config cfg;
        cfg.away_action = AwayAction::software_shade;
        cfg.wake_route_port = "COM9";
        cfg.pause_media_on_idle = true;
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, monitor, {}, {}, false, nullptr, &power, "desk");
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 2));
        fleet.observe_verified(1, sample(Pose::sit), 2);
        fleet.observe_verified(6, sample(Pose::sit), 2);
        fleet.observe_verified(10, sample(Pose::away), 2);
        power.scope = false;
        fleet.observe_verified(40, sample(Pose::away), 2);
        check(!fleet.software_shading() && power.media_calls == 1);
        fleet.observe_verified(45, sample(Pose::away), 2);
        check(power.media_calls == 1);
        check(power.media_cancels == 0);
        fleet.invalidate_learned(); // No further report/tick before lease revocation.
        check(power.media_cancels == 1);
        fleet.invalidate_learned();
        check(power.media_cancels == 1);
    }
    {
        Backend power;
        MockDisplay monitor;
        Config cfg;
        cfg.away_action = AwayAction::os_idle;
        cfg.wake_route_port = "COM9";
        cfg.fade_ms = 0;
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, monitor, {}, {}, false, nullptr, &power, "desk");
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 2));
        fleet.observe_verified(1, sample(Pose::sit), 2);
        fleet.observe_verified(6, sample(Pose::sit), 2);
        const auto dark_return = [&](Millis start) {
            fleet.session_display(SessionDisplay::on);
            fleet.session_display(SessionDisplay::off);
            fleet.observe_verified(start, sample(Pose::sit), 2);
            fleet.observe_verified(start + 20, sample(Pose::sit), 2);
        };
        dark_return(8);
        check(power.wakes == 1);
        dark_return(29);
        check(power.wakes == 1);
        fleet.session_display(SessionDisplay::on);
        fleet.observe_verified(50, sample(Pose::away), 2);
        fleet.observe_verified(80, sample(Pose::away), 2);
        dark_return(81);
        check(power.wakes == 2);
    }
    // Neither a rejected scope nor an unknown power basis is a new
    // eligible departure, including when the learned dispatcher runs.
    for (const auto basis : {SessionDisplay::unknown, SessionDisplay::unsubscribed, SessionDisplay::on}) {
        Backend power;
        MockDisplay monitor;
        Config cfg;
        cfg.away_action = AwayAction::system_screensaver;
        cfg.wake_route_port = "COM9";
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, monitor, {}, {}, false, nullptr, &power, "desk");
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 4));
        const auto frame = [&](Millis t, Pose pose) { fleet.observe_verified(t, sample(pose), 4); };
        frame(1, Pose::sit); frame(6, Pose::sit);
        fleet.session_display(SessionDisplay::off);
        frame(8, Pose::sit); frame(28, Pose::sit);
        check(power.wakes == 1);
        fleet.session_display(basis);
        power.scope = basis != SessionDisplay::on;
        frame(50, Pose::away); frame(80, Pose::away);
        const auto status = fleet.wake_status(basis);
        check(status[5] && !status[3]);
        power.scope = true;
        power.saver = false;
        fleet.session_display(SessionDisplay::off);
        frame(90, Pose::sit); frame(110, Pose::sit); frame(135, Pose::sit);
        check(power.wakes == 1);
    }
    // A running saver requests Return routing, even while the classifier
    // can independently prove a new clear departure.
    {
        Backend power;
        MockDisplay monitor;
        Config cfg;
        cfg.away_action = AwayAction::system_screensaver;
        cfg.wake_route_port = "COM9";
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, monitor, {}, {}, false, nullptr, &power, "desk");
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 2));
        const auto sit = [&](Millis t) { fleet.observe_verified(t, sample(Pose::sit), 2); };
        sit(1); sit(6);
        fleet.session_display(SessionDisplay::off);
        sit(8); sit(28);
        check(power.wakes == 1);
        fleet.session_display(SessionDisplay::on);
        sit(88); sit(158); sit(228); sit(298);
        power.saver = true; // let the 250 ms OS saver sample refresh on the next frame
        fleet.observe_verified(343, sample(Pose::away), 2);
        fleet.observe_verified(373, sample(Pose::away), 2);
        check(fleet.learned_evidence().transition == Transition::enter_away && power.starts == 0);
        fleet.session_display(SessionDisplay::off);
        sit(374); sit(393);
        check(power.wakes == 1);
        sit(394);
        if (power.wakes != 2) std::cerr << "Confirmed learned departure, return wakes=" << power.wakes << '\n';
        check(power.wakes == 2 && power.closes == 1);
        check(fleet.wake_status(SessionDisplay::off) == std::array<unsigned, 7>{3, 3, 4, 1, 7, 1, 1});
        fleet.session_display(SessionDisplay::on);
        fleet.session_display(SessionDisplay::off);
        sit(395); sit(415);
        check(power.wakes == 2);
        check(fleet.wake_status(SessionDisplay::off)[4] == 6);
    }
    for (const auto mode : {AwayAction::sleep, AwayAction::os_idle, AwayAction::software_shade,
                            AwayAction::system_screensaver}) {
        Backend power;
        MockDisplay monitor;
        Config cfg;
        cfg.away_action = mode;
        cfg.wake_route_port = "COM9";
        cfg.fade_ms = 0;
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, monitor, {}, {}, false, nullptr, &power, "desk");
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 2));
        fleet.observe_verified(1, sample(Pose::sit), 2);
        fleet.observe_verified(6, sample(Pose::sit), 2);
        check(fleet.learned_mode() == LearnedController::Mode::active);
        pressense::DesktopBridge telemetry(true);
        telemetry.subscribe(11);
        telemetry.frame(6, fleet, sample(Pose::sit), true);
        std::ostringstream stream;
        telemetry.drain(stream);
        check(stream.str().find("PS2 11 6 calibration active sit none 0\n") != std::string::npos);
        check(stream.str().find("PS2 11 6 frame present -1 ") != std::string::npos);
        check(stream.str().find("PS2 11 6 detail source-present none 0 none") != std::string::npos);
        check(stream.str().find("PS2 11 6 detail ") < stream.str().find("PS2 11 6 calibration "));
        check(power.wakes == 0 && power.sleeps == 0 && power.starts == 0);
        // A saver or monitor darkened by the OS, not a learned Away episode,
        // needs the same independently qualified Return from fresh occupied frames.
        if (mode == AwayAction::system_screensaver) power.saver = true;
        else fleet.session_display(SessionDisplay::off);
        fleet.observe_verified(8, sample(Pose::sit), 2);
        fleet.observe_verified(27, sample(Pose::sit), 2);
        check(power.wakes == 0 && power.closes == 0);
        fleet.observe_verified(28, sample(Pose::sit), 2);
        check(mode == AwayAction::system_screensaver ? power.closes == 1 : power.wakes == 1);
        fleet.session_display(SessionDisplay::on);
        fleet.observe_verified(40, sample(Pose::away), 2);
        const auto plan = fleet.notification_plan(40);
        check(plan[0] == 2);
        check(plan[1] == 0 && plan[3] == 0);
        check(plan[2] == (mode == AwayAction::sleep ? 70u : 0u));
        check(plan[4] == (mode == AwayAction::system_screensaver ? 70u : 0u));
        check(plan[5] == (mode == AwayAction::software_shade ? 70u : 0u));
        telemetry.subscribe(12);
        telemetry.frame(40, fleet, sample(Pose::away), true);
        std::ostringstream pending_wire;
        telemetry.drain(pending_wire);
        check(pending_wire.str().find("PS2 12 40 frame pending -1 ") != std::string::npos);
        check(pending_wire.str().find("PS2 12 40 detail no-evidence away 30 none") != std::string::npos);
        fleet.tick(70);
        check(!fleet.software_shading() && power.sleeps == 0 && power.starts == 0);
        fleet.observe_verified(70, sample(Pose::away), 2);
        telemetry.subscribe(13);
        telemetry.frame(70, fleet, sample(Pose::away), true);
        std::ostringstream accepted_wire;
        telemetry.drain(accepted_wire);
        check(accepted_wire.str().find("PS2 13 70 frame away -1 ") != std::string::npos);
        check(accepted_wire.str().find("PS2 13 70 detail absence none 0 none") != std::string::npos);
        check(fleet.learned_evidence().stable == Pose::away);
        check(power.sleeps == (mode == AwayAction::sleep) && power.starts == (mode == AwayAction::system_screensaver));
        check(fleet.software_shading() == (mode == AwayAction::software_shade));
        if (mode == AwayAction::software_shade) {
            check(monitor.current != 0);
            power.wake_accepts = false;
            fleet.session_display(SessionDisplay::off);
        }
        fleet.observe_verified(75, sample(Pose::returning), 2);
        check(fleet.software_shading() == (mode == AwayAction::software_shade)); // no early wake
        fleet.observe_verified(95, sample(Pose::returning), 2);
        check(fleet.learned_evidence().stable == Pose::returning);
        check(!fleet.software_shading() && monitor.current == 0);
        if (mode == AwayAction::software_shade) check(fleet.last_custom_wake() == CustomWake::failed);
        fleet.reset(97, Reason::display_changed);
        check(fleet.learned_mode() == LearnedController::Mode::frozen && monitor.current == 0);
        const auto wakes = power.wakes;
        fleet.pause(98, true);
        fleet.pause(99, false);
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(99, 3));
        fleet.observe_verified(100, sample(Pose::returning), 2);
        fleet.observe_verified(100, sample(Pose::sit), 3);
        fleet.observe_verified(105, sample(Pose::sit), 3);
        check(fleet.learned_mode() == LearnedController::Mode::active && power.wakes == wakes);
        if (mode == AwayAction::software_shade) {
            cfg.calibration = {};
            cfg.absence_ms = 30;
            cfg.fade_ms = 60;
            cfg.animation = Animation::linear;
            fleet.reconfigure(106, cfg, false);
            check(fleet.learned_mode() == LearnedController::Mode::legacy && monitor.current == 0);
            fleet.observe(110, occupied());
            fleet.observe(115, {});
            fleet.observe(145, {});
            fleet.tick(195); // regular linear frames are scheduled every 50ms
            check(monitor.current > 0 && monitor.current < cfg.opacity);
        }
    }
    {
        // The OS can turn the panel off while a learned Away camera is still
        // unresolved. The retired worker cannot authorize a late sleep.
        Backend power;
        MockDisplay screen;
        FakeCamera camera;
        Config cfg;
        cfg.wake_route_port = "COM9";
        cfg.camera = {"test-camera", true, true, true};
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, screen, {}, {}, false, nullptr, &power, "desk", &camera);
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 4));
        fleet.observe_verified(1, sample(Pose::sit), 4);
        fleet.observe_verified(6, sample(Pose::sit), 4);
        fleet.observe_verified(10, sample(Pose::away), 4);
        fleet.observe_verified(40, sample(Pose::away), 4);
        check(camera.starts == 1 && camera.open && power.sleeps == 0);
        camera.result = CameraResult::clear;
        fleet.session_display(SessionDisplay::off);
        fleet.observe_verified(41, sample(Pose::away), 4);
        check(camera.closes == 1 && !camera.open && power.sleeps == 0 && power.wakes == 0);
        fleet.observe_verified(50, sample(Pose::returning), 4);
        fleet.observe_verified(70, sample(Pose::returning), 4);
        fleet.observe_verified(71, sample(Pose::returning), 4);
        check(camera.starts == 2 && camera.open && power.wakes == 0);
        camera.result = CameraResult::person;
        fleet.tick(72);
        fleet.tick(73);
        check(camera.starts == 2 && camera.closes == 2 && power.wakes == 1 && power.sleeps == 0);
    }
    // The attested detector shares the same narrow backend receipt. An
    // unsupported adapter cannot turn an On-only observation into a wake.
    for (const bool supported : {false, true}) for (const bool witnessed : {false, true}) {
        Backend power;
        power.ended_allowed = supported;
        MockDisplay screen;
        Config cfg;
        cfg.away_action = AwayAction::system_screensaver;
        cfg.wake_route_port = "COM9";
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, screen, {}, {}, false, nullptr, &power, "desk");
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 4));
        fleet.observe_verified(1, sample(Pose::sit), 4);
        fleet.observe_verified(6, sample(Pose::sit), 4);
        fleet.observe_verified(10, sample(Pose::away), 4);
        fleet.observe_verified(40, sample(Pose::away), 4);
        check(power.starts == 1 && power.wakes == 0);
        power.saver = witnessed;
        for (Millis t = 100; t <= 300; t += 50) fleet.observe_verified(t, sample(Pose::away), 4);
        power.saver = false;
        for (Millis t = 350; t <= 550; t += 50) fleet.observe_verified(t, sample(Pose::away), 4);
        fleet.observe_verified(560, sample(Pose::returning), 4);
        fleet.observe_verified(580, sample(Pose::returning), 4);
        fleet.observe_verified(600, sample(Pose::sit), 4);
        check(power.wakes == int(supported) && power.closes == 0);
    }
    for (const bool close_allowed : {false, true}) {
        Backend power;
        power.wake_accepts = false;
        power.close_accepts = close_allowed;
        MockDisplay screen;
        Config cfg;
        cfg.away_action = AwayAction::system_screensaver;
        cfg.wake_route_port = "COM9";
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, screen, {}, {}, false, nullptr, &power, "desk");
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 5));
        fleet.observe_verified(1, sample(Pose::sit), 5);
        fleet.observe_verified(6, sample(Pose::sit), 5);
        // A saver can be running at the same time as independently dark displays.
        power.saver = true;
        fleet.session_display(SessionDisplay::off);
        fleet.observe_verified(8, sample(Pose::sit), 5);
        fleet.observe_verified(27, sample(Pose::sit), 5);
        check(power.wakes == 0 && power.closes == 0);
        fleet.observe_verified(28, sample(Pose::sit), 5);
        check(power.wakes == 1 && power.closes == 1 && power.saver != close_allowed);
        check(!fleet.display_ok() && fleet.last_wake_basis() == SessionDisplay::off);
        fleet.observe_verified(48, sample(Pose::sit), 5);
        fleet.observe_verified(68, sample(Pose::sit), 5);
        check(power.wakes == 1 && power.closes == 1); // no repeat in same episode
    }
    for (const bool owned_sleep : {false, true}) {
        Backend power;
        MockDisplay screen;
        Config cfg;
        cfg.away_action = AwayAction::sleep;
        cfg.wake_route_port = "COM9";
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, screen, {}, {}, false, nullptr, &power, "desk");
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 8));
        fleet.observe_verified(1, sample(Pose::sit), 8);
        fleet.observe_verified(6, sample(Pose::sit), 8);
        if (owned_sleep) {
            fleet.observe_verified(10, sample(Pose::away), 8);
            fleet.observe_verified(40, sample(Pose::away), 8);
            check(power.sleeps == 1);
            fleet.session_display(SessionDisplay::off);
        }
        fleet.tick(140); // past the precise stale limit in both cases
        check(fleet.learned_mode() == LearnedController::Mode::frozen && power.wakes == 0);
        check(fleet.take_learned_stale_rebind());
        check(!fleet.take_learned_stale_rebind());
        check(fleet.bind_learned(141, 9, true)); // same verified hardware, fresh policy
        fleet.observe_verified(141, sample(Pose::sit), 8); // retired policy must not qualify
        fleet.observe_verified(142, sample(Pose::sit), 9);
        check(fleet.learned_mode() == LearnedController::Mode::synchronizing && power.wakes == 0);
        fleet.observe_verified(147, sample(Pose::sit), 9);
        check(fleet.learned_mode() == LearnedController::Mode::active && power.wakes == 0);
        fleet.observe_verified(148, sample(Pose::sit), 9);
        fleet.observe_verified(167, sample(Pose::sit), 9);
        check(power.wakes == 0);
        fleet.observe_verified(168, sample(Pose::sit), 9);
        check(power.wakes == (owned_sleep ? 1 : 0));
    }
    // Animation acknowledgement is a visual plan, not standby. A new
    // qualified live frame must follow the animation and any lock grace.
    for (const bool interrupt : {false, true}) {
        Backend power;
        MockDisplay monitor;
        Config cfg;
        cfg.wake_route_port = "COM9";
        cfg.animation = Animation::linear;
        cfg.fade_ms = 60;
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        DisplayFleet fleet(cfg, monitor, {}, {}, false, nullptr, &power, "desk");
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 10));
        fleet.observe_verified(1, sample(Pose::sit), 10);
        fleet.observe_verified(6, sample(Pose::sit), 10);
        fleet.observe_verified(10, sample(Pose::away), 10);
        fleet.observe_verified(40, sample(Pose::away), 10);
        fleet.tick(90);
        check(!power.sleeps && monitor.current > 0);
        if (interrupt) fleet.observe_verified(95, sample(Pose::sit), 10);
        fleet.tick(105);
        check(!power.sleeps && !power.wakes && monitor.current == 0);
        if (!interrupt) {
            fleet.observe_verified(106, sample(Pose::away), 10);
            check(power.sleeps == 1 && !power.wakes);
        }
    }
    struct LockBackend : ActionBackend {
        bool set(IdleRequest, bool) override { return true; }
        bool supports_lock() const override { return true; }
        bool lock_session() override { ++locks; return true; }
        unsigned locks = 0;
    };
    for (const int scenario : {0, 1, 2}) {
        Backend power;
        MockDisplay monitor;
        LockBackend native_lock;
        Config cfg;
        cfg.wake_route_port = "COM9";
        cfg.power.lock_ms = 60;
        cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
        PresenceActions actions(cfg.power, native_lock);
        DisplayFleet fleet(cfg, monitor, {}, {}, false, &actions, &power, "desk");
        fleet.session_display(SessionDisplay::on);
        check(fleet.bind_learned(0, 11));
        fleet.observe_verified(1, sample(Pose::sit), 11);
        fleet.observe_verified(6, sample(Pose::sit), 11);
        fleet.observe_verified(10, sample(Pose::away), 11);
        fleet.observe_verified(40, sample(Pose::away), 11);
        check(!native_lock.locks && !power.sleeps);
        if (scenario == 1) fleet.observe_verified(70, sample(Pose::sit), 11);
        if (scenario == 2) power.scope = false;
        fleet.tick(100);
        check(native_lock.locks == (scenario == 0 ? 1u : 0u) && !power.sleeps && !power.wakes);
    }
    // Exact CLI variant negotiation uses only the approved settings text and
    // selected display plan; no OS sensor or display object is constructed.
    struct Temporary {
        std::filesystem::path path;
        ~Temporary() { std::error_code error; std::filesystem::remove_all(path, error); }
    } scratch;
    std::random_device random;
    for (unsigned attempt = 0; attempt < 16; ++attempt) {
        auto next = std::filesystem::temp_directory_path() / ("pressense-capability-" + std::to_string(random()));
        if (std::filesystem::create_directory(next)) { scratch.path = std::move(next); break; }
    }
    check(!scratch.path.empty());
    const auto profile = scratch.path / "candidate.conf";
    const auto groups = scratch.path / "display.groups";
    const auto group_config = scratch.path / "per-display.conf";
    const auto save_profile = [&](std::string_view port, std::string_view options) {
        std::ofstream file(profile);
        const auto bytes = encode(*fitting.model).value();
        const auto hex = [&](auto offset, auto count) {
            for (std::size_t j = offset; j < offset + count; ++j) {
                file << "0123456789abcdef"[bytes[j] >> 4] << "0123456789abcdef"[bytes[j] & 15];
            }
            file << '\n';
        };
        file << "wake_route_port=" << port << "\ncalibration_v1_approval=guided-holdout-v1\ncalibration_v1_port="
             << port << "\ncalibration_v1_board=esp32s3\ncalibration_v1_firmware=0.2.0-alpha.13\n"
             << "calibration_v1_timing=60000,80,900\ncalibration_v1_header=";
        hex(std::size_t(0), model_header_bytes);
        for (std::size_t j = 0; j < classes; ++j) {
            file << native_model_keys[j + 1] << '=';
            hex(model_header_bytes + j * model_pose_bytes, model_pose_bytes);
        }
        file << options;
        return bool(file);
    };
    const auto command = [&](LearnedHostPlatform platform, std::string port, std::string flag, std::string output,
                             std::string_view expected) {
        auto value = profile.string();
        std::array argv{value.data(), port.data(), flag.data(), output.data()};
        std::ostringstream out, err;
        const auto status = validate_learned_command(argv, platform, out, err);
        if (expected.empty()) check(status == 0 && out.str() == "PS-CALIBRATION-V1 ready\n" && err.str().empty());
        else check(status != 0 && out.str().empty() && err.str() == "PS-CALIBRATION-V1 denied " + std::string(expected) + "\n");
    };
    { std::ofstream f(groups); f << "display \"desk\" \"-\" \"per-display.conf\"\n"; }
    { std::ofstream f(group_config); f << "opacity=35\n"; }
    check(save_profile("COM9", "away_action=sleep\nanimation=linear\nauto_lock_ms=1500\n"));
    command(LearnedHostPlatform::windows, "COM9", "--display", "desk", {});
    command(LearnedHostPlatform::windows, "COM9", "--display-groups", groups.string(), {});
    command(LearnedHostPlatform::windows, "COM8", "--display", "desk", "wake-route");
    command(LearnedHostPlatform::windows, "COM9", "--display", "-", "display-selection");
    command(LearnedHostPlatform::unsupported, "COM9", "--display", "desk", "platform");
    { std::ofstream f(group_config); f << "absence_ms=1200\n"; }
    command(LearnedHostPlatform::windows, "COM9", "--display-groups", groups.string(), "display-plan");
    check(save_profile("/dev/ttyUSB9", "away_action=sleep\nlinux_experimental_dpms=true\n"));
    command(LearnedHostPlatform::linux_kde, "/dev/ttyUSB9", "--display", "desk", {});
    {
        std::ifstream input(profile);
        std::string payload((std::istreambuf_iterator<char>(input)), std::istreambuf_iterator<char>());
        const auto board = payload.find("esp32s3");
        check(board != std::string::npos);
        payload.replace(board, 7, "unknown");
        input.close();
        std::ofstream file(profile);
        file << payload;
    }
    command(LearnedHostPlatform::linux_kde, "/dev/ttyUSB9", "--display", "desk", "unsupported");
    check(save_profile("/dev/ttyUSB9", "away_action=sleep\nlinux_experimental_dpms=true\nauto_lock_ms=1500\n"));
    command(LearnedHostPlatform::linux_kde, "/dev/ttyUSB9", "--display", "desk", "display-policy");
    // Unsupported features continue through legacy policy, not silently changed.
    Backend power;
    MockDisplay monitor;
    Config cfg;
    cfg.wake_route_port = "COM9";
    cfg.calibration = {ProfileStatus::candidate, ProfileApproval{*fitting.model, timing, "COM9", "esp32s3", "fw"}};
    cfg.power.lock_ms = 200;
    DisplayFleet with_lock(cfg, monitor, {}, {}, false, nullptr, &power, "desk");
    check(!with_lock.learned_supported());
    cfg.power.lock_ms = 0;
    cfg.fade_ms = 400;
    cfg.animation = Animation::linear;
    DisplayFleet with_animation(cfg, monitor, {}, {}, false, nullptr, &power, "desk");
    check(with_animation.learned_supported());
    cfg.away_action = AwayAction::system_screensaver;
    power.saver_supported = false;
    DisplayFleet unsupported_saver(cfg, monitor, {}, {}, false, nullptr, &power, "desk");
    check(!unsupported_saver.learned_supported());
    cfg.away_action = AwayAction::os_idle;
    auto binding = DisplayBinding{"desk", fixtures / "first-display.conf", {}};
    DisplayFleet heterogeneous(cfg, monitor, {binding}, [](const char*) {
        return std::make_unique<MockDisplay>();
    }, false, nullptr, &power);
    check(heterogeneous.learned_supported()); // a visual-only overlay, despite its group file
}

void developer_events_follow_the_same_fresh_detector_without_media_or_display_policy() {
    struct Observer {
        mutable std::vector<developer::EventName> events;
        static std::uint64_t stream(const void*) noexcept { return 8; }
        static void offer(void* user, std::uint64_t, std::uint64_t, developer::Payload event) noexcept {
            auto& self = *static_cast<Observer*>(user);
            self.events.push_back(developer::identify(event));
        }
    } observer;
    observer.events.reserve(8); // deterministic fake; actual mailbox cannot allocate here
    Config profile;
    profile.away_action = AwayAction::os_idle;
    profile.absence_ms = 20;
    profile.return_ms = 20;
    profile.stale_ms = 90;
    DryDisplay display;
    DisplayFleet fleet(profile, display, {}, {});
    fleet.attach_developer_tap(&observer, Observer::stream, Observer::offer);

    fleet.observe(1, occupied());
    fleet.observe(2, Sample{});
    fleet.observe(30, Sample{});
    check(observer.events == std::vector{developer::EventName::PresenceAway});
    fleet.observe(31, occupied());
    check(observer.events.size() == 1);
    fleet.observe(53, occupied());
    check(observer.events == std::vector{developer::EventName::PresenceAway, developer::EventName::PresenceReturn});

    fleet.observe(54, Sample{});
    fleet.observe(76, Sample{});
    check(observer.events.size() == 3 && observer.events.back() == developer::EventName::PresenceAway);
    fleet.reset(80, Reason::disconnected);
    fleet.observe(81, occupied());
    fleet.observe(105, occupied());
    check(observer.events.size() == 3);
    fleet.pause(110, true);
    fleet.observe(111, Sample{});
    fleet.observe(135, Sample{});
    check(observer.events.size() == 3);
}

} // namespace

int main(int argc, char** argv) {
    developer_events_follow_the_same_fresh_detector_without_media_or_display_policy();
#ifdef _WIN32
    {
        constexpr DWORD click_through = WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW;
        check(pressense::oled_raise_flags == (SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER));
        for (unsigned alpha = 0; alpha <= 255; ++alpha) {
            const auto opacity = static_cast<BYTE>(alpha);
            check(pressense::oled_cover_style(true, opacity) == (alpha ? click_through : 0));
            check(pressense::oled_cover_style(false, opacity) == (alpha == 255 ? click_through : 0));
        }
        std::vector<pressense::Output> pair{{L"A", L"", L"first", false, false, {}, {}, true, true},
                                 {L"B", L"", L"second", true, false, {}, {}, true, true}};
        const auto allowed = [&] { return advanced_blackout(pair.front(), pair); };
        check(allowed());
        check(!advanced_blackout(pair.back(), pair));
        pair.back().known_sdr = false;
        check(allowed());
        pair.front().color_known = false;
        check(!allowed());
        pair.front().color_known = true;
        pair.front().available = false;
        check(!allowed());
        pair.front().available = true;
        pair.back().cloned = true;
        check(!allowed());
        pair.back().cloned = false;
        pair.back().path = L"FIRST";
        check(!allowed());
        pair.back().path = L"second";
        pair.back().source = L"A";
        check(!allowed());
        pair.pop_back();
        check(!allowed());
        std::vector<pressense::Output> sdr{
            {L"A", L"", L"first", true, false, {}, {}, true, true}};
        check(&pressense::software_blackout_target(L"FIRST", sdr) == &sdr.front());
        sdr.push_back({L"B", L"", L"FIRST", true, false, {}, {}, true, true});
        bool rejected = false;
        try {
            (void)pressense::software_blackout_target(L"first", sdr);
        } catch (const std::runtime_error&) {
            rejected = true;
        }
        check(rejected);
    }
#endif
    check(argc == 2);
    verified_learned_fleet(argv[1]);
    independent_outputs(argv[1]);
    radar_continuity();
    reversible_sleep(argv[1]);
    transient_group_and_fail_open();
    lock_grace_keeps_return_cancellable();
    camera_veto_and_cancellation();
    custom_cancel_reopen();
    alert_action_parity();
    slow_group_warning(argv[1]);
    scoped_sleep_restore();
    camera_requires_authorized_return();
    scoped_external_rearm();
    idle_return_ordering();
    sustained_dark_returns();
    observed_off_supersedes_inference();
    fresh_wake_recheck();
    independent_dark_episode();
    topology_event_order();
    batched_dark_episodes();
    independent_power_notifications();
    custom_return_matrix();
    custom_camera();
    saver_camera_privacy();
    system_saver_transitions();
    qualified_return_after_system_saver_exit();
    continuous_saver_departures();
    layered_saver_return();
    media_pause_follows_confirmed_away_not_display_dispatch();
    media_pause_cannot_learn_an_away_episode_from_an_empty_room();
    media_pause_does_not_inherit_display_coverage_or_camera();
    same_port_recovery_is_bounded_until_a_new_report();
    latest_media_result_requires_current_local_subscription();
    media_pause_never_renews_report_freshness_after_display_work();
    media_resume_requires_same_episode_held_return();
    media_pause_epoch_is_revocable();
    media_pause_once_across_away_effects();
    media_confirmed_round_trip_keeps_other_sessions_untouched();
    media_pause_requires_fresh_local_unlocked_scope();
    custom_sequences();
    software_shade_dismiss_and_rearm();
    camera_failure_follows_radar_and_stale_cancel();
    camera_wake_cannot_trap();
    camera_clear_vetoes_repeated_source_presence();
    borderline_camera_uses_current_candidate();
    screensaver_resume_is_owned_by_windows();
    frozen_gate_evidence_equality();
    camera_radar_evidence_matrix();
    camera_failures_and_independent_switches();
}
