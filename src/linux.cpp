#include "linux_host.hpp"

#include "desktop_bridge.hpp"
#include "linux_camera.hpp"
#include "linux_dpms.hpp"
#include "linux_serial.hpp"
#include "linux_session.hpp"
#include "posix_serial.hpp"
#include "session.hpp"
#include "recording_posix.hpp"

#include <systemd/sd-bus.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <sys/eventfd.h>
#include <sys/signalfd.h>
#include <sys/stat.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>

#include <array>
#include <atomic>
#include <cerrno>
#include <cstdlib>
#include <filesystem>
#include <iostream>
#include <limits>
#include <stdexcept>

namespace pressense {

Millis linux_now() {
    timespec timestamp{};
    clock_gettime(CLOCK_MONOTONIC, &timestamp);
    return static_cast<Millis>(timestamp.tv_sec) * 1000 + static_cast<Millis>(timestamp.tv_nsec) / 1'000'000;
}

namespace {

sigset_t exit_signals() {
    sigset_t set{};
    sigemptyset(&set);
    sigaddset(&set, SIGINT);
    sigaddset(&set, SIGTERM);
    return set;
}

struct Descriptor {
    int value = -1;
    explicit Descriptor(int fd = -1) : value(fd) {}
    ~Descriptor() { reset(); }
    Descriptor(const Descriptor&) = delete;
    Descriptor& operator=(const Descriptor&) = delete;

    void reset(int fd = -1) {
        if (value >= 0) close(value);
        value = fd;
    }
};

struct Controls {
    Descriptor notify{eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK)};
    std::atomic<char> manual{0};
    std::atomic<bool> reload{false};
    void signal() const {
        const std::uint64_t increment = 1;
        if (notify.value < 0) return;
        while (::write(notify.value, &increment, sizeof(increment)) < 0 && errno == EINTR) {}
        // EAGAIN means a wakeup is already queued.
    }
    void consume() const {
        std::uint64_t pending = 0;
        if (notify.value < 0) return;
        while (::read(notify.value, &pending, sizeof(pending)) < 0 && errno == EINTR) {}
    }
};

class NoOverlay final : public Display {
    bool shade(Shade value) override { return value.opacity == 0; }
};

int acquire_instance() {
    const auto* runtime = std::getenv("XDG_RUNTIME_DIR");
    struct stat status{};
    if (!runtime || runtime[0] != '/' || stat(runtime, &status) != 0 || !S_ISDIR(status.st_mode) ||
        status.st_uid != getuid() || (status.st_mode & 0077) != 0)
        throw std::runtime_error("PresSense requires a private XDG_RUNTIME_DIR for this desktop user");
    const auto path = std::filesystem::path(runtime) / "pressense-kde.lock";
    const auto descriptor = open_owned_lease(path.c_str());
    if (descriptor < 0) throw std::runtime_error("another PresSense Linux agent already holds this session's lease");
    return descriptor;
}

void earlier(std::optional<Millis>& deadline, std::optional<Millis> candidate) {
    if (candidate && (!deadline || *candidate < *deadline)) deadline = candidate;
}

int timeout(std::optional<Millis> deadline) {
    if (!deadline) return -1;
    const auto now = linux_now();
    if (*deadline <= now) return 0;
    return static_cast<int>(std::min(*deadline - now, static_cast<Millis>(std::numeric_limits<int>::max())));
}

class LinuxHost {
public:
    LinuxHost(const char* port, const char* profile, const char* target, const char* groups, DesktopBridge& bridge)
        : instance_(acquire_instance()), port_(port), profile_(profile), bridge_(bridge),
          defaults_(bind_wake_route(read_config(profile_), port_)), actions_(defaults_.power, session_),
          agent_(defaults_, no_overlay_, groups ? read_display_groups(groups) : std::vector<DisplayBinding>{},
                 [](const char*) { return std::make_unique<NoOverlay>(); }, true, &actions_, &power_, target,
                 &camera_, [&bridge](Millis time, CameraPhase phase, CameraResult result, Millis elapsed) {
                     if (bridge.enabled()) bridge.camera(time, phase, result, elapsed);
                     else std::cout << "camera " << name(phase) << ' ' << name(result) << ' '
                                    << elapsed << "ms" << std::endl;
                 }),
          sensor_(agent_) {
        if (port_ != "auto" && !stable_linux_radar_route(port_))
            throw std::runtime_error("on Linux, use auto or a PresSense /dev/serial/by-id path from serial-ports");
        const auto signals = exit_signals();
        signal_.reset(signalfd(-1, &signals, SFD_CLOEXEC | SFD_NONBLOCK));
        if (controls_->notify.value < 0 || signal_.value < 0)
            throw std::runtime_error("could not create the Linux event or exit channel");
        if (radar_.fd() < 0)
            throw std::runtime_error("udev tty notifications are unavailable. Use a native Plasma login.");
        bridge_.on_stop([controls = controls_] { controls->signal(); });
        bridge_.on_control([controls = controls_](char command) {
            if (command == 'C') controls->reload.store(true);
            else controls->manual.store(command);
            controls->signal();
        });
    }

    ~LinuxHost() {
        bridge_.on_control({});
        bridge_.on_stop({});
        disconnect(Reason::finished);
        power_.settle_restore();
    }

    int run() {
        if (!bridge_.enabled()) {
            std::cout << "Plasma Wayland radar agent. KWin power is experimental and requires an explicit opt-in, "
                         "selected outputs and a verified USB standby route. Ctrl+C restores owned outputs and exits.\n";
        }
        bridge_.event(linux_now(), Link::hold);
        (void)power_.take_topology_change();
        for (;;) {
            session_.process();
            if (bridge_.stopping() || exiting_) return 0;
            consume_control();
            apply_session();
            if (power_.take_topology_change()) {
                (void)power_.wake_displays();
                agent_.reset(linux_now(), Reason::display_changed);
                flush_samples();
                publish_link();
            }
            if (power_.take_manual_wake()) {
                (void)power_.wake_displays();
                agent_.display_woke();
            }
            const auto now = linux_now();
            power_.tick(now);
            camera_.reap_canceled();
            agent_.tick(now);
            learned_probe_.tick(now);
            trace_learned();
            trace();
            wait();
        }
    }

private:
    void publish_link() {
        bridge_.event(linux_now(), held_ ? Link::hold : serial_.value >= 0 ? Link::resumed : Link::lost);
    }

    void disconnect(Reason reason) {
        if (serial_.value < 0) return;
        sensor_.disconnect(linux_now(), reason);
        learned_probe_.detach();
        learned_frames_epoch_.reset();
        recover_learned_stale_ = false;
        learned_status_ = {};
        serial_.reset();
        serial_id_.clear();
        publish_link();
    }

    void flush_samples(bool retain_verified_transport = false) {
        sensor_.flush();
        learned_frames_epoch_.reset();
        recover_learned_stale_ = false;
        if (!retain_verified_transport) {
            if (!learned_probe_.status().empty() && defaults_.calibration.candidate)
                std::cerr << "PresSense calibration: bridge check cleared; rechecks on the next USB attach.\n";
            learned_probe_.detach();
            learned_status_ = {};
        }
        if (serial_.value >= 0 && tcflush(serial_.value, TCIFLUSH) != 0) disconnect(Reason::disconnected);
    }

    void acquire() {
        if (held_ || serial_.value >= 0) return;
        const auto devices = radar_.devices();
        const LinuxRadarDevice* chosen = nullptr;
        if (port_ == "auto") {
            if (devices.size() == 1) chosen = &devices.front();
        } else {
            for (const auto& device : devices) {
                if (device.stable != port_) continue;
                if (chosen) return;
                chosen = &device;
            }
        }
        if (!chosen) {
            if (!bridge_.enabled() && !reported_device_) {
                std::cerr << "Waiting for the selected USB radar. Use serial-ports; auto needs exactly one bridge.\n";
                reported_device_ = true;
            }
            return;
        }
        Descriptor candidate(open_serial(chosen->stable.empty() ? chosen->node.c_str() : chosen->stable.c_str()));
        struct stat identity{};
        if (candidate.value < 0 || fstat(candidate.value, &identity) != 0 || !S_ISCHR(identity.st_mode) ||
            identity.st_rdev != chosen->device_number) {
            if (!bridge_.enabled() && !reported_device_) {
                std::cerr << "Could not open the selected radar. Check dialout or uaccess permissions and close other serial apps.\n";
                reported_device_ = true;
            }
            return;
        }
        serial_.reset(std::exchange(candidate.value, -1));
        serial_id_ = chosen->stable.empty() ? chosen->node : chosen->stable;
        device_number_ = chosen->device_number;
        generation_ = sensor_.connect(linux_now(), serial_id_);
        if (learned_policy_epoch_ != UINT64_MAX) ++learned_policy_epoch_;
        if (defaults_.calibration.candidate && !agent_.learned_supported())
            std::cerr << "PresSense calibration: this display policy or selected route requires legacy detection.\n";
        if (agent_.learned_supported()) learned_probe_.attach(defaults_.calibration, port_ == "auto" ? port_ : serial_id_,
                              generation_, linux_now(), native_health_nonce,
                              [this](std::span<const char, 14> request) {
                                  return try_write_health_request(serial_.value, request);
                              });
        trace_learned();
        bridge_.event(linux_now(), Link::attached);
        reported_device_ = false;
    }

    void radar_changed() {
        if (!radar_.changed()) return;
        reported_device_ = false;
        if (serial_.value >= 0) {
            const auto devices = radar_.devices();
            const auto found = std::ranges::any_of(devices, [&](const LinuxRadarDevice& device) {
                return device.device_number == device_number_ &&
                       (device.stable.empty() ? device.node : device.stable) == serial_id_;
            });
            if (!found) disconnect(Reason::disconnected);
        }
        acquire();
    }

    void apply_session() {
        const bool active = session_.active();
        const bool desired = !active || manual_ || session_.locked() || session_.sleeping();
        if (!scope_initialized_ || active != active_ || desired != held_) {
            const bool profile_boundary = std::exchange(keep_proof_for_reload_, false);
            const bool retain = active && active_ && !session_.locked() && !session_.sleeping() &&
                ((scope_initialized_ && desired != held_) || profile_boundary) &&
                learned_probe_.matches_verified_source(defaults_.calibration, serial_id_, generation_);
            scope_initialized_ = true;
            active_ = active;
            held_ = desired;
            const bool compositor_session = session_.owns_compositor(power_.compositor());
            power_.scope(compositor_session, !held_, defaults_.linux_experimental_dpms);
            agent_.pause(linux_now(), held_);
            if (retain && !held_ && learned_policy_epoch_ != UINT64_MAX) ++learned_policy_epoch_;
            flush_samples(retain);
            if (!active_) disconnect(Reason::paused);
            if (!held_) acquire();
            publish_link();
            if (!bridge_.enabled() && held_ && !manual_)
                std::cerr << "Radar automation held until logind and the KDE session confirm an active, unlocked desktop.\n";
        }
    }

    void consume_control() {
        if (const auto command = controls_->manual.exchange(0)) manual_ = command == 'P';
        if (!controls_->reload.exchange(false)) return;
        try {
            auto next = bind_wake_route(read_config(profile_), port_);
            if (!next.linux_experimental_dpms || next.wake_route_port.empty() || next.away_action == AwayAction::os_idle)
                (void)power_.wake_displays();
            keep_proof_for_reload_ = learned_probe_.matches_verified_source(next.calibration, serial_id_, generation_);
            agent_.reconfigure(linux_now(), next, true);
            defaults_ = std::move(next);
            scope_initialized_ = false;
        } catch (const std::exception& error) {
            std::cerr << "Could not reload the PresSense profile: " << error.what() << '\n';
        }
    }

    void receive() {
        if (held_ || serial_.value < 0) return;
        std::array<std::uint8_t, 4096> buffer{};
        const auto reading = read_serial(serial_.value, buffer);
        if (reading.status == ReadStatus::removed) {
            disconnect(Reason::disconnected);
            return;
        }
        if (!sensor_.begin_batch(generation_, linux_now())) return;
        const auto bytes = std::span(buffer).first(reading.bytes);
        if (agent_.take_learned_stale_rebind() && learned_frames_epoch_) {
            learned_frames_epoch_.reset();
            if (learned_policy_epoch_ != UINT64_MAX) ++learned_policy_epoch_;
            recover_learned_stale_ = true;
        }
        const auto attested = learned_frames_epoch_;
        const auto previously_proven = learned_probe_.attested_epoch();
        learned_probe_.observe(generation_, linux_now(), bytes);
        if (!attested && learned_policy_epoch_ != UINT64_MAX &&
            learned_probe_.matches_verified_source(defaults_.calibration, serial_id_, generation_)) {
            if (agent_.bind_learned(linux_now(), learned_policy_epoch_, recover_learned_stale_)) {
                sensor_.flush();
                learned_frames_epoch_ = learned_policy_epoch_;
                recover_learned_stale_ = false;
                return;
            }
            if (!previously_proven) sensor_.flush();
        }
        for (auto byte : bytes) {
            if (const auto sample = sensor_.decode(generation_, byte)) {
                const auto now = linux_now();
                if (attested) agent_.observe_verified(now, *sample, *attested);
                else agent_.observe(now, *sample);
                bridge_.frame(now, agent_, *sample,
                    defaults_.calibration.status != calibrated::ProfileStatus::absent ||
                    agent_.learned_mode() != calibrated::LearnedController::Mode::legacy);
            }
        }
    }

    void trace_learned() {
        const auto status = learned_probe_.status();
        if (status == learned_status_) return;
        learned_status_ = status;
        if (!status.empty())
            std::cerr << "PresSense calibration: " << status << '.' << '\n';
    }

    void trace() {
        if (bridge_.enabled() || previous_ == agent_.presence().state()) return;
        previous_ = agent_.presence().state();
        std::cout << name(previous_) << ' ' << name(agent_.presence().reason()) << '\n';
    }

    void wait() {
        const auto wayland_events = power_.prepare_wait();
        std::array<pollfd, 11> fds{{
            {controls_->notify.value, POLLIN, 0}, {signal_.value, POLLIN, 0},
            {session_.session_fd(), POLLIN, 0}, {radar_.fd(), POLLIN, 0},
            {held_ ? -1 : serial_.value, POLLIN, 0}, {power_.fd(), wayland_events, 0},
        }};
        auto next = agent_.deadline();
        earlier(next, power_.deadline());
        earlier(next, learned_probe_.deadline());
        const auto buses = session_.buses();
        for (std::size_t index = 0; index < buses.size(); ++index) {
            auto& fd = fds[6 + index];
            fd.fd = -1;
            if (!buses[index]) continue;
            fd.fd = sd_bus_get_fd(buses[index]);
            const auto events = sd_bus_get_events(buses[index]);
            fd.events = static_cast<short>(std::max(0, events));
            std::uint64_t time = 0;
            if (sd_bus_get_timeout(buses[index], &time) >= 0 && time != UINT64_MAX)
                earlier(next, time / 1000 + (time % 1000 != 0));
        }
        fds.back() = {camera_.fd(), POLLIN, 0};
        const auto polled_generation = generation_;
        const auto result = poll(fds.data(), fds.size(), timeout(next));
        const auto error = errno;
        power_.finish_wait(result > 0 ? fds[5].revents : 0);
        if (result < 0 && error != EINTR) throw std::runtime_error("Linux event wait failed");
        if (result <= 0) return;
        if (fds[0].revents) controls_->consume();
        if (fds[1].revents) exiting_ = true;
        if (exiting_ || bridge_.stopping()) return;
        if (fds[2].revents) session_.refresh();
        session_.process();
        consume_control();
        apply_session();
        if (fds[3].revents & POLLIN) radar_changed();
        if (fds[3].revents & (POLLERR | POLLHUP | POLLNVAL))
            throw std::runtime_error("udev tty notifications disconnected");
        if (fds[4].fd != serial_.value || polled_generation != generation_) return;
        if (fds[4].revents & (POLLERR | POLLHUP | POLLNVAL)) {
            disconnect(Reason::disconnected);
            return;
        }
        if ((fds[4].revents & POLLIN) && !power_.topology_pending()) receive();
    }

    Descriptor instance_;
    std::string port_;
    std::filesystem::path profile_;
    DesktopBridge& bridge_;
    Config defaults_;
    LinuxRadarDiscovery radar_;
    LinuxSession session_;
    LinuxDpms power_;
    NoOverlay no_overlay_;
    PresenceActions actions_;
    LinuxCameraProbe camera_;
    DisplayFleet agent_;
    SensorSession<DisplayFleet> sensor_;
    calibrated::NativeLearnedAttach learned_probe_;
    std::optional<std::uint64_t> learned_frames_epoch_;
    bool recover_learned_stale_ = false;
    std::string_view learned_status_;
    Descriptor serial_;
    Descriptor signal_;
    std::shared_ptr<Controls> controls_ = std::make_shared<Controls>();
    std::string serial_id_;
    dev_t device_number_ = 0;
    std::uint64_t generation_ = 0;
    std::uint64_t learned_policy_epoch_ = 0;
    State previous_ = State::unknown;
    bool manual_ = false;
    bool held_ = true;
    bool active_ = false;
    bool scope_initialized_ = false;
    bool keep_proof_for_reload_ = false;
    bool exiting_ = false;
    bool reported_device_ = false;
};

} // namespace

void linux_block_exit_signals() {
    const auto signals = exit_signals();
    if (pthread_sigmask(SIG_BLOCK, &signals, nullptr) != 0)
        throw std::runtime_error("could not arrange graceful Linux signal handling");
}

int linux_ports() {
    const LinuxRadarDiscovery radar;
    for (const auto& device : radar.devices()) {
        if (!device.stable.empty()) std::cout << device.stable << '\n';
    }
    return 0;
}

int linux_probe() {
    const LinuxRadarDiscovery radar;
    const LinuxSession session;
    const bool kde = kde_wayland_environment();
    std::cout << "Plasma Wayland environment " << (kde ? "yes" : "no") << '\n';
    std::cout << "Active local logind Wayland session " << (session.active() ? "yes" : "no") << '\n';
    std::cout << "udev tty hotplug " << (radar.fd() >= 0 ? "available" : "unavailable") << '\n';
    const auto devices = radar.devices();
    std::cout << "Espressif USB Serial/JTAG bridges " << devices.size() << '\n';
    for (const auto& device : devices) {
        const auto& path = device.stable.empty() ? device.node : device.stable;
        std::cout << path << (device.stable.empty() ? " (auto only)" : "")
                  << (access(path.c_str(), R_OK | W_OK) == 0 ? " accessible" : " permission required") << '\n';
    }
    if (kde) {
        const LinuxDpms power;
        std::cout << "KWin DPMS protocol " << (power.advertised() ? "advertised" : "unavailable; OS idle") << '\n';
        power.print(std::cout);
    }
    return 0;
}

} // namespace pressense

int monitors() {
    if (!pressense::kde_wayland_environment())
        throw std::runtime_error("Linux display discovery requires a KDE Plasma Wayland login");
    const pressense::LinuxDpms power;
    power.print(std::cout);
    return 0;
}

int live(const char* port, const char* config, const char* display, const char* groups, pressense::DesktopBridge& bridge) {
    if (!pressense::kde_wayland_environment())
        throw std::runtime_error("Linux live monitoring requires a native KDE Plasma Wayland user session. Run linux-probe.");
    return pressense::LinuxHost(port, config, display, groups, bridge).run();
}

int record_serial(const char* port) {
    using namespace pressense;
    if (!stable_linux_radar_route(port))
        throw std::runtime_error("Choose the explicit radar /dev/serial/by-id/ path from serial-ports.");
    LinuxRadarDiscovery discovery;
    return record_posix([&] {
        for (const auto& device : discovery.devices()) {
            if (device.stable != port) continue;
            const int fd = open_serial(port);
            if (fd < 0) return -1;
            struct stat identity{};
            if (fstat(fd, &identity) == 0 && S_ISCHR(identity.st_mode) &&
                identity.st_rdev == device.device_number) return fd;
            close(fd);
            return -1;
        }
        return -1;
    });
}
