#include "oled_playback_windows.hpp"
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Media.Control.h>

#include <atomic>
#include <limits>
#include <memory>
#include <mutex>
#include <vector>

namespace pressense::oled_playback {
namespace {
using namespace winrt::Windows::Foundation;
using namespace winrt::Windows::Media::Control;
using Manager = GlobalSystemMediaTransportControlsSessionManager;
using Session = GlobalSystemMediaTransportControlsSession;
constexpr unsigned max_sessions = 64;
enum class Sample { Unavailable, NotPlaying, Playing };
struct Sink {
    const void* context{};
    ps_oled_media_event emit{};
    ps_oled_media_release release{};
    ~Sink() { if (context && release) release(context); }
    std::uint64_t send(unsigned op, std::uint64_t version = 0) const noexcept {
        return emit && context ? emit(context, op, version) : 0;
    }
};

struct Signal {
    const HANDLE event = CreateEventW(nullptr, TRUE, TRUE, nullptr);
    std::atomic<std::uint64_t> version{1};
    std::atomic<bool> enabled{true};
    std::shared_ptr<Sink> sink;
    std::mutex publication;
    ~Signal() { if (event) CloseHandle(event); }
    void invalidate() noexcept {
        const std::lock_guard lock(publication);
        if (!enabled.load(std::memory_order_relaxed)) return;
        if (sink) (void)sink->send(1);
        auto before = version.load(std::memory_order_relaxed);
        do {
            if (!before) break;
        } while (!version.compare_exchange_weak(before,
            before == (std::numeric_limits<std::uint64_t>::max)() ? 0 : before + 1,
            std::memory_order_acq_rel, std::memory_order_relaxed));
        SetEvent(event);
    }
};

struct WatchedSession {
    Session session;
    winrt::event_token token;
};
}
struct Observer {
    std::shared_ptr<Signal> signal = std::make_shared<Signal>();
    IAsyncOperation<Manager> request{nullptr};
    Manager manager{nullptr};
    winrt::event_token inventory{};
    bool inventory_hook{};
    InventoryProof inventory_proof;
    std::shared_ptr<std::atomic<bool>> rebuild = std::make_shared<std::atomic<bool>>(true);
    std::vector<WatchedSession> sessions;
    std::uint64_t serviced{};
    std::uint64_t positive{};
    bool apartment{};
    bool failed{};
    Sample sample{Sample::Unavailable};

    auto notify() const {
        return [weak = std::weak_ptr(signal)](auto const&, auto const&) noexcept {
            if (auto state = weak.lock()) state->invalidate();
        };
    }
    void remove_sessions() noexcept {
        for (auto& item : sessions) {
            try { item.session.PlaybackInfoChanged(item.token); } catch (...) {}
        }
        sessions.clear();
    }
    ~Observer() {
        signal->enabled.store(false, std::memory_order_release);
        remove_sessions();
        if (inventory_hook) {
            try { manager.SessionsChanged(inventory); } catch (...) {}
        }
        manager = nullptr;
        if (request) {
            try { request.Cancel(); } catch (...) {}
            request = nullptr;
        }
        if (apartment) winrt::uninit_apartment();
    }

    void attach() {
        if (request.Status() == AsyncStatus::Started) return;
        if (request.Status() != AsyncStatus::Completed) { failed = true; return; }
        manager = request.GetResults();
        request = nullptr;
        if (!manager) { failed = true; return; }
        inventory = manager.SessionsChanged(
            [weak = std::weak_ptr(signal), flag = std::weak_ptr(rebuild)]
            (auto const&, auto const&) noexcept {
                if (auto pending = flag.lock()) pending->store(true, std::memory_order_release);
                if (auto state = weak.lock()) state->invalidate();
            });
        inventory_hook = true;
    }

    Sample collect() {
        if (rebuild->exchange(false, std::memory_order_acq_rel)) {
            inventory_proof.begin();
            remove_sessions();
            auto rows = manager.GetSessions();
            const auto count = rows.Size();
            if (count > max_sessions) return Sample::Unavailable;
            sessions.reserve(count);
            // Subscribe before sampling. A concurrent status/event change
            // invalidates this entire sample, including any positive votes.
            for (std::uint32_t i = 0; i < count; ++i) {
                const auto session = rows.GetAt(i);
                if (!session) { remove_sessions(); return Sample::Unavailable; }
                const auto token = session.PlaybackInfoChanged(notify());
                sessions.push_back({session, token});
            }
            if (!rebuild->load(std::memory_order_acquire)) inventory_proof.complete();
        }
        bool playing = false;
        if (!inventory_proof.current()) return Sample::Unavailable;
        for (const auto& item : sessions) {
            const auto info = item.session.GetPlaybackInfo();
            if (!info) return Sample::Unavailable;
            switch (info.PlaybackStatus()) {
            case GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing:
                playing = true; break;
            case GlobalSystemMediaTransportControlsSessionPlaybackStatus::Closed:
            case GlobalSystemMediaTransportControlsSessionPlaybackStatus::Opened:
            case GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused:
            case GlobalSystemMediaTransportControlsSessionPlaybackStatus::Stopped:
                break;
            default: return Sample::Unavailable;
            }
        }
        return playing ? Sample::Playing : Sample::NotPlaying;
    }
};

Observer* start_with(std::shared_ptr<Sink> sink) noexcept {
    try {
        auto observer = std::make_unique<Observer>();
        if (!observer->signal->event) return nullptr;
        observer->signal->sink = std::move(sink);
        winrt::init_apartment(winrt::apartment_type::multi_threaded);
        observer->apartment = true;
        // This observer can retire the last MTA. As in the Away worker,
        // do not reuse a cached activation factory after apartment teardown.
        const auto factory = winrt::try_get_activation_factory<Manager,
            IGlobalSystemMediaTransportControlsSessionManagerStatics>();
        if (!factory) return nullptr;
        observer->request = factory.RequestAsync();
        observer->request.Completed(observer->notify());
        return observer.release();
    } catch (...) { return nullptr; }
}
Observer* start() noexcept { return start_with(nullptr); }
void destroy(Observer* watcher) noexcept { delete watcher; }
HANDLE wait_handle(const Observer* watcher) noexcept {
    return watcher ? watcher->signal->event : nullptr;
}
std::uint64_t service(Observer* watcher) noexcept {
    if (!watcher) return 0;
    auto& signal = *watcher->signal;
    const auto version = signal.version.load(std::memory_order_acquire);
    if (!version || version != watcher->serviced) {
        watcher->serviced = version;
        watcher->positive = 0;
        watcher->sample = Sample::Unavailable;
        try {
            if (version && !watcher->failed) {
                if (!watcher->manager) watcher->attach();
                if (watcher->manager && !watcher->failed) {
                    watcher->sample = watcher->collect();
                    if (watcher->sample == Sample::Playing) watcher->positive = version;
                }
            }
        } catch (...) {
            watcher->failed = true;
            watcher->remove_sessions();
        }
    }
    ResetEvent(signal.event);
    const auto after = signal.version.load(std::memory_order_acquire);
    if (after != version) { watcher->sample = Sample::Unavailable; SetEvent(signal.event); }
    return after == watcher->positive ? watcher->positive : 0;
}
bool current(const Observer* watcher, std::uint64_t version) noexcept {
    return watcher && version && watcher->positive == version &&
        !watcher->rebuild->load(std::memory_order_acquire) &&
        watcher->signal->version.load(std::memory_order_acquire) == version;
}
}

extern "C" HANDLE ps_oled_media_cancel_create() noexcept {
    return CreateEventW(nullptr, TRUE, FALSE, nullptr);
}
extern "C" void ps_oled_media_cancel_signal(HANDLE handle) noexcept {
    if (handle) SetEvent(handle);
}
extern "C" void ps_oled_media_cancel_close(HANDLE handle) noexcept {
    if (handle) CloseHandle(handle);
}
extern "C" void ps_oled_media_service(HANDLE cancel, const void* context,
    ps_oled_media_event emit, ps_oled_media_release release) noexcept {
    using namespace pressense::oled_playback;
    std::shared_ptr<Sink> sink;
    try { sink = std::make_shared<Sink>(); }
    catch (...) { if (context && release) release(context); return; }
    sink->context = context;
    sink->emit = emit;
    sink->release = release;
    if (!cancel || !context || !emit || !release ||
        WaitForSingleObject(cancel, 0) != WAIT_TIMEOUT) return;
    // This deadline bounds initial observation authorization, not the time
    // Windows takes to return from a synchronous provider/cleanup call.
    const ULONGLONG begin = GetTickCount64();
    const std::unique_ptr<Observer, decltype(&destroy)> watcher(start_with(sink), destroy);
    if (!watcher) return;
    // Constructed after watcher: local revoke happens before unsubscribe,
    // cancel or apartment teardown that might stall the native service.
    struct RevokeBeforeCleanup {
        const Sink& sink;
        ~RevokeBeforeCleanup() { (void)sink.send(5); }
    } revoke{*sink};
    HANDLE events[]{cancel, wait_handle(watcher.get())};
    bool first = true;
    while (true) {
        const ULONGLONG elapsed = GetTickCount64() - begin;
        if (first && elapsed >= 1500) return;
        const DWORD timeout = first ? static_cast<DWORD>(1500 - elapsed) : INFINITE;
        if (WaitForMultipleObjects(2, events, FALSE, timeout) != WAIT_OBJECT_0 + 1) return;
        std::uint64_t input{}, native_version{};
        {
            const std::lock_guard lock(watcher->signal->publication);
            input = sink->send(2);
            native_version = watcher->signal->version.load(std::memory_order_acquire);
        }
        if (!input || !native_version) return;
        (void)service(watcher.get());
        if (WaitForSingleObject(cancel, 0) != WAIT_TIMEOUT ||
            (first && GetTickCount64() - begin >= 1500)) return;
        if (watcher->failed) return;
        {
            // No Windows/COM provider operation runs while holding this
            // callback-only gate. Effect owner never acquires the mutex.
            const std::lock_guard lock(watcher->signal->publication);
            if (watcher->sample != Sample::Unavailable &&
                !watcher->rebuild->load(std::memory_order_acquire) &&
                watcher->signal->version.load(std::memory_order_acquire) == native_version) {
                const auto state = watcher->sample == Sample::Playing ? 4u : 3u;
                if (sink->send(state, input)) first = false;
            }
        }
    }
}
