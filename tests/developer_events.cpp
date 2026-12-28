#ifdef _WIN32
#include "windows_developer_revoke.hpp"
#endif
#include "desktop_bridge.hpp"
#include "developer_presence_tap.hpp"
#include "developer_launch.hpp"

#include <atomic>
#include <cstdlib>
#include <iostream>
#include <thread>
#include <sstream>

using namespace pressense::developer;

static void check(bool ok, const char* message) {
    if (!ok) {
        std::cerr << message << '\n';
        std::exit(1);
    }
}

static void qualified_presence() {
    PresenceEdges edges;
    check(!edges.accept(PresenceState::away), "don't publish cold-start Away");
    check(!edges.accept(PresenceState::occupied), "don't publish startup as Return");
    check(!edges.accept(PresenceState::pending), "pending is neither Away nor an epoch reset");
    const auto away = edges.accept(PresenceState::away);
    check(away && event_name(*away) == "presence.away.confirmed", "confirmed Away missing");
    check(!edges.accept(PresenceState::away), "Away is a transition, not a frame");
    const auto returning = edges.accept(PresenceState::occupied);
    check(returning && event_name(*returning) == "presence.return.confirmed", "confirmed Return missing");
    check(!edges.accept(PresenceState::occupied), "duplicate Return");
    check(edges.accept(PresenceState::away).has_value(), "new episode cannot confirm Away");
    edges.reset();
    check(!edges.accept(PresenceState::away), "a rebind in an empty room cannot manufacture Away");
    check(!edges.accept(PresenceState::occupied), "a reset cannot manufacture Return");
    check(edges.accept(PresenceState::away).has_value(), "new Away after reset missing");
    check(!edges.accept(PresenceState::unknown), "unknown must not publish an event");
    check(!edges.accept(PresenceState::occupied), "link loss cannot manufacture Return");
}

static void priority_isolation_and_fifo() {
    Queue q(11);
    check(q.try_push(100, ConfirmedPresence{Direction::away}) == Admission::queued, "first record not admitted");
    for (std::size_t i = 1; i < Queue::capacity; ++i) {
        check(q.try_push(100 + i, WillDispatch{DisplayAction::Sleep, Trigger::away, Scope::session}) == Admission::queued,
              "bounded queue filled before capacity");
    }
    // Stand in for an already-authorized native operation after its observer
    // was offered a pre-dispatch event. Pressure does not revoke eligibility.
    std::size_t dispatches = 0;
    const auto offer = q.try_push(150, WillDispatch{DisplayAction::Wake, Trigger::returning, Scope::session});
    ++dispatches;
    check(offer == Admission::dropped && dispatches == 1 && q.dropped() == 1, "dispatch was coupled to observer capacity");
    for (std::size_t i = 0; i < Queue::capacity; ++i) {
        const auto record = q.take();
        check(record && record->epoch == 11 && record->sequence == i + 1 && record->monotonic_ms == 100 + i,
              "producer order not retained");
    }
    check(!q.take(), "drop-newest must not evict or enqueue on failure");
    check(q.try_push(201, ConfirmedPresence{Direction::returning}) == Admission::queued, "queue won't recover after pressure");
    const auto next = q.take();
    check(next && next->sequence == Queue::capacity + 1, "successful publications must have a monotonic sequence");
    check(event_name(WillDispatch{DisplayAction::SaverStart, Trigger::away, Scope::session}) == "display.action.will_run",
          "display action event should not depend on the effect type");
}

static void disabled_and_age() {
    Queue closed(0);
    check(!closed.open(), "zero epoch must not enable observations");
    check(closed.try_push(100, ConfirmedPresence{Direction::away}) == Admission::closed && !closed.take() && !closed.dropped(),
          "disabled scope retains nothing and doesn't count an observer drop");
    Queue prev(4);
    check(prev.try_push(100, ConfirmedPresence{Direction::away}) == Admission::queued, "prior scope not established");
    prev.close();
    check(!prev.open() && !prev.take(), "disable must purge old queue");
    check(prev.try_push(105, ConfirmedPresence{Direction::returning}) == Admission::closed, "retired producer still active");
    Queue next(5);
    check(next.try_push(110, ConfirmedPresence{Direction::away}) == Admission::queued && next.take()->epoch == 5,
          "new lifetime must not reuse retired epoch");
}

static void simultaneous_offers() {
    Queue q(4);
    std::atomic<std::uint64_t> queued{0};
    const auto offer = [&] {
        for (unsigned i = 0; i < 1000; ++i) {
            const auto result = q.try_push(9, WillDispatch{DisplayAction::ShadeApply, Trigger::away, Scope::individual_output});
            if (result == Admission::queued) queued.fetch_add(1, std::memory_order_relaxed);
        }
    };
    std::thread a(offer), b(offer);
    a.join();
    b.join();
    check(queued.load() == Queue::capacity && queued.load() + q.dropped() == 2000, "contention and capacities must be bounded and counted");
    std::uint64_t last = 0;
    while (const auto row = q.take()) check(row->sequence == ++last, "concurrent admission broke FIFO");
    check(last == Queue::capacity, "lost admitted record");
}

static void wire_protocol() {
    check(wire_record({1, 1, 0, ConfirmedPresence{Direction::away}}, 0) == "PSE1 1 1 0 0 presence.away.confirmed\n",
          "native Away record must match the owner decoder contract");
    check(wire_record({1, 2, 1, WillDispatch{DisplayAction::SaverStart, Trigger::away, Scope::scoped_outputs}}, 0) ==
              "PSE1 1 2 1 0 display.action.will_run screensaver_start away selected\n",
          "native display record must match the owner decoder contract");
    check(wire_record({0, 2, 0, ConfirmedPresence{Direction::away}}, 0).empty(), "no default epoch on wire");
    check(wire_record({6, 2, 0, WillDispatch{static_cast<DisplayAction>(200), Trigger::away, Scope::session}}, 0).empty(),
          "unknown physical action must not be emitted");
}

static void fresh_developer_scope(pressense::DesktopBridge& bridge, pressense::Millis time) {
    struct Dry final : pressense::Display {
        bool shade(pressense::Shade) override { return true; }
    } monitor;
    pressense::Agent observer(pressense::Config{}, monitor);
    bridge.event(time, pressense::Link::attached);
    (void)bridge.frame(time, observer, pressense::Sample{});
}
static void bridge_without_telemetry() {
    using pressense::DesktopBridge;
    DesktopBridge preview(true); // capability deliberately absent for previews
    preview.configure_developer(1);
    preview.offer_developer(preview.developer_stream_epoch(), 10, ConfirmedPresence{Direction::away});
    std::ostringstream preview_output;
    preview.drain(preview_output);
    check(preview_output.str().empty(), "preview cannot subscribe to Developer Events");

    DesktopBridge live(true, true);
    live.offer_developer(live.developer_stream_epoch(), 10, ConfirmedPresence{Direction::away});
    std::ostringstream closed;
    live.drain(closed);
    check(closed.str().empty(), "compiled capability is not the user opt-in");
    live.configure_developer(2);
    check(live.developer_stream_epoch() == 0, "owner open is pending until the real source sees a fresh sample");
    fresh_developer_scope(live, 9);
    live.offer_developer(live.developer_stream_epoch(), 10, ConfirmedPresence{Direction::away});
    live.offer_developer(live.developer_stream_epoch(), 10, WillDispatch{DisplayAction::Sleep, Trigger::away, Scope::session});
    std::ostringstream output;
    live.drain(output);
    check(output.str() == "PSER1 2 ready\nPSE1 2 1 10 0 presence.away.confirmed\nPSE1 2 2 10 0 display.action.will_run sleep away session\n",
          "events must keep their order without any PS2 subscriber or sensor payload");

    live.offer_developer(live.developer_stream_epoch(), 11, ConfirmedPresence{Direction::returning});
    live.configure_developer(0);
    live.configure_developer(2);
    check(live.developer_stream_epoch() == 0, "owner open is pending until the real source sees a fresh sample");
    // Do not replace the transport merely to test an ancient E.
    live.offer_developer(live.developer_stream_epoch(), 12, ConfirmedPresence{Direction::away});
    std::ostringstream purged;
    live.drain(purged);
    check(purged.str().empty(), "retired epoch cannot write queued records or accept new ones");
    live.configure_developer(3);
    (void)live.developer_stream_epoch();
    live.event(12, pressense::Link::lost); // a pending previous request also retires
    std::ostringstream cancelled;
    live.drain(cancelled);
    check(cancelled.str() == "PSE0 3 retired\n", "lost source clears pending readiness");
    live.configure_developer(4);
    fresh_developer_scope(live, 12);
    check(live.developer_stream_epoch() == 0, "source recovery cannot reopen the old child");
    DesktopBridge next(true, true);
    next.configure_developer(4);
    fresh_developer_scope(next, 12);
    const auto current = next.developer_stream_epoch();
    check(current == 4, "owner can pin the currently configured stream");
    next.offer_developer(2, 12, ConfirmedPresence{Direction::away});
    next.offer_developer(current, 13, ConfirmedPresence{Direction::returning});
    std::ostringstream renewed;
    next.drain(renewed);
    check(renewed.str() == "PSER1 4 ready\nPSE1 4 1 13 0 presence.return.confirmed\n", "new explicit opt-in has its own queue");
    next.offer_developer(next.developer_stream_epoch(), 14, ConfirmedPresence{Direction::away});
    next.request_stop();
    next.configure_developer(4);
    next.offer_developer(next.developer_stream_epoch(), 15, ConfirmedPresence{Direction::away});
    std::ostringstream retired;
    next.drain(retired);
    check(retired.str().empty(), "shutdown retires the stream and clears queued records");
}

static void private_developer_requests() {
    using pressense::DesktopBridge;
    DesktopBridge preview(true);
    DesktopBridge live(true, true);
    preview.developer_request("E 7");
    for (const std::string_view invalid : {"E 0", "E 07", "E +7", "E 7 ", "E 7 extra",
                                           "E  7", "E 18446744073709551616", "S 7", "E 7\r"}) {
        live.developer_request(invalid);
        live.offer_developer(live.developer_stream_epoch(), 9, ConfirmedPresence{Direction::away});
    }
    preview.offer_developer(preview.developer_stream_epoch(), 9, ConfirmedPresence{Direction::away});
    std::ostringstream empty;
    live.drain(empty);
    preview.drain(empty);
    check(empty.str().empty(), "malformed command or preview cannot enable Developer Events");

    live.developer_request("E 7");
    fresh_developer_scope(live, 9);
    live.offer_developer(live.developer_stream_epoch(), 10, ConfirmedPresence{Direction::away});
    live.developer_request("E 7"); // does not clear or reaccept
    std::ostringstream output;
    live.drain(output);
    check(output.str() == "PSER1 7 ready\nPSE1 7 1 10 0 presence.away.confirmed\n",
          "only an exact positive new owner epoch may enable this stream");
    live.developer_request("e extra");
    live.offer_developer(live.developer_stream_epoch(), 11, ConfirmedPresence{Direction::returning});
    live.drain(output);
    check(output.str().ends_with("PSE1 7 2 11 0 presence.return.confirmed\n"),
          "a malformed disable cannot revoke the stream");
    live.developer_request("e");
    live.developer_request("E 6");
    live.offer_developer(live.developer_stream_epoch(), 12, ConfirmedPresence{Direction::away});
    live.drain(empty);
    check(empty.str().empty(), "exact disable drops history and rejects a retired epoch");
}

static void source_bound_observer_order_and_isolation() {
    struct Fake {
        int offered = 0;
        int physical = 0;
        std::array<EventName, 8> ids{};
        static void offer(void* data, std::uint64_t, std::uint64_t, Payload payload) noexcept {
            auto& fake = *static_cast<Fake*>(data);
            fake.ids.at(static_cast<std::size_t>(fake.offered++)) = identify(payload);
            // Simulate a sink which drops everything. Driver must still run.
        }
        bool backend() { ++physical; return false; }
    } fake;
    LiveTap tap;
    const WillDispatch sleep{DisplayAction::Sleep, Trigger::away, Scope::session};
    tap.confirmed(8, 0, PresenceState::occupied);
    tap.will_dispatch(8, 0, sleep);
    check(!fake.offered, "no source/observer lease before explicit bind");
    check(tap.bind(8, &fake, Fake::offer), "attested owner can bind a new source incarnation");
    tap.confirmed(8, 1, PresenceState::away);
    check(!fake.offered, "initial Away does not manufacture confirmed hook");
    tap.confirmed(8, 2, PresenceState::occupied);
    tap.confirmed(8, 3, PresenceState::pending);
    tap.confirmed(8, 4, PresenceState::away);
    check(fake.offered == 1 && fake.ids[0] == EventName::PresenceAway,
          "logical transition is independent of a backend operation");
    tap.will_dispatch(8, 4, sleep);
    check(fake.offered == 2 && fake.ids[1] == EventName::DisplayWillRun && !fake.physical,
          "pre-action event offer is ordered before physical dispatch");
    check(!fake.backend() && fake.physical == 1, "dropped event neither vetoes backend nor implies success");
    tap.retire(8);
    tap.confirmed(8, 5, PresenceState::occupied);
    tap.will_dispatch(8, 5, sleep);
    check(fake.offered == 2 && !tap.bind(8, &fake, Fake::offer), "no stale callback or epoch re-use");
    check(tap.bind(9, &fake, Fake::offer), "fresh source");
    tap.retire(8);
    tap.confirmed(9, 0, PresenceState::occupied);
    tap.confirmed(8, 7, PresenceState::away);
    check(fake.offered == 2, "prior source cannot prime or mutate new episode");
    tap.confirmed(9, 1, PresenceState::away);
    tap.confirmed(9, 2, PresenceState::occupied);
    check(fake.offered == 4 && fake.ids[3] == EventName::PresenceReturn,
          "new confirmed Away/Return must remain independent of stale source");
}

static void qualified_source_tap_requires_same_episode_held_return() {
    struct Fake {
        std::uint64_t stream = 0;
        mutable std::array<EventName, 4> events{};
        mutable std::size_t count = 0;
        static std::uint64_t epoch(const void* pointer) noexcept { return static_cast<const Fake*>(pointer)->stream; }
        static void offer(void* pointer, std::uint64_t epoch, std::uint64_t, Payload payload) noexcept {
            const auto& f = *static_cast<const Fake*>(pointer);
            if (f.stream == epoch) f.events.at(f.count++) = identify(payload);
        }
    } f;
    QualifiedPresenceTap tap;
    tap.attach(&f, Fake::epoch, Fake::offer);
    tap.update(1, true, false, false);
    tap.update(2, false, true, false);
    check(!f.count, "disabled stream cannot prime or publish");
    f.stream = 1;
    tap.update(3, false, true, false);
    tap.update(4, true, false, true);
    check(!f.count, "empty after opt-in and recovered Return do not manufacture events");
    tap.update(5, false, true, false);
    tap.update(6, true, false, false); // raw occupied is never an accepted Return
    tap.update(7, false, false, false); // ambiguous or the still-running hold
    check(f.count == 1 && f.events[0] == EventName::PresenceAway, "first true Away must wait for a held Return");
    tap.update(8, true, false, true);
    tap.update(9, false, true, false);
    tap.reset_source();
    tap.update(10, true, false, true); // reconnect rearm, not same episode
    check(f.count == 3 && f.events[1] == EventName::PresenceReturn && f.events[2] == EventName::PresenceAway,
          "one genuine Return and no Return across source reset");
    f.stream = 2;
    tap.update(11, false, true, false);
    check(f.count == 3, "new owner epoch cannot borrow old baseline");
    tap.update(12, true, false, false, 10);
    tap.update(13, false, true, false, 10);
    tap.update(23, true, false, true, 10); // Exact stale boundary breaks the episode.
    check(f.count == 4 && f.events[3] == EventName::PresenceAway, "stale held return must not cross the gap");
}

static void source_loss_retires_independent_stream_before_queued_events() {
    pressense::DesktopBridge live(true, true);
    live.configure_developer(10);
    fresh_developer_scope(live, 19);
    live.offer_developer(10, 20, ConfirmedPresence{Direction::away});
    live.event(21, pressense::Link::lost);
    live.offer_developer(10, 22, ConfirmedPresence{Direction::returning});
    std::ostringstream output;
    live.drain(output);
    check(output.str() == "PSE0 10 retired\n", "a lost source retires old event data even with PS2 unsubscribed");
    live.configure_developer(10);
    fresh_developer_scope(live, 19);
    check(live.developer_stream_epoch() == 0, "the producer cannot reopen the expired owner scope");
    pressense::DesktopBridge candidate(true, true);
    candidate.configure_developer(11);
    candidate.event(23, pressense::Link::attached); // first attach permits pending scope
    candidate.event(24, pressense::Link::attached); // replacement before first sample retires it
    std::ostringstream replaced;
    candidate.drain(replaced);
    check(replaced.str() == "PSE0 11 retired\n", "replacement must discard pending readiness");
    pressense::DesktopBridge replacement(true, true);
    replacement.configure_developer(12);
    fresh_developer_scope(replacement, 25);
    replacement.offer_developer(12, 25, ConfirmedPresence{Direction::away});
    replacement.retire_developer();
    replacement.offer_developer(12, 26, ConfirmedPresence{Direction::returning});
    std::ostringstream policy_changed;
    replacement.drain(policy_changed);
    check(policy_changed.str() == "PSE0 12 retired\n", "policy change must discard both ready and queued rows");
}
static void developer_late_owner_open_cannot_cross_native_session_or_power_boundary() {
    for (bool suspend : {false, true}) {
        pressense::DesktopBridge live(true, true);
        live.event(10, pressense::Link::attached);
        live.retire_developer(); // Win32 lock or suspend, before pipe handles the old E.
        if (suspend) live.event(11, pressense::Link::hold);
        live.retire_developer(); // Win32 unlock or resume.
        live.event(12, pressense::Link::resumed);
        live.developer_request("E 13"); // First E from the old grant decoded too late.
        struct Dry final : pressense::Display {
            bool shade(pressense::Shade) override { return true; }
        } monitor;
        pressense::Agent observer(pressense::Config{}, monitor);
        (void)live.frame(14, observer, pressense::Sample{});
        live.offer_developer(13, 14, ConfirmedPresence{Direction::away});
        std::ostringstream output;
        live.drain(output);
        check(output.str().empty() && !live.developer_stream_epoch(), "no readiness after a native pre-E boundary");
    }
}
int main() {
#ifdef _WIN32
    static_assert(valid_revoke_nonce(L"0123456789abcdef0123456789abcdef"));
    static_assert(!valid_revoke_nonce(L"0123456789abcdef0123456789abcdeF"));
    static_assert(!valid_revoke_nonce(L"Global\\OtherObject"));
#endif
    developer_late_owner_open_cannot_cross_native_session_or_power_boundary();
    source_loss_retires_independent_stream_before_queued_events();
    static_assert(live_suffix("config", "--telemetry", true).count == 1);
    static_assert(!live_suffix("config", "--telemetry", true).developer);
    static_assert(live_suffix("--developer-events-v1", "--telemetry", true).developer);
    static_assert(!live_suffix("--developer-events-v1", "--telemetry", false).allowed);
    static_assert(!live_suffix("config", "--developer-events-v1", true).allowed);
    static_assert(!live_suffix("--developer-events-v1", "config", true).developer);
    qualified_source_tap_requires_same_episode_held_return();
    source_bound_observer_order_and_isolation();
    private_developer_requests();
    bridge_without_telemetry();
    wire_protocol();
    static_assert(descriptors.size() == 3);
    static_assert(descriptors.front().declared(Surface::developer));
    constexpr Descriptor asymmetric{EventName::PresenceAway, "fixture", 0b10101};
    static_assert(asymmetric.declared(Surface::settings) && !asymmetric.declared(Surface::cli_read) &&
                  asymmetric.declared(Surface::mcp_read) && !asymmetric.declared(Surface::developer) &&
                  asymmetric.declared(Surface::webhook));
    static_assert(action_name(DisplayAction::ShadeRestore) == "shade_restore");
    check(wire_record({1, 2, 3, WillDispatch{DisplayAction::Wake, Trigger::early_evidence, Scope::session}}, 0) ==
          "PSE1 1 2 3 0 display.action.will_run wake early_evidence session\n", "wake metadata is scalar");
    check(wire_record({1, 3, 3, WillDispatch{DisplayAction::ShadeRestore, Trigger::policy, Scope::individual_output}}, 0) ==
          "PSE1 1 3 3 0 display.action.will_run shade_restore policy output\n", "shade output scope is redacted");
    qualified_presence();
    priority_isolation_and_fifo();
    disabled_and_age();
    simultaneous_offers();
}
