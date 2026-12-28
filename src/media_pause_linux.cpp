#include "media_pause.hpp"
#include "linux_session.hpp"

#include <systemd/sd-bus.h>

#include <algorithm>
#include <chrono>
#include <cstdlib>
#include <memory>
#include <set>
#include <string>
#include <string_view>

namespace pressense {
namespace {

using namespace std::chrono;
constexpr auto root = "/org/mpris/MediaPlayer2";
constexpr auto player = "org.mpris.MediaPlayer2.Player";
constexpr auto dbus = "org.freedesktop.DBus";
constexpr auto dbus_path = "/org/freedesktop/DBus";
using Bus = std::unique_ptr<sd_bus, decltype(&sd_bus_unref)>;
using Reply = std::unique_ptr<sd_bus_message, decltype(&sd_bus_message_unref)>;
struct Free {
    void operator()(char* text) const noexcept { std::free(text); }
};

bool time_left(sd_bus* bus, steady_clock::time_point end, std::stop_token stop) {
    const auto remaining = duration_cast<microseconds>(end - steady_clock::now()).count();
    return !stop.stop_requested() && remaining > 0 &&
        sd_bus_set_method_call_timeout(bus, static_cast<uint64_t>(std::min(remaining, decltype(remaining){180000}))) >= 0;
}

} // namespace

void pause_exposed_media(std::stop_token stop, bool toggle, MediaDeadline cutoff) noexcept {
    try {
        const auto end = std::min(cutoff, steady_clock::now() + milliseconds(1300));
        if (stop.stop_requested() || steady_clock::now() >= end) return;
        const auto origin = linux_media_session();
        if (origin.empty() || stop.stop_requested() || steady_clock::now() >= end) return;
        sd_bus* raw = nullptr;
        if (sd_bus_open_user(&raw) < 0) return;
        const Bus session(raw, sd_bus_unref);
        const auto permitted = [&] {
            return media_session_dispatch_permitted(origin, linux_media_session, [&] {
                const auto remaining = duration_cast<microseconds>(end - steady_clock::now());
                if (remaining.count() <= 0 || stop.stop_requested()) return false;
                const auto budget = std::min(remaining, microseconds(120'000));
                return linux_media_unlocked(raw, static_cast<std::uint64_t>(budget.count()));
            }, [&] { return time_left(raw, end, stop); });
        };
        sd_bus_message* raw_names = nullptr;
        if (!time_left(raw, end, stop) ||
            sd_bus_call_method(raw, dbus, dbus_path, dbus, "ListNames", nullptr, &raw_names, "") < 0) return;
        const Reply names(raw_names, sd_bus_message_unref);
        if (sd_bus_message_enter_container(names.get(), 'a', "s") <= 0) return;
        const char* name = nullptr;
        std::set<std::string, std::less<>> seen;
        std::string toggle_target;
        int result = 0;
        while ((result = sd_bus_message_read(names.get(), "s", &name)) > 0) {
            if (!name || !std::string_view(name).starts_with("org.mpris.MediaPlayer2.")) continue;
            if (!time_left(raw, end, stop)) return;
            sd_bus_message* raw_owner = nullptr;
            if (sd_bus_call_method(raw, dbus, dbus_path, dbus, "GetNameOwner", nullptr, &raw_owner, "s", name) < 0) {
                if (toggle) return;
                continue;
            }
            const Reply owner(raw_owner, sd_bus_message_unref);
            const char* destination = nullptr;
            if (sd_bus_message_read(owner.get(), "s", &destination) <= 0 || !destination || destination[0] != ':') {
                if (toggle) return;
                continue;
            }
            // Inspect each owner once and only address that exact process.
            if (!seen.emplace(destination).second) continue;
            int can_control = 0;
            if (!time_left(raw, end, stop) ||
                sd_bus_get_property_trivial(raw, destination, root, player, "CanControl", nullptr, 'b', &can_control) < 0) {
                if (toggle) return;
                continue;
            }
            if (!can_control) continue;
            char* raw_status = nullptr;
            if (!time_left(raw, end, stop) ||
                sd_bus_get_property_string(raw, destination, root, player, "PlaybackStatus", nullptr, &raw_status) < 0) {
                if (toggle) return;
                continue;
            }
            const std::unique_ptr<char, Free> status(raw_status);
            if (!status) {
                if (toggle) return;
                continue;
            }
            const auto playback = std::string_view(status.get());
            if (playback != "Playing" && (!toggle || playback != "Paused")) continue;
            int can_operate = 0;
            if (!time_left(raw, end, stop) ||
                sd_bus_get_property_trivial(raw, destination, root, player,
                    playback == "Playing" ? "CanPause" : "CanPlay", nullptr, 'b', &can_operate) < 0) {
                if (toggle) return;
                continue;
            }
            if (!can_operate) continue;
            if (toggle) {
                if (!toggle_target.empty()) return; // MPRIS has no standard active-player selector.
                toggle_target = destination;
            } else {
                if (!permitted()) return;
                (void)sd_bus_call_method(raw, destination, root, player, "Pause", nullptr, nullptr, "");
            }
        }
        if (toggle && result == 0 && !toggle_target.empty() && permitted())
            (void)sd_bus_call_method(raw, toggle_target.c_str(), root, player, "PlayPause", nullptr, nullptr, "");
    } catch (...) {}
}

} // namespace pressense
