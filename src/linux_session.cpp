#include "linux_session.hpp"

#include <systemd/sd-bus.h>
#include <systemd/sd-login.h>
#include <unistd.h>

#include <cstdlib>
#include <iostream>
#include <memory>
#include <string>

namespace pressense {
namespace {

using FreeString = std::unique_ptr<char, decltype(&std::free)>;

bool local_wayland(const char* id) {
    uid_t uid = 0;
    if (!id || sd_session_get_uid(id, &uid) < 0 || uid != getuid() ||
        sd_session_is_remote(id) != 0 || sd_session_is_active(id) <= 0) return false;
    char* type = nullptr;
    char* seat = nullptr;
    const auto type_result = sd_session_get_type(id, &type);
    const auto seat_result = sd_session_get_seat(id, &seat);
    const FreeString own_type(type, std::free), own_seat(seat, std::free);
    return type_result >= 0 && seat_result >= 0 && type && std::string_view(type) == "wayland" && seat && *seat;
}

// Shell-launched clients may be inside a user service cgroup. In that case
// accept a unique active, same-UID local Wayland session discovered by logind.
std::string current_session(pid_t pid) {
    char* id = nullptr;
    const auto result = sd_pid_get_session(pid, &id);
    const FreeString direct(id, std::free);
    if (result >= 0) return local_wayland(id) ? std::string(id) : std::string{};
    char** sessions = nullptr;
    const auto count = sd_uid_get_sessions(getuid(), 1, &sessions);
    std::string match;
    unsigned matches = 0;
    for (int index = 0; index < count; ++index) {
        const FreeString entry(sessions[index], std::free);
        if (local_wayland(entry.get())) {
            match = entry.get();
            ++matches;
        }
    }
    std::free(sessions);
    const auto* expected = std::getenv("XDG_SESSION_ID");
    return matches == 1 && (!expected || match == expected) ? match : std::string{};
}

constexpr auto power_service = "org.kde.Solid.PowerManagement";
constexpr auto power_path = "/org/kde/Solid/PowerManagement/PolicyAgent";
constexpr auto power_interface = "org.kde.Solid.PowerManagement.PolicyAgent";
constexpr auto screen_service = "org.freedesktop.ScreenSaver";
constexpr auto screen_path = "/ScreenSaver";

void report_lease_error(sd_bus_message* reply) {
    if (sd_bus_message_is_method_error(reply, nullptr) > 0)
        std::cerr << "PowerDevil declined a presence idle request. Check KDE power settings.\n";
}

int inhibit_reply(sd_bus_message* reply, void*, sd_bus_error*) {
    report_lease_error(reply);
    return 0;
}

bool inhibit(sd_bus*& lease, std::uint32_t policy, const char* reason) {
    if (lease) return true;
    if (sd_bus_open_user(&lease) < 0) return false;
    sd_bus_message* message = nullptr;
    int result = sd_bus_message_new_method_call(lease, &message, power_service, power_path, power_interface, "AddInhibition");
    if (result >= 0) result = sd_bus_message_append(message, "uss", policy, "PresSense", reason);
    if (result >= 0) result = sd_bus_call_async(lease, nullptr, message, inhibit_reply, nullptr, 750'000);
    sd_bus_message_unref(message);
    if (result < 0) lease = sd_bus_close_unref(lease);
    return result >= 0;
}
}

bool kde_wayland_environment() {
    const auto* desktop = std::getenv("XDG_CURRENT_DESKTOP");
    const auto* wayland = std::getenv("WAYLAND_DISPLAY");
    if (!desktop || !wayland || !*wayland || getuid() == 0 || geteuid() != getuid()) return false;
    std::string_view tokens(desktop);
    for (;;) {
        const auto split = tokens.find(':');
        if (tokens.substr(0, split) == "KDE") return true;
        if (split == tokens.npos) return false;
        tokens.remove_prefix(split + 1);
    }
}

// A read-only, no-auto-start probe for a one-shot media action. Do not rely
// on the event loop having processed the most recent lock or seat change.
std::string linux_media_session() {
    return kde_wayland_environment() ? current_session(0) : std::string{};
}

bool linux_media_unlocked(sd_bus* user_bus, std::uint64_t timeout_usec) noexcept {
    sd_bus_message* message = nullptr;
    int result = sd_bus_message_new_method_call(
        user_bus, &message, screen_service, screen_path, screen_service, "GetActive");
    if (result >= 0) result = sd_bus_message_set_auto_start(message, 0);
    sd_bus_message* reply = nullptr;
    if (result >= 0) result = sd_bus_call(user_bus, message, timeout_usec, nullptr, &reply);
    sd_bus_message_unref(message);
    int locked = 1;
    const bool unlocked = result >= 0 && sd_bus_message_read(reply, "b", &locked) > 0 && !locked;
    sd_bus_message_unref(reply);
    return unlocked;
}

struct LinuxSession::Impl {
    std::string session;
    sd_login_monitor* monitor = nullptr;
    sd_bus* user_bus = nullptr;
    sd_bus* system_bus = nullptr;
    sd_bus* display_lease = nullptr;
    sd_bus* system_lease = nullptr;
    bool is_active = false;
    bool is_sleeping = true;
    bool is_locked = true;

    static int sleep_changed(sd_bus_message* reply, void* data, sd_bus_error*) {
        int sleeping = 0;
        if (sd_bus_message_read(reply, "b", &sleeping) > 0) static_cast<Impl*>(data)->is_sleeping = sleeping != 0;
        return 0;
    }
    static int lock_changed(sd_bus_message* reply, void* data, sd_bus_error*) {
        int locked = 0;
        auto* self = static_cast<Impl*>(data);
        if (sd_bus_message_read(reply, "b", &locked) > 0) self->is_locked = locked != 0;
        return 0;
    }
    void query_lock() {
        if (!user_bus) return;
        sd_bus_message* message = nullptr;
        if (sd_bus_message_new_method_call(user_bus, &message, screen_service, screen_path, screen_service, "GetActive") >= 0)
            sd_bus_call_async(user_bus, nullptr, message, lock_changed, this, 750'000);
        sd_bus_message_unref(message);
    }
    static int locker_owner(sd_bus_message*, void* data, sd_bus_error*) {
        auto* self = static_cast<Impl*>(data);
        self->is_locked = true;
        self->query_lock();
        return 0;
    }
    Impl() {
        if (sd_login_monitor_new("session", &monitor) >= 0) {
            session = current_session(0);
            is_active = !session.empty();
        }
        if (sd_bus_open_user(&user_bus) >= 0) {
            sd_bus_set_method_call_timeout(user_bus, 750'000);
            sd_bus_add_match(user_bus, nullptr,
                "type='signal',sender='org.freedesktop.ScreenSaver',path='/ScreenSaver',interface='org.freedesktop.ScreenSaver',member='ActiveChanged'",
                lock_changed, this);
            sd_bus_add_match(user_bus, nullptr,
                "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.freedesktop.ScreenSaver'",
                locker_owner, this);
            query_lock();
        }
        if (sd_bus_open_system(&system_bus) >= 0 &&
            sd_bus_add_match(system_bus, nullptr,
                "type='signal',sender='org.freedesktop.login1',path='/org/freedesktop/login1',interface='org.freedesktop.login1.Manager',member='PrepareForSleep'",
                sleep_changed, this) >= 0) is_sleeping = false;
    }
    ~Impl() {
        sd_bus_close_unref(display_lease);
        sd_bus_close_unref(system_lease);
        sd_bus_close_unref(user_bus);
        sd_bus_close_unref(system_bus);
        sd_login_monitor_unref(monitor);
    }
};

LinuxSession::LinuxSession() : impl_(std::make_unique<Impl>()) {}
LinuxSession::~LinuxSession() = default;

int LinuxSession::session_fd() const {
    return impl_->monitor ? sd_login_monitor_get_fd(impl_->monitor) : -1;
}

void LinuxSession::refresh() {
    if (impl_->monitor) sd_login_monitor_flush(impl_->monitor);
    if (impl_->session.empty() && impl_->monitor) impl_->session = current_session(0);
    const bool active = !impl_->session.empty() && local_wayland(impl_->session.c_str());
    if (active != impl_->is_active) {
        impl_->is_active = active;
        impl_->is_locked = true;
        if (active) impl_->query_lock();
    }
}

std::array<sd_bus*, 4> LinuxSession::buses() const {
    return {impl_->user_bus, impl_->system_bus, impl_->display_lease, impl_->system_lease};
}

void LinuxSession::process() {
    for (auto** bus : {&impl_->user_bus, &impl_->system_bus, &impl_->display_lease, &impl_->system_lease}) {
        if (!*bus) continue;
        for (unsigned count = 0; count < 32; ++count) {
            const auto result = sd_bus_process(*bus, nullptr);
            if (result < 0) {
                *bus = sd_bus_close_unref(*bus);
                if (bus == &impl_->user_bus) impl_->is_locked = true;
                if (bus == &impl_->system_bus) impl_->is_sleeping = true;
            }
            if (result <= 0) break;
        }
    }
}

bool LinuxSession::active() const {
    return impl_->is_active;
}

bool LinuxSession::owns_compositor(pid_t compositor) const {
    return compositor > 0 && active() && current_session(compositor) == impl_->session;
}

bool LinuxSession::sleeping() const { return impl_->is_sleeping; }
bool LinuxSession::locked() const { return impl_->is_locked; }

bool LinuxSession::set(IdleRequest kind, bool enabled) {
    auto*& lease = kind == IdleRequest::display ? impl_->display_lease : impl_->system_lease;
    if (!enabled) {
        // PowerDevil releases every lease associated with a disconnected D-Bus sender.
        lease = sd_bus_close_unref(lease);
        return true;
    }
    if (!active() || locked() || sleeping()) return false;
    return kind == IdleRequest::display
        ? inhibit(lease, 4, "Radar confirmed someone is present (screen idle)")
        : inhibit(lease, 1, "Radar confirmed someone is present (desktop idle suspend)");
}

} // namespace pressense
