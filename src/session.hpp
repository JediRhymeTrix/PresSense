#pragma once

#include "presence.hpp"

namespace pressense {

// A generation belongs to one exclusive OS handle. The display is cleared before that
// handle is released and bytes queued by a previous handle cannot seed a new session.
template<class Engine = Agent>
class SensorSession {
public:
    explicit SensorSession(Engine& agent) : agent_(agent) {}

    std::uint64_t connect(Millis now) {
        parser_.reset();
        active_ = true;
        agent_.reset(now, Reason::connected);
        return ++generation_;
    }

    void disconnect(Millis now) {
        active_ = false;
        parser_.reset();
        agent_.reset(now, Reason::disconnected);
    }

    void flush() { parser_.reset(); }

    std::optional<Sample> decode(std::uint64_t generation, std::uint8_t byte) {
        if (!active_ || generation != generation_) return std::nullopt;
        if (const auto report = parser_.push(byte)) return report->sample;
        return std::nullopt;
    }

private:
    Engine& agent_;
    RadarParser parser_;
    std::uint64_t generation_ = 0;
    bool active_ = false;
};

} // namespace pressense
