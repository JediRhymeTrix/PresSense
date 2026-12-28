#include "media_resume_signal.hpp"

#include <cstdlib>
#include <future>
#include <thread>

using namespace pressense;
using namespace std::chrono_literals;

namespace {
void check(bool condition) { if (!condition) std::abort(); }
}

int main() {
    for (const bool cancel : {false, true}) {
        auto now = MediaClock::now();
        MediaResumeSignal signal(now + 5s);
        std::promise<MediaDeadline> result;
        auto future = result.get_future();
        std::jthread waiter([&](std::stop_token token) { result.set_value(signal.wait_for_return(token)); });
        check(signal.pause_allowed(now));
        signal.tentative_return();
        check(!signal.pause_allowed(now) && !signal.return_allowed(now));
        if (cancel) signal.revoke();
        signal.confirmed_return(now + 1ms, now + 3s);
        check(future.wait_for(2s) == std::future_status::ready);
        check(future.get() == (cancel ? MediaDeadline{} : now + 3s));
        check(signal.return_allowed(now + 2ms) == !cancel);
        check(!signal.return_allowed(now + 3s));
    }
    {
        MediaResumeSignal signal(MediaClock::now() + 5s);
        std::stop_source stop;
        stop.request_stop();
        check(signal.wait_for_return(stop.get_token()) == MediaDeadline{});
    }
    {
        const auto now = MediaClock::now();
        MediaResumeSignal signal(now);
        signal.confirmed_return(now, now + 5s);
        check(!signal.pause_allowed(now) && !signal.return_allowed(now));
        check(signal.wait_for_return({}) == MediaDeadline{});
    }
}
