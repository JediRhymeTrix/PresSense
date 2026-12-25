#include <random>
#include "camera_windows.hpp"
#include "desktop_bridge.hpp"
#include "display_groups.hpp"
#include "monitor_input.hpp"
#include "calibration.hpp"
#include "session.hpp"
#include "recording.hpp"
#include "calibrated_capture_proof.hpp"

#include <windows.h>
#include <algorithm>
#include <array>
#include <cwchar>
#include <cstring>
#include <iomanip>
#include <iostream>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

#include "lab.hpp"
#include "lab_devices.hpp"
namespace {

using namespace pressense;

[[noreturn]] void system_error(const char* action) {
    throw std::runtime_error(std::string(action) + " (Win32 " + std::to_string(GetLastError()) + ")");
}

struct Handle {
    HANDLE value;
    explicit Handle(HANDLE handle) : value(handle) {}
    ~Handle() { if (value && value != INVALID_HANDLE_VALUE) CloseHandle(value); }
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
};

}
#include "lab_radar.hpp"
namespace {
struct Control {
    bool dismiss_shade = false;
    bool quit = false;
    bool changed_display = false;
    bool removed = false;
    bool acquire = true;
    bool locked = false;
    bool lock_changed = false;
    bool inactive = false;
    bool console_changed = false;
    bool suspended = false;
    bool manual = false;
    bool manual_boundary = false;
    bool suspended_boundary = false;
    bool reset = false;
    bool reload = false;
    bool feature_reload = false;
    SessionPowerEvents display_events;
    bool status = false;
    bool calibrate = false;

    bool paused() const { return inactive || suspended || manual; }
};
DWORD timeout(const DisplayFleet& agent, const std::optional<Calibration>& calibration) {
    auto deadline = agent.deadline();
    if (calibration && (!deadline || calibration->deadline() < *deadline)) {
        deadline = calibration->deadline();
    }
    if (!deadline) return INFINITE;
    const auto now = GetTickCount64();
    return static_cast<DWORD>(*deadline > now ? *deadline - now : 0);
}

} // namespace
int live(const char* port, const char* config_path, const char* monitor_path, const char* group_path, pressense::DesktopBridge& bridge) {
    const auto device_path = port_path(port);

    const auto system_reduced_motion = [] { return lab::get("motion", "normal") == "reduced"; };
    auto config = bind_wake_route(read_config(config_path), port);
    std::unique_ptr<Serial> serial;
    Control controls;
    std::string last_power;
    auto topology = lab::get("display", "normal");
    auto activity = lab::get("activity", "0");
    auto escape = lab::get("escape", "0");
    bool attached = wire.available();
    bool replacement = wire.replacement();
    controls.acquire = attached;
    NativeDisplay display(monitor_path, !bridge.enabled());
    NativePresenceActions power(nullptr, controls.inactive);
    power.allow_software_shade(config.away_action == AwayAction::software_shade);
    PresenceActions actions(config.power, power);
    WindowsCameraProbe camera;
    DisplayFleet agent(config, display, group_path ? read_display_groups(group_path) : std::vector<DisplayBinding>{},
        [&](const char* id) { return std::make_unique<NativeDisplay>(id, !bridge.enabled()); },
        system_reduced_motion(), &actions, &power, monitor_path, &camera,
        [&](Millis time, CameraPhase phase, CameraResult verdict, Millis elapsed) {
            if (bridge.enabled()) bridge.camera(time, phase, verdict, elapsed);
            else std::cout << "camera " << name(phase) << ' ' << name(verdict) << ' ' << elapsed << "ms" << std::endl;
        });
    struct Commands {
        std::mutex mutex;
        std::vector<char> queue;
    };
    auto commands = std::make_shared<Commands>();
    bridge.on_control([commands](char command) {
        std::lock_guard guard(commands->mutex);
        commands->queue.push_back(command);
    });
    SensorSession sensor(agent);
    std::uint64_t generation = 0;
    std::uint64_t learned_policy_epoch = 0;
    calibrated::NativeLearnedAttach learned_probe;
    std::optional<std::uint64_t> learned_frames_epoch;
    bool recover_learned_stale = false;
    std::string_view learned_summary;
    const auto forget_learned = [&] {
        learned_probe.detach();
        learned_frames_epoch.reset();
        recover_learned_stale = false;
        agent.invalidate_learned();
    };
    const auto can_reuse_proof = [&](const Config& candidate) {
        return serial && serial->health_transport_trusted() && !serial->health_signal() &&
            learned_probe.matches_verified_source(candidate.calibration, port, generation);
    };
    const auto invalidate_policy_epoch = [&] {
        learned_frames_epoch.reset();
        recover_learned_stale = false;
        agent.invalidate_learned();
        if (learned_policy_epoch != UINT64_MAX) ++learned_policy_epoch;
    };
    const auto trace_learned = [&] {
        const auto label = learned_probe.status();
        if (label != learned_summary) {
            learned_summary = label;
            if (!label.empty()) std::cerr << "PresSense calibration: " << label << '\n';
        }
    };
    const auto release = [&] {
        forget_learned();
        sensor.disconnect(GetTickCount64());
        bridge.event(GetTickCount64(), Link::lost);
        serial.reset();
    };
    const auto acquire = [&] {
        try {
            serial = std::make_unique<Serial>(device_path);
        } catch (const std::exception& error) {
            if (!bridge.enabled()) std::cerr << error.what() << ". Waiting for the selected COM port.\n";
            return;
        }
        generation = sensor.connect(GetTickCount64(), port);
        if (learned_policy_epoch != UINT64_MAX) ++learned_policy_epoch;
        if (config.calibration.candidate && !agent.learned_supported())
            std::cerr << "PresSense calibration: this display policy or selected route requires legacy detection.\n";
        if (agent.learned_supported()) {
            const auto nonce = []() -> std::optional<calibrated::NativeLearnedAttach::Nonce> {
                try {
                    std::random_device source;
                    std::uniform_int_distribution<unsigned> nibble(0, 15);
                    calibrated::NativeLearnedAttach::Nonce value{};
                    for (auto& c : value) c = "0123456789abcdef"[nibble(source)];
                    return value;
                } catch (...) { return std::nullopt; }
            };
            const auto now = GetTickCount64();
            learned_probe.attach(config.calibration, port, generation, now, nonce,
                [&](auto request) { return serial->begin_health_request(request, now); });
        }
        bridge.event(GetTickCount64(), Link::attached);
        if (!bridge.enabled()) std::cout << "Sensor attached\n";
    };
    std::optional<Calibration> calibration;
    std::optional<DWORD> shade_input;
    const auto dismiss_on_activity = [&] {
        if (!agent.software_shading() || !config.shade_dismiss_input) {
            shade_input.reset();
            return;
        }
        const auto observed = lab::get("activity", "0");
        if (shade_input && activity != observed) {
            agent.escape_software_shade(GetTickCount64());
            shade_input.reset();
        } else {
            shade_input = 1;
        }
        activity = observed;
    };
    State previous = State::unknown;
    const auto trace_state = [&] {
        if (bridge.enabled()) return;
        if (agent.presence().state() != previous) {
            previous = agent.presence().state();
            std::cout << name(previous) << " " << name(agent.presence().reason()) << std::endl;
        }
    };
    const auto feed = [&](std::span<const std::uint8_t> bytes) {
        if (controls.paused() || !sensor.begin_batch(generation, GetTickCount64())) return;
        if (serial->take_health_write_failure()) {
            learned_probe.write_failed(generation);
            learned_frames_epoch.reset();
            recover_learned_stale = false;
            agent.invalidate_learned();
        }
        if (!serial->health_transport_trusted())
            throw std::runtime_error("USB timeout restoration unverified; retiring serial session");
        if (agent.take_learned_stale_rebind() && learned_frames_epoch) {
            learned_frames_epoch.reset();
            if (learned_policy_epoch != UINT64_MAX) ++learned_policy_epoch;
            recover_learned_stale = true;
        }
        const auto attested = learned_frames_epoch;
        const bool waiting_for_final_write = serial->health_signal() != nullptr;
        const auto previously_proven = learned_probe.attested_epoch();
        learned_probe.observe(generation, GetTickCount64(), bytes);
        if (!attested) {
            const auto bound = calibrated::bind_verified_windows_policy(learned_probe,
                config.calibration, port, generation, learned_policy_epoch, waiting_for_final_write,
                [&](auto policy_epoch) {
                    return agent.bind_learned(GetTickCount64(), policy_epoch, recover_learned_stale);
                });
            if (bound) {
                // Neither an earlier frame in this batch nor a parser remainder
                // may become the first learned observation.
                sensor.flush();
                learned_frames_epoch = bound;
                recover_learned_stale = false;
                return;
            }
            if (!previously_proven && learned_probe.attested_epoch()) sensor.flush();
        }
        for (const auto byte : bytes) {
            if (const auto sample = sensor.decode(generation, byte)) {
                const auto now = GetTickCount64();
                if (calibration) calibration->observe(now, *sample);
                else {
                    dismiss_on_activity();
                    if (attested) agent.observe_verified(now, *sample, *attested);
                    else agent.observe(now, *sample);
                    dismiss_on_activity();
                    bridge.frame(now, agent, *sample,
                        config.calibration.status != calibrated::ProfileStatus::absent ||
                        agent.learned_mode() != calibrated::LearnedController::Mode::legacy);
                }
                trace_state();
            }
        }
    };

    if (!bridge.enabled()) std::cout << (config.away_action == AwayAction::software_shade ?
        "Custom overlay (wake request requires all active displays)" : (!config.wake_route_port.empty() && (monitor_path || group_path) &&
        config.away_action == AwayAction::sleep) ? "Display sleep/wake policy" : "OS idle fallback")
              << ". Ctrl+Alt+F8 calibrate, F9 pause, F10 reload, F11 status. Ctrl+C exits.\n";
    try {
        for (;;) {
            controls.quit = bridge.stopping();
            {
                std::lock_guard guard(commands->mutex);
                for (const auto command : commands->queue) {
                    if (command == 'C') controls.feature_reload = true;
                    else {
                        controls.manual = command == 'P';
                        controls.manual_boundary = true;
                        controls.reset = true;
                    }
                }
                commands->queue.clear();
            }
            const auto plugged = wire.available();
            const bool next_replacement = wire.replacement();
            if (plugged != attached || replacement != next_replacement) {
                controls.removed = serial != nullptr;
                controls.acquire = plugged;
                attached = plugged;
                replacement = next_replacement;
            }
            const auto session = lab::get("session", "unlocked");
            const bool inactive = session == "inactive";
            const bool locked = session == "locked";
            const bool suspended = session == "suspended";
            if (controls.inactive != inactive) {
                controls.inactive = inactive;
                controls.console_changed = controls.reset = true;
            }
            if (controls.suspended != suspended) {
                controls.suspended = suspended;
                controls.suspended_boundary = controls.reset = true;
            }
            if (controls.locked != locked) {
                controls.locked = locked;
                controls.lock_changed = true;
            }
            const auto next_display = lab::get("display", "normal");
            if (next_display != topology) {
                topology = next_display;
                controls.display_events.topology_changed();
                controls.changed_display = true;
            }
            const auto next_power = lab::get("power", "on");
            if (next_power != last_power) {
                last_power = next_power;
                controls.display_events.observe(next_power == "on" ? 1u : next_power == "dim" ? 2u :
                    next_power == "off" ? 0u : 0xffffffffu);
            }
            const auto next_escape = lab::get("escape", "0");
            if (next_escape != escape) {
                escape = next_escape;
                controls.dismiss_shade = true;
            }
            if (controls.console_changed) {
                controls.console_changed = false;
                forget_learned();
                controls.display_events = {};
                agent.relinquish_sleep(); // Relinquish old ownership even on a batched reconnect.
                agent.dismiss_software_shade(GetTickCount64());
            }
            if (controls.quit) {
                bridge.on_control({});
                bridge.on_stop({});
                release();
                return 0;
            }
            if (controls.inactive || controls.suspended) {
                controls.display_events = {};
            }
            if (serial) serial->service_health_write();
            agent.session_power_events(controls.display_events, true);
            if (controls.dismiss_shade) {
                controls.dismiss_shade = false;
                if (controls.reset || controls.lock_changed || controls.changed_display || controls.removed ||
                    controls.locked || controls.paused()) agent.dismiss_software_shade(GetTickCount64());
                else agent.escape_software_shade(GetTickCount64());
            }
            if (controls.removed) {
                release();
                calibration.reset();
                controls.removed = false;
                controls.acquire = true;
                trace_state();
            }
            if (controls.display_events.take_wake()) {
                agent.display_woke();
            }
            if (controls.changed_display) {
                forget_learned();
                agent.reset(GetTickCount64(), Reason::display_changed);
                bridge.event(GetTickCount64(), controls.paused() ? Link::hold : serial ? Link::resumed : Link::lost);
                sensor.flush();
                if (serial) {
                    try { serial->purge(); } catch (const std::exception&) { release(); }
                }
                controls.changed_display = false;
                trace_state();
            }
            if (controls.lock_changed) {
                if (!controls.locked) {
                    // A normal OS unlock resets logical evidence. Keep only
                    // already-proven source identity on this same live handle.
                    if (can_reuse_proof(config)) {
                        invalidate_policy_epoch();
                        sensor.flush();
                        try { serial->purge(); } catch (const std::exception&) { release(); }
                    } else forget_learned();
                }
                agent.session_locked(GetTickCount64(), controls.locked);
                calibration.reset();
                controls.lock_changed = false;
                trace_state();
            }
            if (controls.reset) {
                const bool retain = controls.manual_boundary && !controls.suspended_boundary &&
                    !controls.inactive && serial && serial->health_transport_trusted() &&
                    !serial->health_signal() && learned_probe.matches_verified_source(config.calibration, port, generation);
                controls.manual_boundary = controls.suspended_boundary = false;
                if (retain) {
                    learned_frames_epoch.reset();
                    recover_learned_stale = false;
                    agent.invalidate_learned();
                    if (!controls.paused() && learned_policy_epoch != UINT64_MAX) ++learned_policy_epoch;
                } else forget_learned();
                calibration.reset();
                if (controls.manual) agent.manual_pause(GetTickCount64(), true);
                else agent.pause(GetTickCount64(), controls.paused());
                bridge.event(GetTickCount64(), agent.paused() ? Link::hold : serial ? Link::resumed : Link::lost);
                trace_state();
                sensor.flush();
                if (serial) {
                    try { serial->purge(); } catch (const std::exception&) { release(); }
                }
                if (!controls.paused()) controls.acquire = true;
                controls.reset = false;
                if (!bridge.enabled()) std::cout << (agent.paused() ? "paused\n" : "resumed\n");
            }
            if (controls.acquire && attached && !controls.paused()) {
                controls.acquire = false;
                if (!serial) acquire();
            }
            if (controls.feature_reload) {
                controls.feature_reload = false;
                try {
                    const auto candidate = bind_wake_route(read_config(config_path), port);
                    const bool changed = config.camera != candidate.camera || config.power != candidate.power ||
                        config.away_action != candidate.away_action;
                    if (changed) {
                        if (can_reuse_proof(candidate)) {
                            invalidate_policy_epoch();
                            sensor.flush();
                            try { serial->purge(); } catch (const std::exception&) { release(); }
                        } else forget_learned();
                        if (config.away_action != candidate.away_action)
                            power.allow_software_shade(candidate.away_action == AwayAction::software_shade);
                        config.camera = candidate.camera;
                        config.power = candidate.power;
                        config.away_action = candidate.away_action;
                    }
                    agent.controls(GetTickCount64(), candidate);
                } catch (const std::exception&) {}
            }
            if (controls.reload) {
                controls.reload = false;
                try {
                    auto candidate = bind_wake_route(read_config(config_path), port);
                    if (can_reuse_proof(candidate)) {
                        invalidate_policy_epoch();
                        sensor.flush();
                        try { serial->purge(); } catch (const std::exception&) { release(); }
                    } else forget_learned();
                    power.allow_software_shade(candidate.away_action == AwayAction::software_shade);
                    agent.reconfigure(GetTickCount64(), candidate, system_reduced_motion());
                    config = candidate;
                    calibration.reset();
                    trace_state();
                    if (!bridge.enabled()) std::cout << "config reloaded\n";
                } catch (const std::exception& error) {
                    if (!bridge.enabled()) std::cerr << "config unchanged. " << error.what() << '\n';
                }
            }
            if (!bridge.enabled() && controls.calibrate) {
                controls.calibrate = false;
                if (calibration) {
                    calibration.reset();
                    std::cout << "calibration canceled\n";
                } else if (!controls.paused()) {
                    agent.reset(GetTickCount64(), Reason::paused);
                    calibration.emplace(GetTickCount64(), config);
                    std::cout << "Clear the desk zone in 5 seconds. Sampling follows for 20 seconds.\n";
                }
            }
            if (calibration) {
                const auto result = calibration->result(GetTickCount64());
                if (result != Calibration::Result::waiting) {
                    if (result == Calibration::Result::complete) {
                        const auto [motion, still] = calibration->suggestions();
                        const auto print = [](const char* label, const Thresholds& bank) {
                            std::cout << label << '=';
                            for (std::size_t gate = 0; gate < bank.size(); ++gate) {
                                if (gate != 0) std::cout << ',';
                                std::cout << bank[gate];
                            }
                            std::cout << '\n';
                        };
                        std::cout << "Suggested empty-desk thresholds. Edit and reload to apply.\n";
                        print("motion", motion);
                        print("still", still);
                    } else {
                        std::cout << "Calibration ended early because sensor data was incomplete.\n";
                    }
                    calibration.reset();
                }
            }
            if (!bridge.enabled() && controls.status) {
                controls.status = false;
                if (agent.wake_blocked()) std::cout << "Sleep recovery blocked: console or display scope unverified. Use ordinary input.\n";
                if (const auto basis = agent.last_wake_basis()) {
                    std::cout << "Last wake request power evidence: "
                              << (*basis == SessionDisplay::unsubscribed ? "unknown fallback (no subscription)" :
                                  *basis == SessionDisplay::unknown ? "unknown fallback (no usable event)" :
                                  *basis == SessionDisplay::off ? "reported off" :
                                  *basis == SessionDisplay::dim ? "reported dim" : "reported on")
                              << ". Panel illumination unverified.\n";
                }
                if (config.away_action == AwayAction::software_shade) {
                    const auto result = agent.last_custom_wake();
                    std::cout << "Custom overlay " << (agent.software_shading() ? "active" : "inactive")
                              << ", last wake: " << (result == CustomWake::already_on ? "session reported lit" :
                                  result == CustomWake::requested ? "requested, panel unverified" :
                                  result == CustomWake::failed ? "request failed or unconfirmed" :
                                  result == CustomWake::suppressed ? "suppressed" : "none") << '\n';
                }
                std::cout << name(agent.presence().state()) << " "
                          << name(agent.presence().reason()) << " margin="
                          << agent.presence().margin() << (agent.paused() ? " paused" : "")
                          << (calibration ? " calibrating" : "") << '\n';
            }
            dismiss_on_activity();
            agent.tick(GetTickCount64());
            dismiss_on_activity();
            trace_state();

            try {
                if (serial && serial->take_health_write_failure()) {
                    learned_probe.write_failed(generation);
                    learned_frames_epoch.reset();
                    recover_learned_stale = false;
                    agent.invalidate_learned();
                }
                learned_probe.tick(GetTickCount64());
                trace_learned();
                if (serial && !serial->health_transport_trusted()) {
                    throw std::runtime_error("USB timeout restoration unverified; retiring serial session");
                }
                if (serial && !serial->pending() && !controls.paused()) {
                    if (const auto bytes = serial->begin()) {
                        feed(*bytes);
                        continue;
                    }
                }
                std::array<HANDLE, 3> events{};
                const bool serial_pending = serial && serial->pending();
                DWORD count = 0;
                if (serial && serial->health_signal()) events[count++] = serial->health_signal();
                const DWORD read_index = count;
                if (serial_pending) events[count++] = serial->signal();
                if (const auto pending = camera.signal()) events[count++] = pending;
                auto wait = timeout(agent, calibration);
                if (const auto deadline = learned_probe.deadline()) {
                    const auto now = GetTickCount64();
                    wait = std::min<DWORD>(wait, static_cast<DWORD>(*deadline > now ? *deadline - now : 0));
                }
                if (serial) wait = serial->health_wait(wait);
                wait = std::min<DWORD>(40, wait);
                if (!count) {
                    std::this_thread::sleep_for(std::chrono::milliseconds(wait));
                    continue;
                }
                const auto result = WaitForMultipleObjects(count, events.data(), FALSE, wait);
                if (result == WAIT_FAILED) system_error("waiting for station events");
                if (serial_pending && result == WAIT_OBJECT_0 + read_index && !bridge.stopping())
                    feed(serial->finish());
            } catch (const std::exception& error) {
                if (!serial) throw;
                release();
                calibration.reset();
                trace_state();
                if (!bridge.enabled()) std::cerr << error.what() << ". Waiting for USB re-enumeration.\n";
            }
        }
    } catch (...) {
        bridge.on_stop({});
        release();
        throw;
    }
}

int record_serial(const char* port) {
    const auto path = port_path(port);
    auto serial = std::make_unique<Serial>(path);
    std::cerr << "Recording. Enter lean, away, blip, return, sit, or stop. Start seated.\n";
    RecordingRun run(std::cout);
    run.recording.link(0, true);
    while (run.running()) {
        if (!serial) {
            std::this_thread::sleep_for(std::chrono::milliseconds(250));
            if (!run.running()) break;
            try { serial = std::make_unique<Serial>(path); }
            catch (const std::runtime_error&) { continue; }
            run.recording.link(run.now(), true);
        }
        try {
            if (!serial->pending()) {
                if (const auto data = serial->begin()) {
                    run.recording.ingest(run.now(), *data);
                    continue;
                }
            }
            const auto event = WaitForSingleObject(serial->signal(), 100);
            if (event == WAIT_TIMEOUT) continue;
            if (event != WAIT_OBJECT_0) system_error("waiting for USB data");
            run.recording.ingest(run.now(), serial->finish());
        } catch (const std::runtime_error&) {
            run.recording.link(run.now(), false);
            serial.reset();
        }
    }
    serial.reset();
    run.recording.finish(run.now());
    return 0;
}

// This runs on the already-owned exclusive Serial object. It never opens,
// resets or purges a device. A new connection must use a new nonce and proof.
static bool verify_capture_handle(Serial& serial, const char* port, const char* board,
                                  const char* firmware, const pressense::DesktopBridge* preview) {
    using pressense::calibrated::OwnedCaptureProof;
    std::array<char, 8> nonce{};
    std::random_device random;
    std::uniform_int_distribution<unsigned> nibble(0, 15);
    for (char& c : nonce) c = "0123456789abcdef"[nibble(random)];
    constexpr std::uint64_t epoch = 1; // one handle and one proof in this process
    const auto started = GetTickCount64();
    OwnedCaptureProof proof({port, port, board, firmware, epoch},
                            std::string_view(nonce.data(), nonce.size()), started);
    const auto request = proof.request(epoch, started);
    if (!request || !serial.begin_health_request(*request, started)) return false;
    while (proof.state() == OwnedCaptureProof::State::verifying && (!preview || !preview->stopping())) {
        const bool failed = serial.take_health_write_failure() || !serial.health_transport_trusted();
        proof.service(epoch, GetTickCount64(), failed ? OwnedCaptureProof::WriteStatus::failed :
            serial.health_signal() ? OwnedCaptureProof::WriteStatus::pending : OwnedCaptureProof::WriteStatus::complete);
        if (proof.state() != OwnedCaptureProof::State::verifying) break;
        if (!serial.pending()) {
            if (const auto data = serial.begin()) {
                (void)proof.receive(epoch, GetTickCount64(), *data);
                continue;
            }
        }
        const auto ready = WaitForSingleObject(serial.signal(), serial.health_wait(25));
        if (ready == WAIT_TIMEOUT) continue;
        if (ready != WAIT_OBJECT_0) system_error("waiting for verified radar data");
        (void)proof.receive(epoch, GetTickCount64(), serial.finish());
    }
    return proof.state() == OwnedCaptureProof::State::ready;
}

int record_serial_verified(const char* port, const char* board, const char* firmware,
                           pressense::DesktopBridge* preview) {
    using namespace pressense;
    if (!calibrated::RadarHealthProbe::supports_route({port, port, board, firmware, 1})) {
        std::cerr << "The selected bridge metadata cannot be verified for learned capture.\n";
        return 2;
    }
    Serial serial(port_path(port));
    if (!verify_capture_handle(serial, port, board, firmware, preview)) {
        std::cerr << "Could not verify the selected bridge board, firmware and fresh radar reports.\n";
        return 2;
    }
    const auto read_batch = [&](auto&& consume, unsigned long wait_ms = 100) {
        if (!serial.pending()) {
            if (const auto data = serial.begin()) { consume(*data); return; }
        }
        const auto event = WaitForSingleObject(serial.signal(), wait_ms);
        if (event == WAIT_TIMEOUT) return;
        if (event != WAIT_OBJECT_0) system_error("waiting for verified radar data");
        consume(serial.finish());
    };
    if (preview) {
        // This endpoint has no Display, camera, power policy or control sink.
        struct PreviewReading {
            Presence state{Config{}};
            const Presence& presence() const { return state; }
            bool paused() const { return false; }
            bool display_ok() const { return false; }
        } view;
        RadarParser parser;
        // The proof batch is discarded. Bound startup independently of proof
        // and normal streaming, including silent or malformed reads.
        const auto verified_at = GetTickCount64();
        constexpr std::uint64_t first_report_ms = 1500;
        bool awaiting_first = true;
        preview->event(verified_at, Link::attached);
        try {
            while (!preview->stopping()) {
                const auto now = GetTickCount64();
                const auto elapsed = now - verified_at;
                if (awaiting_first && elapsed >= first_report_ms) {
                    preview->event(now, Link::lost);
                    std::cerr << "Verified bridge, but no fresh preview report within 1500 ms. Check radar power and UART, then validate again.\n";
                    return 2;
                }
                const auto wait_ms = awaiting_first
                    ? static_cast<unsigned long>(std::min<std::uint64_t>(100, first_report_ms - elapsed))
                    : 100UL;
                read_batch([&](const auto bytes) {
                    const auto received = GetTickCount64();
                    if (preview->stopping() || (awaiting_first &&
                        (received <= verified_at || received - verified_at >= first_report_ms))) return;
                    for (const auto byte : bytes) {
                        if (const auto report = parser.push(byte)) {
                            const auto at = GetTickCount64();
                            if (preview->stopping() || (awaiting_first && at - verified_at >= first_report_ms)) return;
                            view.state.observe(at, report->sample);
                            if (preview->preview_frame(at, view, report->sample, verified_at,
                                    first_report_ms, awaiting_first, [] { return GetTickCount64(); })) {
                                awaiting_first = false;
                            }
                        }
                    }
                }, wait_ms);
            }
        } catch (const std::runtime_error&) {
            preview->event(GetTickCount64(), Link::lost);
            throw;
        }
        return 0;
    }
    // Keep the file empty until same-handle verification succeeds. Receipt of
    // the flush is how the desktop starts its own operator countdown.
    RecordingRun run(std::cout);
    run.recording.link(0, true);
    std::cout.flush();
    if (!std::cout) return 2;
    while (run.running()) {
        read_batch([&](const auto bytes) { run.recording.ingest(run.now(), bytes); });
    }
    run.recording.finish(run.now());
    return 0;
}
