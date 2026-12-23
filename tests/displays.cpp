#include "saver_status.hpp"
#include "display_groups.hpp"
#include "session.hpp"

#include <cstdlib>
#include <iostream>
#include <source_location>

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
    fleet.pause(4800, false);
    departure(fleet, 4900);
    fleet.observe(6000, {});
    fleet.tick(6500);
    check(power.sleeps == 3 && power.wakes == 3 && !fleet.deadline());
    departure(fleet, 6700);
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
        fleet.observe(23100, {}); // stale link deliberately resets owned sleep
        check(power.wakes == 1);
        fleet.observe(24000, occupied());
        fleet.observe(24100, {});
        fleet.observe(25100, {});
        check(camera.open);
        camera.result = CameraResult::clear;
        fleet.tick(25110);
        check(power.sleeps == 2);
        for (Millis now = 26000; now <= 28000; now += 1000) fleet.observe(now, {});
        fleet.observe(28200, near_return);
        fleet.observe(28300, near_return);
        check(camera.open && power.wakes == 1);
        camera.result = CameraResult::uncertain;
        fleet.tick(28310);
        check(!camera.open && power.wakes == 1);
        fleet.observe(28400, occupied());
        check(power.wakes == 2);
        fleet.observe(49000, occupied());
        fleet.observe(49100, {});
        fleet.observe(50100, {});
        check(camera.open);
    }
    check(!camera.open);
}

void screensaver_resume_is_owned_by_windows() {
    struct Fake {
        SaverStatus snapshot{true, false, false};
        SaverSession active = SaverSession::unlocked;
        bool start_ok = true, wake_ok = true, secure_flag = false;
        int starts = 0, wakes = 0;
        SaverSession session() const { return active; }
        SaverStatus status() const { return snapshot; }
        bool request_start(bool secure) { ++starts; secure_flag = secure; return start_ok; }
        bool request_power_on() { ++wakes; return wake_ok; }
    };
    for (bool secure : {false, true}) {
        for (auto current : {SaverSession::locked, SaverSession::unlocked}) {
            Fake os;
            SaverTrial trial;
            os.snapshot.secure_resume = secure;
            check(!trial.returned(os) && !trial.away(os, false));
            check(trial.away(os, true) && !trial.away(os, true));
            check(os.starts == 1 && os.secure_flag == secure);
            os.snapshot.running = true;
            os.active = current;
            check(trial.returned(os) && !trial.returned(os) && os.wakes == 1);
            check(saver_resume_guidance(os.status(), current).starts_with("Saver still active"));
            os.snapshot.running = false; // Windows/user, never the power request.
            check(saver_resume_guidance(os.status(), current).starts_with(
                current == SaverSession::locked ? "Session locked" : "No running saver"));
        }
    }
    Fake os;
    SaverTrial trial;
    for (auto state : {SaverStatus{false, false, false}, SaverStatus{true, true, false},
                       SaverStatus{true, {}, true}, SaverStatus{true, false, {}},
                       SaverStatus{{}, false, false}}) {
        os.snapshot = state;
        check(!trial.away(os, true) && !trial.returned(os));
    }
    os.snapshot = {true, false, true};
    for (auto session : {SaverSession::unavailable, SaverSession::locked}) {
        os.active = session;
        check(!trial.away(os, true));
    }
    check(os.starts == 0 && os.wakes == 0);
    os.active = SaverSession::unlocked;
    os.start_ok = false;
    check(!trial.away(os, true) && !trial.returned(os));
    os.start_ok = true;
    check(trial.away(os, true));
    os.active = SaverSession::unavailable;
    check(!trial.returned(os) && os.wakes == 0);
    os.active = SaverSession::unlocked;
    os.wake_ok = false;
    check(trial.away(os, true) && !trial.returned(os) && !trial.returned(os) && os.wakes == 1);
    check(saver_resume_guidance({true, {}, true}, os.active).starts_with("Resume state unknown"));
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

} // namespace

int main(int argc, char** argv) {
    check(argc == 2);
    independent_outputs(argv[1]);
    reversible_sleep(argv[1]);
    transient_group_and_fail_open();
    lock_grace_keeps_return_cancellable();
    camera_veto_and_cancellation();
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
