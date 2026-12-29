#pragma once

#include <string_view>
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
    std::shared_ptr<const SaverStartIdentity> saver_start = {}, std::shared_ptr<MediaResumeSignal> resume = {}) noexcept;
#else
void pause_exposed_media(std::stop_token stop, bool toggle, MediaDeadline cutoff) noexcept;
#endif

// No process, subscription, or timer until a committed idle transition requests
// work. An outstanding best-effort request is never queued or duplicated.
class MediaPauseWorker {
public:
    void cancel() noexcept { thread_.request_stop(); }
#if defined(_WIN32)
    void request(bool toggle, MediaDeadline cutoff, MediaIdleOrigin origin = MediaIdleOrigin::ordinary,
        std::shared_ptr<const SaverStartIdentity> saver_start = {}, std::shared_ptr<MediaResumeSignal> resume = {}) noexcept {
#else
    void request(bool toggle, MediaDeadline cutoff) noexcept {
#endif
        if (MediaClock::now() >= cutoff || busy_.exchange(true)) return;
        try {
#if defined(_WIN32)
            thread_ = std::jthread([this, toggle, cutoff, origin, saver_start = std::move(saver_start), resume = std::move(resume)](std::stop_token stop) {
                pause_exposed_media(stop, toggle, cutoff, origin, saver_start, resume);
#else
            thread_ = std::jthread([this, toggle, cutoff](std::stop_token stop) {
                pause_exposed_media(stop, toggle, cutoff);
#endif
                busy_.store(false);
            });
        } catch (...) {
            busy_.store(false);
        }
    }
private:
    std::atomic_bool busy_{false};
    std::jthread thread_;
};
#endif

}
