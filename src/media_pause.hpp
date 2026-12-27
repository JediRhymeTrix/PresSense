#pragma once

#include <string_view>

#if defined(_WIN32) || defined(__linux__)
#include <atomic>
#include <stop_token>
#include <thread>
#endif

namespace pressense {

template <typename Session, typename Unlocked, typename Authorized>
bool media_session_dispatch_permitted(std::string_view origin, Session session, Unlocked unlocked,
                                      Authorized authorized) {
    return !origin.empty() && authorized() && session() == origin && unlocked() &&
           session() == origin && authorized();
}

#if defined(_WIN32) || defined(__linux__)
void pause_exposed_media(std::stop_token stop, bool toggle) noexcept;

// No process, subscription, or timer until a committed idle transition requests
// work. An outstanding best-effort request is never queued or duplicated.
class MediaPauseWorker {
public:
    void cancel() noexcept { thread_.request_stop(); }
    void request(bool toggle) noexcept {
        if (busy_.exchange(true)) return;
        try {
            thread_ = std::jthread([this, toggle](std::stop_token stop) {
                pause_exposed_media(stop, toggle);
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
