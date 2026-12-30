#include "windows_exact_serial.hpp"
#include "windows_exact_health.hpp"

#include <cstdlib>
#include <vector>

using pressense::exact_serial::Api;
using pressense::exact_serial::CompletionApi;
using pressense::exact_serial::CompletionDrain;
using pressense::exact_serial::Transaction;
using pressense::exact_serial::InterfaceWatch;

namespace {
void require(bool value) { if (!value) std::abort(); }

struct Fake final : Api {
    enum Step { class_watch, opened, device_watch, device_unwatch, closed, class_unwatch };
    std::vector<Step> steps;
    std::atomic_bool* lost = nullptr;
    bool class_ok = true;
    bool device_ok = true;
    bool unwatch_ok = true;
    bool remove_during_open = false;
    int class_tag = 0;
    int device_tag = 0;
    int handle_tag = 0;
    const std::wstring path = LR"(\\?\usb#VID_303A&PID_1001&MI_00#7&abc&0&0000#{86e0d1e0-8089-11d0-9ce4-08003e301f73})";

    bool watch_interfaces(std::atomic_bool& flag, HCMNOTIFICATION& registration) noexcept override {
        steps.push_back(class_watch);
        if (!class_ok) return false;
        lost = &flag;
        registration = reinterpret_cast<HCMNOTIFICATION>(&class_tag);
        return true;
    }
    HANDLE open(const wchar_t* input) noexcept override {
        steps.push_back(opened);
        require(path == input);
        if (remove_during_open) lost->store(true);
        return &handle_tag;
    }
    bool watch_handle(HANDLE handle, std::atomic_bool& flag, HCMNOTIFICATION& registration) noexcept override {
        steps.push_back(device_watch);
        require(handle == &handle_tag && lost == &flag);
        if (!device_ok) return false;
        registration = reinterpret_cast<HCMNOTIFICATION>(&device_tag);
        return true;
    }
    bool unwatch(HCMNOTIFICATION registration) noexcept override {
        if (registration == reinterpret_cast<HCMNOTIFICATION>(&device_tag)) {
            steps.push_back(device_unwatch);
        } else {
            require(registration == reinterpret_cast<HCMNOTIFICATION>(&class_tag));
            steps.push_back(class_unwatch);
        }
        return unwatch_ok;
    }
    void close(HANDLE handle) noexcept override {
        require(handle == &handle_tag);
        steps.push_back(closed);
    }
};
struct FakeCompletion final : CompletionApi {
    HANDLE expected;
    OVERLAPPED* operation;
    std::vector<DWORD> waits;
    int cancels = 0;
    bool terminal = false;

    FakeCompletion(HANDLE handle, OVERLAPPED& request) : expected(handle), operation(&request) {}
    void request_cancel(HANDLE handle, OVERLAPPED& request) noexcept override {
        require(expected == handle && operation == &request);
        ++cancels;
    }
    bool wait_terminal(HANDLE handle, OVERLAPPED& request, DWORD wait_ms) noexcept override {
        require(expected == handle && operation == &request && cancels == 1);
        waits.push_back(wait_ms);
        return terminal;
    }
};
} // namespace

int main() {
    {
        using pressense::exact_serial::resolve_health_route;
        using pressense::calibrated::BoardRule;
        PressensePrivateHealthRoute route{{'X'}, 1, "P", 1, "B", 1, "F", 1};
        const auto resolve = [](void* ctx, PressensePrivateHealthRoute* out) -> std::uint32_t {
            *out = *static_cast<PressensePrivateHealthRoute*>(ctx);
            return 1;
        };
        const auto selected = resolve_health_route(&route, resolve);
        require(selected && selected->interface_path == L"X" && selected->port == "P" &&
            selected->board == "B" && selected->firmware == "F");
        route.board_bytes = 0;
        require(!resolve_health_route(&route, resolve));
        require(resolve_health_route(&route, resolve, BoardRule::observe_supported_setup_board).has_value());
        route.board_bytes = 1;
        route.board[0] = ' ';
        require(!resolve_health_route(&route, resolve, BoardRule::observe_supported_setup_board));
        route.board[0] = 'B';
        route.interface_path_units = 2; // Embedded NUL.
        require(!resolve_health_route(&route, resolve));
        route.interface_path_units = 513;
        require(!resolve_health_route(&route, resolve));
        route.interface_path_units = 1;
        route.port_bytes = 17;
        require(!resolve_health_route(&route, resolve));
    }
    {
        OVERLAPPED terminal{};
        require(!pressense::exact_serial::completion_proven(terminal, ERROR_IO_INCOMPLETE));
        require(!pressense::exact_serial::completion_proven(terminal, ERROR_INVALID_HANDLE));
        require(!pressense::exact_serial::completion_proven(terminal, ERROR_INVALID_PARAMETER));
        require(pressense::exact_serial::completion_proven(terminal, ERROR_OPERATION_ABORTED));
        terminal.Internal = STATUS_PENDING;
        require(!pressense::exact_serial::completion_proven(terminal, ERROR_OPERATION_ABORTED));
    }
    {
        Fake api;
        {
            Transaction tx(api);
            require(!tx.open_exact(api.path) && tx.begin());
            require(tx.open_exact(api.path));
            require(tx.borrow_if_live() == &api.handle_tag);
            api.lost->store(true);
            require(tx.borrow_if_live() == INVALID_HANDLE_VALUE);
            require(!tx.open_exact(api.path));
        }
        require(api.steps == std::vector<Fake::Step>{Fake::class_watch, Fake::opened,
            Fake::device_watch, Fake::device_unwatch, Fake::closed, Fake::class_unwatch});
    }
    {
        Fake api;
        Transaction tx(api);
        require(tx.begin() && !tx.open_exact(L"COM42"));
        require(!tx.open_exact(api.path));
        require(api.steps == std::vector<Fake::Step>{Fake::class_watch});
    }
    {
        Fake api;
        api.remove_during_open = true;
        Transaction tx(api);
        require(tx.begin() && !tx.open_exact(api.path));
        require(!tx.intact() && tx.borrow_if_live() == INVALID_HANDLE_VALUE);
        require(api.steps == std::vector<Fake::Step>{Fake::class_watch, Fake::opened, Fake::closed});
    }
    {
        Fake api;
        api.device_ok = false;
        Transaction tx(api);
        require(tx.begin() && !tx.open_exact(api.path));
        require(tx.borrow_if_live() == INVALID_HANDLE_VALUE);
        require(api.steps == std::vector<Fake::Step>{Fake::class_watch, Fake::opened,
            Fake::device_watch, Fake::closed});
    }
    {
        Fake api;
        api.class_ok = false;
        Transaction tx(api);
        require(!tx.begin() && !tx.open_exact(api.path));
        require(api.steps == std::vector<Fake::Step>{Fake::class_watch});
    }
    {
        Fake api;
        api.unwatch_ok = false;
        {
            Transaction tx(api);
            require(tx.begin() && tx.open_exact(api.path));
        }
        // Simulate a delayed kernel callback after failed unregistration and
        // transaction destruction. Only the standalone flag remains reachable.
        require(!api.lost->load());
        api.lost->store(true);
        require(api.lost->load());
        // Fixture only: the scripted callback queue is now known empty.
        delete api.lost;
    }
    {
        int serial = 0;
        int event = 0;
        OVERLAPPED operation{};
        FakeCompletion api(&serial, operation);
        CompletionDrain drain(&serial, operation, api);
        require(!drain.advance(0) && api.cancels == 0);
        operation.hEvent = &event;
        require(!drain.advance(INFINITE) && !drain.confirmed());
        require(!drain.advance(0) && api.cancels == 1);
        api.terminal = true;
        require(drain.advance(24) && drain.confirmed());
        require(drain.advance(INFINITE) && api.cancels == 1);
        require(api.waits == std::vector<DWORD>{CompletionDrain::max_slice_ms, 0, 24});
    }
    // Fake prefs transaction: the topology watch lives before the captured
    // catalog and through the final decision under the prefs lock.
    for (bool changed : {false, true}) {
        Fake api;
        unsigned writes = 0;
        {
            InterfaceWatch watcher(api);
            require(!watcher.current() && watcher.begin() && watcher.current());
            const bool expected_revision = true;
            require(!watcher.begin() && watcher.current());
            if (changed) api.lost->store(true); // while waiting to reach CAS
            if (expected_revision && watcher.current()) ++writes;
            require(writes == (changed ? 0u : 1u));
            require(watcher.current() == !changed);
        }
        require(api.steps == std::vector<Fake::Step>{Fake::class_watch, Fake::class_unwatch});
    }
    {
        Fake api;
        api.class_ok = false;
        InterfaceWatch watcher(api);
        require(!watcher.begin() && !watcher.current());
        require(!watcher.begin() && !watcher.current());
        require(api.steps == std::vector<Fake::Step>{Fake::class_watch});
    }
    require(pressense_private_windows_serial_interfaces_current(nullptr) == 0);
    pressense_private_windows_unwatch_serial_interfaces(nullptr);
    return 0;
}
