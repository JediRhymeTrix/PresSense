#pragma once

#include <string_view>
#include <cstdint>
#include <chrono>

#if defined(_WIN32) || defined(__linux__)
#include <atomic>
#include <memory>
#include <stop_token>
#include <thread>
#endif

namespace pressense {

using MediaClock = std::chrono::steady_clock;
using MediaDeadline = MediaClock::time_point;

// Latest local outcome only. Never contains a player, title, timestamp or
// resume permission. Values are part of the optional PSM2 diagnostic.
enum class MediaResult : unsigned {
    none = 0, checking = 1, no_player = 2, desktop_blocked = 3, expired = 4,
    cancelled = 5, unavailable = 6, accepted = 7, declined = 8, uncertain = 9,
    busy = 10, toggle = 11, saver_blocked = 12,
    resume_waiting = 13, no_receipt = 14, return_retired = 15,
    return_blocked = 16, session_changed = 17, play_accepted = 18,
    play_declined = 19, play_uncertain = 20,
    // Older helper status values 21, 23, 24, 29 and 33–35 stay reserved.
    playback_changed = 22, content_changed = 25, sessions_changed = 26,
    session_missing = 27, play_disabled = 28, return_unconfirmed = 30,
    saver_transition_retired = 31, no_longer_paused = 32,
    return_session_unavailable = 36, return_desktop_unavailable = 37,
    return_saver_unverified = 38, return_scope_changed = 39
};

struct MediaReport {
    void* context = nullptr;
    void (*emit)(void*, MediaResult, std::uint64_t) noexcept = nullptr;
    std::uint64_t (*current)(void*) noexcept = nullptr;
    std::uint64_t capture = 0;

    // Pin an asynchronous request to its original diagnostic lease. An
    // unobserved request cannot become observable when a later lease starts.
    MediaReport bound() const noexcept {
        return current ? MediaReport{context, emit, nullptr, current(context)} : *this;
    }
    void operator()(MediaResult result) const noexcept {
        if (emit) {
            const auto id = current ? current(context) : capture;
            if (id) emit(context, result, id);
        }
    }
};

template <typename Session, typename Unlocked, typename Authorized>
bool media_session_dispatch_permitted(std::string_view origin, Session session, Unlocked unlocked,
                                      Authorized authorized) {
    return !origin.empty() && authorized() && session() == origin && unlocked() &&
           session() == origin && authorized();
}

#if defined(_WIN32) || defined(__linux__)
#if defined(_WIN32)
enum class MediaIdleOrigin { ordinary, accepted_saver };
struct SaverStartIdentity;
class MediaResumeSignal;
void pause_exposed_media(std::stop_token stop, bool toggle, MediaDeadline cutoff, MediaIdleOrigin origin,
    std::shared_ptr<const SaverStartIdentity> saver_start, std::shared_ptr<MediaResumeSignal> resume,
    MediaReport report) noexcept;
#else
void pause_exposed_media(std::stop_token stop, bool toggle, MediaDeadline cutoff) noexcept;
#endif

// No process, subscription, or timer until a committed idle transition requests
// work. An outstanding best-effort request is never queued or duplicated.
class MediaPauseWorker {
public:
    void cancel() noexcept { thread_.request_stop(); }
#if defined(_WIN32)
    explicit MediaPauseWorker(MediaReport report = {}) : report_(report) {}
    bool busy() const noexcept { return busy_.load(); }
    void report(MediaResult result) const noexcept { report_(result); }
    void request(bool toggle, MediaDeadline cutoff, MediaIdleOrigin origin = MediaIdleOrigin::ordinary,
        std::shared_ptr<const SaverStartIdentity> saver_start = {}, std::shared_ptr<MediaResumeSignal> resume = {}) noexcept {
        if (MediaClock::now() >= cutoff) return report_(MediaResult::expired);
        if (busy_.exchange(true)) return report_(MediaResult::busy);
        const auto observer = report_.bound();
        observer(toggle ? MediaResult::toggle : MediaResult::checking);
#else
    void request(bool toggle, MediaDeadline cutoff) noexcept {
        if (MediaClock::now() >= cutoff || busy_.exchange(true)) return;
#endif
        try {
#if defined(_WIN32)
            thread_ = std::jthread([this, toggle, cutoff, origin, capture = observer.capture, saver_start = std::move(saver_start), resume = std::move(resume)](std::stop_token stop) {
                pause_exposed_media(stop, toggle, cutoff, origin, saver_start, resume,
                    MediaReport{report_.context, report_.emit, nullptr, capture});
#else
            thread_ = std::jthread([this, toggle, cutoff](std::stop_token stop) {
                pause_exposed_media(stop, toggle, cutoff);
#endif
                busy_.store(false);
            });
        } catch (...) {
#if defined(_WIN32)
            observer(MediaResult::unavailable);
#endif
            busy_.store(false);
        }
    }
private:
#if defined(_WIN32)
    MediaReport report_;
#endif
    std::atomic_bool busy_{false};
    std::jthread thread_;
};
#endif

}
