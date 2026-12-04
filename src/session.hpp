#pragma once

#include "presence.hpp"

namespace pressense {

// A generation belongs to one exclusive OS handle. The display is cleared before that
// handle is released and bytes queued by a previous handle cannot seed a new session.
template<class Engine = Agent, class Source = Ld2410Source>
class SensorSession {
public:
    explicit SensorSession(Engine& agent) : agent_(agent) {}

    std::uint64_t connect(Millis now, std::string_view identity = {}) {
        source_.reset();
        active_ = true;
        identity_ = identity;
        last_delivery_.reset();
        agent_.reset(now, Reason::connected);
        return ++generation_;
    }

    void disconnect(Millis now, Reason reason = Reason::disconnected) {
        active_ = false;
        identity_.clear();
        last_delivery_.reset();
        source_.reset();
        agent_.reset(now, reason);
    }

    void flush() { source_.reset(); }

    std::string_view device_identity() const { return identity_; }

    static constexpr SourceCapabilities capabilities() { return Source::capabilities(); }

    // Event adapters may submit readings without implementing a byte-stream parser.
    bool accept(std::uint64_t generation, Millis now, const PresenceReading& reading) {
        if (!active_ || generation != generation_ || (last_delivery_ && now < *last_delivery_)) return false;
        last_delivery_ = now;
        agent_.observe_reading(now, reading);
        return true;
    }

    std::optional<Sample> decode(std::uint64_t generation, std::uint8_t byte) {
        if (!active_ || generation != generation_) return std::nullopt;
        return source_.push(byte);
    }

private:
    Engine& agent_;
    Source source_;
    std::string identity_;
    std::optional<Millis> last_delivery_;
    std::uint64_t generation_ = 0;
    bool active_ = false;
};

} // namespace pressense
