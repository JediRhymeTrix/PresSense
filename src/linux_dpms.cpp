#include "linux_dpms.hpp"

#include "linux_dpms_policy.hpp"
#include "linux_host.hpp"
#include "kde-dpms.h"

#include <algorithm>
#include <cerrno>
#include <iostream>
#include <map>
#include <poll.h>
#include <set>
#include <sys/socket.h>
#include <unistd.h>

namespace pressense {
namespace {

constexpr Millis readback_limit = 2500;

DpmsMode observed_mode(std::uint32_t mode) {
    switch (mode) {
    case ORG_KDE_KWIN_DPMS_MODE_ON: return DpmsMode::on;
    case ORG_KDE_KWIN_DPMS_MODE_STANDBY: return DpmsMode::standby;
    case ORG_KDE_KWIN_DPMS_MODE_SUSPEND: return DpmsMode::suspend;
    case ORG_KDE_KWIN_DPMS_MODE_OFF: return DpmsMode::off;
    default: return DpmsMode::unknown;
    }
}

std::string_view label(DpmsMode mode) {
    switch (mode) {
    case DpmsMode::on: return "on";
    case DpmsMode::standby: return "standby";
    case DpmsMode::suspend: return "suspend";
    case DpmsMode::off: return "off";
    case DpmsMode::unknown: return "unknown";
    }
    return "unknown";
}
}

struct LinuxDpms::Impl {
    struct Output {
        Impl& client;
        wl_output* output;
        org_kde_kwin_dpms* dpms = nullptr;
        std::string name;
        DpmsState state;
        bool batch_supported = false;
        DpmsMode batch_mode = DpmsMode::unknown;
        bool restore_retry = false;

        Output(Impl& owner, wl_output* object) : client(owner), output(object) {}
        ~Output() {
            if (dpms) org_kde_kwin_dpms_release(dpms);
            if (wl_output_get_version(output) >= WL_OUTPUT_RELEASE_SINCE_VERSION) wl_output_release(output);
            else wl_output_destroy(output);
        }
        static void geometry(void*, wl_output*, std::int32_t, std::int32_t, std::int32_t, std::int32_t,
                             std::int32_t, const char*, const char*, std::int32_t) {}
        static void mode(void*, wl_output*, std::uint32_t, std::int32_t, std::int32_t, std::int32_t) {}
        static void done(void*, wl_output*) {}
        static void scale(void*, wl_output*, std::int32_t) {}
        static void naming(void* data, wl_output*, const char* name) {
            auto& output = *static_cast<Output*>(data);
            if (output.name != name) output.client.topology = true;
            output.name = name;
        }
        static void description(void*, wl_output*, const char*) {}

        static void support(void* data, org_kde_kwin_dpms*, std::uint32_t available) {
            static_cast<Output*>(data)->batch_supported = available == 1;
        }
        static void reported(void* data, org_kde_kwin_dpms*, std::uint32_t mode) {
            static_cast<Output*>(data)->batch_mode = observed_mode(mode);
        }
        static void commit(void* data, org_kde_kwin_dpms*) {
            auto& output = *static_cast<Output*>(data);
            if (output.batch_supported != output.state.supported) output.client.topology = true;
            output.state.supported = output.batch_supported;
            if (output.state.acknowledge(output.batch_mode)) output.client.manual = true;
        }
        void listen(org_kde_kwin_dpms_manager* manager) {
            if (!manager || dpms) return;
            dpms = org_kde_kwin_dpms_manager_get(manager, output);
            if (dpms) {
                static constexpr org_kde_kwin_dpms_listener observer{support, reported, commit};
                org_kde_kwin_dpms_add_listener(dpms, &observer, this);
            }
        }
    };

    wl_display* connection = nullptr;
    wl_registry* registry = nullptr;
    org_kde_kwin_dpms_manager* manager = nullptr;
    std::uint32_t manager_id = 0;
    std::map<std::uint32_t, Output> outputs;
    pid_t peer = 0;
    bool dead = true;
    bool prepared = false;
    bool fault = false;
    bool blocked_registry = false;
    bool topology = false;
    bool manual = false;
    bool session = false;
    bool ready = false;
    mutable bool selected = false;

    static void global(void* data, wl_registry* registry, std::uint32_t id, const char* raw, std::uint32_t version) {
        auto& self = *static_cast<Impl*>(data);
        const std::string_view interface(raw);
        if (interface == org_kde_kwin_dpms_manager_interface.name && version == 1 && !self.manager) {
            self.manager = static_cast<org_kde_kwin_dpms_manager*>(
                wl_registry_bind(registry, id, &org_kde_kwin_dpms_manager_interface, 1));
            self.manager_id = id;
            self.topology = true;
            for (auto& [key, output] : self.outputs) output.listen(self.manager);
        }
        if (interface != wl_output_interface.name || !version) return;
        self.topology = true;
        if (self.outputs.size() >= 32) {
            self.blocked_registry = true;
            return;
        }
        auto* object = static_cast<wl_output*>(wl_registry_bind(registry, id, &wl_output_interface, std::min(version, 4u)));
        if (!object) {
            self.blocked_registry = true;
            return;
        }
        auto& output = self.outputs.try_emplace(id, self, object).first->second;
        static constexpr wl_output_listener observer{
            Output::geometry, Output::mode, Output::done, Output::scale, Output::naming, Output::description};
        wl_output_add_listener(object, &observer, &output);
        output.listen(self.manager);
    }

    static void removed(void* data, wl_registry*, std::uint32_t id) {
        auto& self = *static_cast<Impl*>(data);
        const auto count = self.outputs.erase(id);
        if (count || self.manager_id == id) self.topology = true;
        if (self.manager_id == id) self.blocked_registry = true;
    }

    Impl() {
        connection = wl_display_connect(nullptr);
        if (!connection) return;
        struct ucred credentials{};
        socklen_t size = sizeof(credentials);
        if (getsockopt(wl_display_get_fd(connection), SOL_SOCKET, SO_PEERCRED, &credentials, &size) < 0 ||
            credentials.uid != getuid()) return;
        peer = credentials.pid;
        registry = wl_display_get_registry(connection);
        if (!registry) return;
        dead = false;
        static constexpr wl_registry_listener observer{global, removed};
        wl_registry_add_listener(registry, &observer, this);
        if (!sync() || !sync()) dead = true;
    }

    ~Impl() {
        if (prepared) wl_display_cancel_read(connection);
        outputs.clear();
        if (manager) org_kde_kwin_dpms_manager_destroy(manager);
        if (registry) wl_registry_destroy(registry);
        if (connection) wl_display_disconnect(connection);
    }

    int fd() const { return dead ? -1 : wl_display_get_fd(connection); }

    bool flush() {
        if (!connection || dead) return false;
        if (wl_display_flush(connection) >= 0) return true;
        if (errno == EAGAIN) return false;
        dead = true;
        return false;
    }

    short prepare_wait() {
        if (dead) return 0;
        for (;;) {
            if (wl_display_prepare_read(connection) == 0) {
                prepared = true;
                break;
            }
            if (wl_display_dispatch_pending(connection) < 0) {
                dead = true;
                return 0;
            }
        }
        const auto sent = flush();
        if (dead) {
            finish_wait(0);
            return 0;
        }
        return static_cast<short>(POLLIN | (sent ? 0 : POLLOUT));
    }

    void finish_wait(short events) {
        if (prepared) {
            prepared = false;
            if (events & POLLIN) {
                if (wl_display_read_events(connection) < 0) dead = true;
            } else {
                wl_display_cancel_read(connection);
            }
        }
        if (events & (POLLERR | POLLHUP | POLLNVAL)) dead = true;
        if (!dead && wl_display_dispatch_pending(connection) < 0) dead = true;
        if (!dead && (events & POLLOUT)) (void)flush();
    }

    bool sync() {
        if (dead) return false;
        auto* callback = wl_display_sync(connection);
        if (!callback) return false;
        bool done = false;
        static constexpr wl_callback_listener listener{[](void* data, wl_callback*, std::uint32_t) {
            *static_cast<bool*>(data) = true;
        }};
        wl_callback_add_listener(callback, &listener, &done);
        const auto limit = linux_now() + 700;
        while (!done && !dead && linux_now() < limit) {
            pollfd event{fd(), prepare_wait(), 0};
            const auto now = linux_now();
            if (done || dead || now >= limit) {
                finish_wait(0);
                break;
            }
            const auto result = poll(&event, 1, static_cast<int>(limit - now));
            finish_wait(result > 0 ? event.revents : 0);
            if (result < 0 && errno != EINTR) break;
        }
        wl_callback_destroy(callback);
        return done && !dead;
    }

    bool restore() {
        bool needs_restore = false;
        for (auto& [id, output] : outputs) {
            if (!output.state.owned() || output.state.owner == DpmsOwnership::restoring) continue;
            needs_restore = true;
            if (!session || dead || !output.dpms) continue;
            org_kde_kwin_dpms_set(output.dpms, ORG_KDE_KWIN_DPMS_MODE_ON);
            output.state.restore(linux_now() + readback_limit);
            output.restore_retry = false;
        }
        if (session && !dead) (void)flush();
        return !needs_restore || (session && !dead);
    }

    void tick(Millis now) {
        bool timed_out = false;
        for (auto& [id, output] : outputs) {
            auto& state = output.state;
            if (!state.confirmation || now < *state.confirmation) continue;
            if (state.owner == DpmsOwnership::requesting_off) {
                state.confirmation.reset();
                timed_out = true;
                continue;
            }
            if (state.mode == DpmsMode::on) state.clear();
            else if (!output.restore_retry && session && !dead && output.dpms) {
                org_kde_kwin_dpms_set(output.dpms, ORG_KDE_KWIN_DPMS_MODE_ON);
                output.restore_retry = true;
                state.confirmation = now + readback_limit;
                (void)flush();
            } else {
                // Keep ownership for a later activation or explicit exit, without polling.
                state.confirmation.reset();
                fault = true;
            }
        }
        if (timed_out) {
            if (!fault) std::cerr << "KWin did not confirm display sleep. Restoring outputs and using OS idle.\n";
            fault = true;
            (void)restore();
        }
    }
};

LinuxDpms::LinuxDpms() : impl_(std::make_unique<Impl>()) {}
LinuxDpms::~LinuxDpms() = default;
int LinuxDpms::fd() const { return impl_->fd(); }
short LinuxDpms::prepare_wait() { return impl_->prepare_wait(); }
void LinuxDpms::finish_wait(short events) { impl_->finish_wait(events); }
void LinuxDpms::tick(Millis now) { impl_->tick(now); }
bool LinuxDpms::topology_pending() const { return impl_->topology || impl_->manual; }
bool LinuxDpms::take_topology_change() { return std::exchange(impl_->topology, false); }
bool LinuxDpms::take_manual_wake() { return std::exchange(impl_->manual, false); }
bool LinuxDpms::advertised() const { return !impl_->dead && impl_->manager && !impl_->blocked_registry; }
pid_t LinuxDpms::compositor() const { return impl_->peer; }

void LinuxDpms::print(std::ostream& out) const {
    for (const auto& [id, output] : impl_->outputs) {
        out << (output.name.empty() ? "(unnamed)" : output.name)
            << "  DPMS " << (output.state.supported ? label(output.state.mode) : "unavailable") << '\n';
    }
}

void LinuxDpms::scope(bool owned_session, bool unlocked, bool explicit_opt_in) {
    const auto was_owned = impl_->session;
    impl_->session = owned_session;
    impl_->ready = owned_session && unlocked && explicit_opt_in;
    if (owned_session && !was_owned) {
        for (auto& [id, output] : impl_->outputs) {
            if (output.state.owner == DpmsOwnership::restoring && !output.state.confirmation)
                output.state.owner = DpmsOwnership::asleep;
        }
        (void)impl_->restore();
    }
}

bool LinuxDpms::healthy() const { return !impl_->fault && (!impl_->ready || !impl_->dead); }

bool LinuxDpms::notification_route(AwayAction action, std::span<const std::string> selected) const {
    if (action != AwayAction::sleep) return false;
    if (!impl_->ready || !healthy() || !advertised() || selected.empty() || selected.size() != impl_->outputs.size())
        return false;
    std::set<std::string_view> remaining(selected.begin(), selected.end());
    for (const auto& [id, output] : impl_->outputs) {
        if (!output.dpms || output.name.empty() || !output.state.eligible() || remaining.erase(output.name) != 1)
            return false;
    }
    return remaining.empty();
}

bool LinuxDpms::supports_sleep(std::span<const std::string> selected) const {
    impl_->selected = false;
    impl_->selected = notification_route(AwayAction::sleep, selected);
    return impl_->selected;
}

bool LinuxDpms::sleep_displays() {
    if (!std::exchange(impl_->selected, false) || !impl_->ready || !healthy()) return false;
    const auto limit = linux_now() + readback_limit;
    for (auto& [id, output] : impl_->outputs) {
        org_kde_kwin_dpms_set(output.dpms, ORG_KDE_KWIN_DPMS_MODE_OFF);
        output.state.request_off(limit);
    }
    (void)impl_->flush();
    return !impl_->dead;
}

bool LinuxDpms::wake_displays() { return impl_->restore(); }

std::optional<Millis> LinuxDpms::deadline() const {
    std::optional<Millis> next;
    for (const auto& [id, output] : impl_->outputs) {
        const auto time = output.state.confirmation;
        if (time && (!next || *time < *next)) next = time;
    }
    return next;
}

void LinuxDpms::settle_restore() {
    for (auto& [id, output] : impl_->outputs) {
        if (output.state.owner == DpmsOwnership::restoring && !output.state.confirmation)
            output.state.owner = DpmsOwnership::asleep;
    }
    if (!impl_->restore() || !deadline() || !impl_->sync()) return;
    const auto limit = linux_now() + 1200;
    while (impl_->session && !impl_->dead && linux_now() < limit &&
           std::ranges::any_of(impl_->outputs, [](const auto& entry) {
               return entry.second.state.owned() && entry.second.state.mode != DpmsMode::on;
           })) {
        pollfd event{fd(), prepare_wait(), 0};
        const auto now = linux_now();
        const auto result = now < limit ? poll(&event, 1, static_cast<int>(limit - now)) : 0;
        finish_wait(result > 0 ? event.revents : 0);
        if (result < 0 && errno != EINTR) break;
    }
}

} // namespace pressense
