#include "session.hpp"
#include "recording.hpp"
#include "desktop_bridge.hpp"
#include "developer_launch.hpp"
#include "display_groups.hpp"
#ifdef __APPLE__
#include "camera_mac.hpp"
#elif defined(_WIN32)
#include "camera_windows.hpp"
#elif defined(__linux__)
#include "linux_host.hpp"
#include "linux_camera.hpp"
#endif

#include <algorithm>
#include <charconv>
#include <csignal>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>

#if defined(_WIN32) || defined(__APPLE__) || defined(__linux__)
int live(const char* port, const char* config, const char* monitor, const char* groups, pressense::DesktopBridge& bridge);
int monitors();
int monitor_timings();
#endif
#ifdef _WIN32
int screensaver_status();
int record_serial_verified(const char* port, const char* board, const char* firmware, pressense::DesktopBridge* preview);
int probe_monitor(const char* monitor);
int monitor_input(const char* monitor, const char* requested, bool cycle = false);
#endif

int preview_preset(const char* profile);
int preview_strip(const char* profile);
int edit_preset(const char* profile, const char* output);

namespace {

using namespace pressense;

class MockDisplay : public Display {
public:
    bool shade(Shade shade) override {
        if (record_steps || shade.opacity == 0 || shade.opacity == ceiling) {
            std::cout << now << " shade=" << shade.opacity;
            if (shade.coverage != 1000) std::cout << " coverage=" << shade.coverage;
            std::cout << '\n';
        }
        return true;
    }

    Millis now = 0;
    int ceiling = 0;
    bool record_steps = false;
};

class ReplayActions final : public ActionBackend, public DisplayPower {
public:
    explicit ReplayActions(const Millis& now) : now_(now) {}
    bool set(IdleRequest kind, bool enabled) override {
        std::cout << now_ << " idle-" << (kind == IdleRequest::display ? "display" : "system")
                  << ' ' << (enabled ? "hold" : "release") << '\n';
        return true;
    }
    bool supports_lock() const override { return true; }
    bool lock_session() override {
        std::cout << now_ << " simulated-lock\n";
        return true;
    }
    bool supports_sleep(std::span<const std::string> selected) const override {
        return selected.size() == 1 && selected.front() == "replay";
    }
    bool supports_software_shade() const override { return true; }
    bool sleep_displays() override {
        std::cout << now_ << " simulated-display-sleep\n";
        return true;
    }
    bool wake_displays() override {
        std::cout << now_ << " simulated-display-wake\n";
        return true;
    }
private:
    const Millis& now_;
};

void trace(Millis now, const Presence& presence, State before) {
    if (presence.state() != before) {
        std::cout << now << " state=" << name(presence.state())
                  << " reason=" << name(presence.reason()) << '\n';
    }
}

int replay(const char* path, Config config, bool record_steps, bool desktop, bool record_actions, bool record_power) {
    std::ifstream file(path);
    if (!file) throw std::runtime_error("cannot open replay");

    MockDisplay display;
    display.ceiling = config.opacity;
    display.record_steps = record_steps;
    ReplayActions backend(display.now);
    PresenceActions actions(config.power, backend);
    if (record_power) config = bind_wake_route(std::move(config), "replay");
    else if (!record_steps) config.wake_route_port.clear();
    DisplayFleet agent(config, display, {}, {}, false, record_actions ? &actions : nullptr,
                       record_steps ? nullptr : &backend, record_power ? "replay" : nullptr);
    SensorSession sensor(agent);
    auto generation = sensor.connect(0);
    DesktopBridge bridge(desktop);
    Link last_link = Link::lost;
    const auto emit = [&](Millis now, Link event) {
        // EOF and repeated disconnect records can report the same loss.
        if (!desktop || (event == Link::lost && last_link == Link::lost)) return;
        last_link = event;
        bridge.event(now, event);
        bridge.drain(std::cout);
    };
    if (desktop) bridge.subscribe(1);
    emit(0, Link::attached);
    std::array<char, 2049> buffer{};
    std::size_t line = 0;
    constexpr Millis max_time = 86'400'000;
    while (file.getline(buffer.data(), buffer.size())) {
        ++line;
        const auto length = static_cast<std::size_t>(file.gcount()) - (file.eof() ? 0 : 1);
        auto data = std::string_view(buffer.data(), length);
        if (data.empty() || data.starts_with('#')) continue;
        if (data.ends_with('\r')) data.remove_suffix(1);
        if (data.empty()) continue;

        const auto split = data.find(' ');
        Millis time = 0;
        const auto malformed = [&] {
            return std::runtime_error("invalid replay input on line " + std::to_string(line));
        };
        if (split == data.npos) throw malformed();
        const auto result = std::from_chars(data.data(), data.data() + split, time);
        if (result.ec != std::errc{} || result.ptr != data.data() + split ||
            time < display.now || time > max_time) throw malformed();

        const auto event = data.substr(split + 1);
        while (const auto deadline = agent.deadline()) {
            if (*deadline >= time) break;
            const auto before = agent.presence().state();
            display.now = *deadline;
            agent.tick(display.now);
            trace(display.now, agent.presence(), before);
        }
        display.now = time;
        const auto before = agent.presence().state();
        if (event == "tick") {
            agent.tick(time);
        } else if (event == "disconnect") {
            sensor.disconnect(time);
            emit(time, Link::lost);
        } else if (event == "connect") {
            generation = sensor.connect(time);
            emit(time, Link::attached);
        } else if (event == "pause" || event == "resume") {
            sensor.flush();
            agent.pause(time, event == "pause");
            emit(time, event == "pause" ? Link::hold : Link::resumed);
        } else {
            if (event.empty() || event.size() % 2 != 0) throw malformed();
            sensor.begin_batch(generation, time); // replay timestamps are checked above and decode rejects disconnected handles
            for (std::size_t i = 0; i < event.size(); i += 2) {
                unsigned byte = 0;
                const auto end = event.data() + i + 2;
                const auto parsed = std::from_chars(event.data() + i, end, byte, 16);
                if (parsed.ec != std::errc{} || parsed.ptr != end) throw malformed();
                if (const auto sample = sensor.decode(generation, static_cast<std::uint8_t>(byte))) {
                    const auto prior = agent.presence().state();
                    agent.observe(time, *sample);
                    if (desktop) {
                        bridge.frame(time, agent, *sample);
                        bridge.drain(std::cout);
                    }
                    trace(time, agent.presence(), prior);
                }
            }
            const auto prior = agent.presence().state();
            agent.tick(time);
            trace(time, agent.presence(), prior);
            continue;
        }
        trace(time, agent.presence(), before);
    }
    if (!file.eof() || file.bad()) throw std::runtime_error("replay line too long or stream read failed");
    const auto before = agent.presence().state();
    agent.reset(display.now, Reason::finished);
    emit(display.now, Link::lost);
    trace(display.now, agent.presence(), before);
    return 0;
}

void usage() {
    std::cout <<
        "PresSense " PRESSENSE_VERSION "\n"
        "  pressense --version\n"
        "  pressense doctor [CONFIG]  (offline checks only)\n"
        "  pressense validate CONFIG\n"
#if defined(_WIN32) || defined(__linux__)
        "  pressense validate-learned CONFIG PORT --display ID | --display-groups FILE (offline)\n"
#endif
        "  pressense preview-strip CONFIG\n"
        "  pressense replay FILE [CONFIG] [--trace-power | --trace-actions | --trace-fade | --telemetry]\n"
#if defined(_WIN32) || defined(__APPLE__) || defined(__linux__)
        "  pressense record PORT  (explicit local export via stdout, type stop to finish)\n"
#endif
        "  pressense presets CONFIG [NEW_CONFIG]\n"
        "  pressense preview CONFIG\n"
        "  pressense display-plan CONFIG GROUPS [--global-only]\n"
#ifdef _WIN32
        "  pressense monitors\n"
        "  pressense monitor-timings (read-only configured target refresh)\n"
        "  pressense screensaver-status (read-only Windows settings)\n"
        "  pressense probe MONITOR_PATH\n"
        "  pressense monitor-inputs MONITOR_PATH\n"
        "  pressense monitor-input MONITOR_PATH HEX_CODE\n"
        "  pressense monitor-cycle MONITOR_PATH HEX,HEX[,HEX...]\n"
        "  pressense live COMn CONFIG [--display MONITOR_PATH | --display-groups FILE]\n"
#elif defined(__APPLE__)
        "  pressense monitors\n"
        "  pressense live auto|/dev/cu.PORT CONFIG [--display DISPLAY_UUID | --display-groups FILE]\n"
#elif defined(__linux__)
        "  pressense linux-probe | serial-ports | monitors\n"
        "  pressense cameras | camera-status | camera-self-test\n"
        "  pressense camera-test CAMERA_ID SENSITIVITY\n"
        "  pressense live auto|/dev/serial/by-id/ID CONFIG [--display WAYLAND_OUTPUT | --display-groups FILE]\n"
#endif
#if defined(_WIN32) || defined(__APPLE__)
        "  pressense cameras | camera-permission\n"
        "  pressense camera-test CAMERA_ID SENSITIVITY\n"
#ifdef _WIN32
        "  pressense camera-status | camera-self-test\n"
        "  pressense camera-test CAMERA_ID SENSITIVITY WAKE_SENSITIVITY  (one burst)\n"
#endif
#endif
        "  pressense --help\n"
        "Replay, previews and doctor never control displays. Live, monitor-input and monitor-cycle can affect hardware.\n";
}

} // namespace

int main(int argc, char** argv) {
    using namespace std::literals;
    try {
        if (argc == 2 && argv[1] == "--version"sv) {
            std::cout << "PresSense " PRESSENSE_VERSION "\n";
            return 0;
        }
        if ((argc == 2 || argc == 3) && argv[1] == "doctor"sv) {
            const auto config = argc == 3 ? read_config(argv[2]) : Config{};
            std::cout << "PresSense " PRESSENSE_VERSION " | Offline checks\n"
                      << (argc == 3 ? "Configuration valid" : "Built-in defaults")
                      << "\nAway policy: " << (config.away_action == AwayAction::sleep ? "display sleep requested" : "OS idle")
                      << "\nAbsence delay: " << config.absence_ms << " ms"
                      << "\nHeartbeat timeout: " << config.stale_ms << " ms\n"
                      << "Hardware was not accessed. In Devices & updates, open Radar setup and select Validate bridge & radar for a live check.\n";
            return 0;
        }
        if (argc == 2 && (argv[1] == "--help"sv || argv[1] == "-h"sv)) {
            usage();
            return 0;
        }
        if ((argc == 3 || argc == 4) && argv[1] == "presets"sv) {
            return edit_preset(argv[2], argc == 4 ? argv[3] : nullptr);
        }
#if defined(__APPLE__) || defined(_WIN32)
        if (argc == 2 && argv[1] == "cameras"sv) return camera_list();
        if (argc == 2 && argv[1] == "camera-permission"sv) return camera_permission();
#ifdef __APPLE__
        const bool snapshot = argc == 4 && argv[1] == "camera-snapshot"sv;
        if (argc == 4 && (snapshot || argv[1] == "camera-test"sv)) {
            const auto sensitivity = camera_sensitivity(argv[2], argv[3]);
            if (!sensitivity) return 2;
            if (snapshot) return camera_exit_code(camera_snapshot(argv[2], *sensitivity));
            return camera_exit_code(camera_test(argv[2], *sensitivity));
        }
#else
        if (argc == 2 && argv[1] == "camera-status"sv) return camera_status();
        if (argc == 2 && argv[1] == "camera-self-test"sv) return camera_self_test();
        if ((argc == 4 || argc == 5) && argv[1] == "camera-test"sv) {
            const auto sleep = camera_sensitivity(argv[2], argv[3]);
            const auto wake = camera_sensitivity(argv[2], argc == 5 ? argv[4] : argv[3]);
            if (!sleep || !wake) return 2;
            return camera_exit_code(camera_test(argv[2], *sleep, *wake));
        }
#endif
#endif
#ifdef __linux__
        if (argc == 2 && argv[1] == "cameras"sv) return linux_camera_list();
        if (argc == 2 && argv[1] == "camera-status"sv) return linux_camera_status();
        if (argc == 2 && argv[1] == "camera-self-test"sv) return linux_camera_self_test();
        if (argc == 4 && argv[1] == "camera-test"sv) {
            const auto sensitivity = camera_sensitivity(argv[2], argv[3]);
            return sensitivity ? camera_exit_code(linux_camera_test(argv[2], *sensitivity)) : 2;
        }
#endif
        if (argc == 3 && argv[1] == "preview"sv) return preview_preset(argv[2]);
        if (argc == 3 && argv[1] == "preview-strip"sv) return preview_strip(argv[2]);
        if (argc >= 2 && argv[1] == "validate-learned"sv) {
#if defined(_WIN32)
            constexpr auto platform = LearnedHostPlatform::windows;
#elif defined(__linux__)
            constexpr auto platform = LearnedHostPlatform::linux_kde;
#else
            constexpr auto platform = LearnedHostPlatform::unsupported;
#endif
            return validate_learned_command(std::span(argv + 2, static_cast<std::size_t>(argc - 2)),
                                             platform, std::cout, std::cerr);
        }
        if (argc == 3 && argv[1] == "validate"sv) { (void)read_config(argv[2]); return 0; }
        if ((argc == 4 || (argc == 5 && argv[4] == "--global-only"sv)) && argv[1] == "display-plan"sv) {
            const auto defaults = read_config(argv[2]);
            const auto bindings = read_display_groups(argv[3]);
            if (argc == 5 && std::any_of(bindings.begin(), bindings.end(), [](const auto& target) {
                return !target.group_profile.empty() || !target.display_profile.empty();
            })) {
                throw std::runtime_error("global-only display plan does not accept per-group or per-display profile overrides");
            }
            for (const auto& binding : bindings) {
                const auto config = display_config(binding, defaults, false);
                std::cout << binding.id << "  opacity=" << config.opacity
                          << "  animation=" << name(config.animation)
                          << "  away_ms=" << config.absence_ms << "  fade_ms=" << config.fade_ms << '\n';
            }
            return 0;
        }
        if (argc >= 3 && argc <= 5 && argv[1] == "replay"sv) {
            if (argc >= 4 && std::string_view(argv[3]).starts_with("--") &&
                (argc == 5 || (argv[3] != "--trace-fade"sv && argv[3] != "--telemetry"sv &&
                               argv[3] != "--trace-actions"sv && argv[3] != "--trace-power"sv))) {
                std::cerr << "pressense: expected one replay option after the optional config. See --help.\n";
                return 2;
            }
            const bool detailed = argv[argc - 1] == "--trace-fade"sv;
            const bool desktop = argv[argc - 1] == "--telemetry"sv;
            const bool actions = argv[argc - 1] == "--trace-actions"sv;
            const bool power = argv[argc - 1] == "--trace-power"sv;
            const auto fields = argc - ((detailed || desktop || actions || power) ? 1 : 0);
            if (fields == 3 || fields == 4) {
                const auto config = fields == 4 ? read_config(argv[3]) : Config{};
                return replay(argv[2], config, detailed, desktop, actions, power);
            }
        }
#ifdef _WIN32
        if (argc == 3 && argv[1] == "monitor-inputs"sv) return monitor_input(argv[2], nullptr);
        if (argc == 4 && argv[1] == "monitor-cycle"sv) return monitor_input(argv[2], argv[3], true);
        if (argc == 4 && argv[1] == "monitor-input"sv) return monitor_input(argv[2], argv[3]);
        if (argc == 3 && argv[1] == "probe"sv) return probe_monitor(argv[2]);
#endif
#ifdef __linux__
        if (argc == 2 && argv[1] == "linux-probe"sv) return pressense::linux_probe();
        if (argc == 2 && argv[1] == "serial-ports"sv) return pressense::linux_ports();
#endif
#if defined(_WIN32) || defined(__APPLE__) || defined(__linux__)
#ifdef _WIN32
        if (argc == 2 && argv[1] == "monitor-timings"sv) return monitor_timings();
        if (argc == 2 && argv[1] == "screensaver-status"sv) return screensaver_status();
        if ((argc == 5 || (argc == 6 && argv[5] == "--telemetry"sv)) && argv[1] == "record-verified"sv) {
            if (argc == 5) return record_serial_verified(argv[2], argv[3], argv[4], nullptr);
            auto bridge = std::make_shared<DesktopBridge>(true);
            start_desktop_io(bridge);
            return record_serial_verified(argv[2], argv[3], argv[4], bridge.get());
        }
#endif
        if (argc == 3 && argv[1] == "record"sv) return record_serial(argv[2]);
        if (argc == 2 && argv[1] == "monitors"sv) return monitors();
        if (argc >= 4 && argv[1] == "live"sv) {
#if defined(_WIN32)
            constexpr bool native_observer_supported = true;
#else
            constexpr bool native_observer_supported = false;
#endif
            const auto mode = developer::live_suffix(argv[argc - 2], argv[argc - 1], native_observer_supported);
            if (!mode.allowed) {
                std::cerr << "Private Developer Events launch is unavailable for this command or platform.\n";
                return 2;
            }
            const bool desktop = mode.desktop;
            const auto fields = argc - mode.count;
            const bool overlay = fields == 6 && (argv[4] == "--display"sv || argv[4] == "--overlay"sv);
            const bool groups = fields == 6 && argv[4] == "--display-groups"sv;
            if (fields == 4 || overlay || groups) {
#ifdef __linux__
                pressense::linux_block_exit_signals();
#endif
                auto bridge = std::make_shared<DesktopBridge>(desktop, mode.developer);
                if (desktop) {
#ifdef SIGPIPE
                    std::signal(SIGPIPE, SIG_IGN);
#endif
                    start_desktop_io(bridge);
                }
                return live(argv[2], argv[3], overlay ? argv[5] : nullptr, groups ? argv[5] : nullptr, *bridge);
            }
        }
#endif
        std::cerr << "pressense: unknown command or invalid arguments. Run pressense --help for usage.\n";
        return 2;
    } catch (const std::exception& error) {
        std::cerr << "pressense: " << error.what() << '\n';
        return 1;
    }
}
