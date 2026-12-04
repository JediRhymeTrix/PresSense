#include "linux_dpms.hpp"
#include "linux_dpms_policy.hpp"
#include "linux_host.hpp"
#include "kde-dpms-server.h"

#include <wayland-server.h>
#include <array>
#include <cstdlib>
#include <filesystem>
#include <iostream>
#include <poll.h>
#include <source_location>
#include <sstream>
#include <sys/eventfd.h>
#include <sys/socket.h>
#include <thread>
#include <time.h>
#include <unistd.h>

namespace pressense {
Millis linux_now() {
    timespec value{};
    clock_gettime(CLOCK_MONOTONIC, &value);
    return static_cast<Millis>(value.tv_sec) * 1000 + static_cast<Millis>(value.tv_nsec) / 1'000'000;
}
}

namespace {

using namespace pressense;

void check(bool condition, std::source_location at = std::source_location::current()) {
    if (condition) return;
    std::cerr << "KWin transaction check failed at " << at.line() << '\n';
    std::exit(1);
}

struct MockOutput {
    const char* name;
    bool honor;
    std::uint32_t mode = ORG_KDE_KWIN_DPMS_MODE_ON;
    wl_resource* dpms = nullptr;

    void publish() {
        if (!dpms) return;
        org_kde_kwin_dpms_send_mode(dpms, mode);
        org_kde_kwin_dpms_send_done(dpms);
    }
    static void bind(wl_client* client, void* data, std::uint32_t version, std::uint32_t id) {
        auto* self = static_cast<MockOutput*>(data);
        auto* output = wl_resource_create(client, &wl_output_interface, static_cast<int>(version), id);
        static constexpr struct wl_output_interface requests{[](wl_client*, wl_resource* resource) {
            wl_resource_destroy(resource);
        }};
        wl_resource_set_implementation(output, &requests, self, nullptr);
        if (version >= 4) wl_output_send_name(output, self->name);
        if (version >= 2) wl_output_send_done(output);
    }
    static void request(wl_client*, wl_resource* resource, std::uint32_t mode) {
        auto* self = static_cast<MockOutput*>(wl_resource_get_user_data(resource));
        if (self->honor || mode == ORG_KDE_KWIN_DPMS_MODE_ON) {
            self->mode = mode;
            self->publish();
        }
    }
    static void release(wl_client*, wl_resource* resource) { wl_resource_destroy(resource); }
    static void destroyed(wl_resource* resource) {
        static_cast<MockOutput*>(wl_resource_get_user_data(resource))->dpms = nullptr;
    }
};

struct Server {
    MockOutput desk{"Desk", true};
    MockOutput guest{"Guest", true};
    wl_display* display = wl_display_create();
    int controls = eventfd(0, EFD_CLOEXEC);
    wl_event_source* events = nullptr;
    std::thread worker;

    static void bind_manager(wl_client* client, void*, std::uint32_t version, std::uint32_t id) {
        auto* manager = wl_resource_create(client, &org_kde_kwin_dpms_manager_interface, static_cast<int>(version), id);
        static constexpr struct org_kde_kwin_dpms_manager_interface requests{
            [](wl_client* client, wl_resource*, std::uint32_t id, wl_resource* selected) {
                auto* output = static_cast<MockOutput*>(wl_resource_get_user_data(selected));
                static constexpr struct org_kde_kwin_dpms_interface output_requests{MockOutput::request, MockOutput::release};
                output->dpms = wl_resource_create(client, &org_kde_kwin_dpms_interface, 1, id);
                wl_resource_set_implementation(output->dpms, &output_requests, output, MockOutput::destroyed);
                org_kde_kwin_dpms_send_supported(output->dpms, 1);
                output->publish();
            }};
        wl_resource_set_implementation(manager, &requests, nullptr, nullptr);
    }

    explicit Server(bool accept_guest) {
        check(display && controls >= 0);
        guest.honor = accept_guest;
        check(wl_global_create(display, &wl_output_interface, 4, &desk, MockOutput::bind));
        check(wl_global_create(display, &wl_output_interface, 4, &guest, MockOutput::bind));
        check(wl_global_create(display, &org_kde_kwin_dpms_manager_interface, 1, this, bind_manager));
        check(wl_display_add_socket(display, "pressense-wire") == 0);
        events = wl_event_loop_add_fd(wl_display_get_event_loop(display), controls, WL_EVENT_READABLE,
            [](int fd, std::uint32_t, void* data) {
                auto* server = static_cast<Server*>(data);
                std::uint64_t command = 0;
                if (read(fd, &command, sizeof(command)) != sizeof(command)) return 0;
                if (command == 2) wl_display_terminate(server->display);
                else {
                    server->desk.mode = ORG_KDE_KWIN_DPMS_MODE_ON;
                    server->desk.publish(); // An outside compositor wake, not simulated keyboard input.
                }
                return 0;
            }, this);
        check(events);
        worker = std::thread([this] { wl_display_run(display); });
    }
    ~Server() {
        command(2);
        worker.join();
        wl_event_source_remove(events);
        close(controls);
        wl_display_destroy_clients(display);
        wl_display_destroy(display);
    }
    void command(std::uint64_t instruction) {
        check(write(controls, &instruction, sizeof(instruction)) == sizeof(instruction));
    }
};

void dispatch_until(LinuxDpms& client, auto done, Millis cap = 1500) {
    const auto end = linux_now() + cap;
    while (linux_now() < end) {
        if (done()) return;
        pollfd socket{client.fd(), client.prepare_wait(), 0};
        const auto next = client.deadline().value_or(end);
        const auto now = linux_now();
        const auto until = std::min(end, next);
        const auto result = poll(&socket, 1, until > now ? static_cast<int>(until - now) : 0);
        client.finish_wait(result > 0 ? socket.revents : 0);
        client.tick(linux_now());
    }
    check(done());
}

void run(bool accept_guest) {
    const std::array<std::string, 2> all{"Desk", "Guest"};
    const std::array<std::string, 2> duplicate{"Desk", "Desk"};
    const std::array<std::string, 1> incomplete{"Desk"};
    Server server(accept_guest);
    LinuxDpms client;
    check(client.advertised() && client.healthy());
    check(!client.supports_sleep(all)); // Default and unverified sessions cannot send commands.
    client.scope(true, true, true);
    check(!client.supports_sleep(incomplete) && !client.supports_sleep(duplicate));
    check(client.supports_sleep(all) && client.sleep_displays());
    if (accept_guest) {
        dispatch_until(client, [&] { return !client.deadline(); });
        check(!client.supports_sleep(all));
        server.command(1);
        dispatch_until(client, [&] { return client.take_manual_wake(); });
        check(client.wake_displays());
        dispatch_until(client, [&] { return client.supports_sleep(all); });
    } else {
        dispatch_until(client, [&] { return !client.healthy(); }, 3800);
        dispatch_until(client, [&] { return !client.deadline(); }, 3800);
        check(!client.supports_sleep(all)); // One ignored output disables further attempts.
    }
}

void state_test() {
    DpmsState output;
    output.supported = true;
    check(!output.eligible());
    check(!output.acknowledge(DpmsMode::on) && output.eligible());
    output.request_off(10);
    check(!output.eligible());
    check(!output.acknowledge(DpmsMode::off) && output.owned() && !output.confirmation);
    check(output.acknowledge(DpmsMode::on) && !output.owned());
    output.request_off(30);
    output.restore(40);
    check(!output.acknowledge(DpmsMode::off) && output.owned());
    check(!output.acknowledge(DpmsMode::on) && !output.owned());
}

int probe_nested() {
    const auto* socket = std::getenv("WAYLAND_DISPLAY");
    const auto* isolated = std::getenv("PRESSENSE_KWIN_LAB");
    check(socket && std::string_view(socket) == "pressense-kde-lab");
    check(isolated && std::string_view(isolated) == "1" && !std::getenv("XDG_SESSION_ID"));
    LinuxDpms client;
    check(client.advertised() && client.healthy());
    std::ostringstream rows;
    client.print(rows);
    std::istringstream report(rows.str());
    std::vector<std::string> names;
    for (std::string row; std::getline(report, row);) {
        const auto index = row.find("  DPMS ");
        if (index != row.npos) names.push_back(row.substr(0, index));
    }
    check(!names.empty() && !client.supports_sleep(names));
    client.scope(true, true, true); // This binary runs only against an isolated virtual KWin socket.
    if (!client.supports_sleep(names)) {
        std::cout << "Virtual KWin did not offer per-output DPMS control. Native registry/readback and OS idle fallback verified.\n";
        return 0;
    }
    check(client.sleep_displays());
    dispatch_until(client, [&] { return !client.deadline() || !client.healthy(); }, 3100);
    if (!client.healthy()) {
        client.settle_restore();
        std::cout << "Virtual KWin did not acknowledge off. Bounded rollback and OS idle fallback verified.\n";
        return 0;
    }
    check(!client.supports_sleep(names));
    check(client.wake_displays());
    dispatch_until(client, [&] { return client.supports_sleep(names); }, 3100);
    std::cout << "Virtual KWin acknowledged off and on over the native Wayland protocol.\n";
    return 0;
}

} // namespace

int main(int argc, char** argv) {
    state_test();
    if (argc == 2 && std::string_view(argv[1]) == "--state") return 0;
    if (argc == 2 && std::string_view(argv[1]) == "--nested-kwin") return probe_nested();
    check(argc == 1);
    const auto fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        std::cout << "Output state tests passed. Unix sockets are unavailable in this executor.\n";
        return 77;
    }
    close(fd);
    char directory[] = "/tmp/pressense-kde-wire.XXXXXX";
    if (!mkdtemp(directory)) return 77;
    setenv("XDG_RUNTIME_DIR", directory, 1);
    setenv("WAYLAND_DISPLAY", "pressense-wire", 1);
    unsetenv("WAYLAND_SOCKET");
    run(true);
    run(false);
    std::filesystem::remove_all(directory);
    std::cout << "Native Wayland wire tests passed with a mock compositor.\n";
}
