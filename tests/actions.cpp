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

class MockPower final : public ActionBackend {
public:
    bool set(IdleRequest kind, bool enabled) override {
        events.emplace_back(kind, enabled);
        return !(enabled && kind == IdleRequest::display && fail_display);
    }
    bool supports_lock() const override { return native_lock; }
    bool lock_session() override { ++locks; return !already_locked; }

    bool fail_display = false;
    bool native_lock = true;
    bool already_locked = false;
    unsigned locks = 0;
    std::vector<std::pair<IdleRequest, bool>> events;
};

class DryDisplay final : public Display {
    bool shade(Shade) override { return true; }
};

void assertions_are_transition_based() {
    MockPower mock;
    {
        PresenceActions controller({true, true, 200}, mock);
        controller.update(0, State::unknown);
        controller.update(30, State::pending);
        check(mock.events.empty());
        mock.fail_display = true;
        controller.update(50, State::present);
        check(mock.events.size() == 2);
        for (Millis time = 75; time < 125; ++time) {
            controller.update(time, State::pending);
            controller.update(time, State::present);
        }
        check(mock.events.size() == 2);
        controller.update(150, State::away);
        check(mock.events.size() == 3 && mock.events.back() == std::pair{IdleRequest::system, false});
        check(controller.deadline() == 350);
        controller.update(350, State::away, true);
        check(!controller.deadline() && mock.locks == 0);
        controller.update(360, State::present);
        check(mock.events.size() == 5);
        controller.update(400, State::unknown);
        controller.update(1200, State::unknown);
        check(!controller.deadline() && mock.events.size() == 6 && mock.locks == 0);
        mock.fail_display = false;
        controller.update(1250, State::present);
        check(mock.events.size() == 8);
    }
    check(mock.events.size() == 10);
    check(mock.events[8] == std::pair{IdleRequest::display, false});
    check(mock.events[9] == std::pair{IdleRequest::system, false});
}

void independent_presence_actions() {
    for (bool display : {false, true}) for (bool system : {false, true})
    for (bool lock : {false, true}) for (bool supported : {false, true}) {
        MockPower mock;
        mock.native_lock = supported;
        PresenceActions actions({display, system, lock ? 100u : 0u}, mock);
        std::vector<std::pair<IdleRequest, bool>> expected;
        unsigned locks = 0;
        for (Millis t : {0, 500}) {
            actions.update(t, State::present);
            if (system) expected.emplace_back(IdleRequest::system, true);
            if (display) expected.emplace_back(IdleRequest::display, true);
            actions.update(t + 10, State::pending);
            check(mock.events == expected);
            actions.update(t + 20, State::away);
            if (display) expected.emplace_back(IdleRequest::display, false);
            if (system) expected.emplace_back(IdleRequest::system, false);
            actions.update(t + 120, State::away, true);
            check(!actions.deadline() && mock.locks == locks && mock.events == expected);
            actions.update(t + 130, State::away);
            check(!actions.update(t + 229, State::away));
            check(actions.update(t + 230, State::away) == (lock && supported));
            if (lock && supported) ++locks;
            actions.update(t + 340, State::away);
            check(mock.locks == locks && mock.events == expected);
        }
    }
}

void lock_is_once_per_confirmed_absence() {
    MockPower mock;
    PresenceActions controller({false, false, 100}, mock);
    controller.update(10, State::away);
    controller.update(109, State::away);
    check(mock.locks == 0);
    controller.update(110, State::away);
    controller.update(900, State::away);
    check(mock.locks == 1 && !controller.deadline());
    controller.update(950, State::present);
    controller.update(1000, State::away);
    mock.already_locked = true;
    controller.update(1010, State::unknown); // Native lock or ownership loss.
    controller.update(1300, State::unknown);
    check(mock.locks == 1 && !controller.deadline());
    controller.configure({false, false, 100});
    mock.native_lock = false;
    controller.update(1400, State::away);
    check(!controller.deadline() && mock.locks == 1);
}

void freshness_and_handoff_cancel_lock() {
    Config config;
    config.absence_ms = 1000;
    config.stale_ms = 500;
    config.return_ms = 80;
    config.power = {true, false, 150};
    MockPower mock;
    DryDisplay display;
    PresenceActions controller(config.power, mock);
    DisplayFleet fleet(config, display, {}, {}, false, &controller);
    SensorSession usb(fleet);
    const auto first = usb.connect(0);
    Sample present;
    present.motion[2] = 90;
    const auto leave = [&](Millis now) {
        fleet.observe(now, present);
        check(mock.events.back() == std::pair{IdleRequest::display, true});
        for (int sample = 1; sample <= 6; ++sample) fleet.observe(now + static_cast<Millis>(sample) * 200, {});
    };

    leave(0);
    check(controller.deadline() == 1350 && fleet.deadline().has_value());
    fleet.observe(1340, present); // Evidence arriving just before grace expires.
    fleet.tick(1350);
    check(mock.locks == 0 && !controller.deadline());
    fleet.observe(1420, present);
    check(fleet.presence().state() == State::present);
    usb.disconnect(1430);
    check(mock.events.back() == std::pair{IdleRequest::display, false});
    check(!fleet.deadline() && !usb.decode(first, 0xf4));
    check(usb.connect(1600) != first && fleet.presence().state() == State::unknown);
    leave(1650);
    usb.disconnect(2860);
    fleet.tick(4000);
    check(mock.locks == 0 && !controller.deadline());

    // A longer grace period must expire only while away telemetry is fresh.
    config.power.lock_ms = 1000;
    fleet.reconfigure(4100, config, false);
    leave(4150);
    fleet.tick(5850); // The latest empty frame was at 5350 and is stale now.
    fleet.tick(6350);
    check(mock.locks == 0 && !controller.deadline());
    leave(6500);
    fleet.pause(7750, true);
    fleet.tick(9000);
    check(mock.locks == 0 && !fleet.deadline());
}

} // namespace

int main() {
    assertions_are_transition_based();
    independent_presence_actions();
    lock_is_once_per_confirmed_absence();
    freshness_and_handoff_cancel_lock();
}
