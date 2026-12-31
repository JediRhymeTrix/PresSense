#pragma once

#include "presence.hpp"

#include <iterator>

namespace pressense {

// A previously open reader may fail without another hot-plug event.
// Opening a handle alone is not proof of recovery. Bound retries until a
// fresh decoded report, then go back to normal event-driven operation.
class SerialReconnect {
public:
    void failed(Millis now) noexcept {
        constexpr Millis delays[] = {0, 250, 1000, 4000};
        due_.reset();
        if (attempt_ < std::size(delays)) due_ = now + delays[attempt_++];
    }
    void opened() noexcept { due_.reset(); }
    void report() noexcept { opened(); attempt_ = 0; }
    std::optional<Millis> remaining(Millis now, bool eligible) const noexcept {
        if (!eligible || !due_) return {};
        return *due_ > now ? *due_ - now : 0;
    }
private:
    std::optional<Millis> due_;
    unsigned attempt_ = 0;
};

// A generation belongs to one exclusive OS handle. The display is cleared before that
// handle is released and bytes queued by a previous handle cannot seed a new session.
template<class Engine = Agent, class Source = Ld2410Source>
class SensorSession {
public:
    explicit SensorSession(Engine& agent) : agent_(agent) {}

    std::uint64_t connect(Millis now, std::string_view identity = {}) {
        flush();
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

    void flush() { source_.reset(); partial_since_.reset(); }

    // One monotonic host timestamp per read. Never join a pre-gap prefix to
    // a later suffix, even if neither read contained a complete report.
    bool begin_batch(std::uint64_t generation, Millis now) {
        if (!active_ || generation != generation_ || (last_delivery_ && now < *last_delivery_)) return false;
        if (partial_since_ && now - *partial_since_ >= agent_.presence().stale_ms()) flush();
        if (!partial_since_) partial_since_ = now;
        last_delivery_ = now;
        return true;
    }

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
        if (auto sample = source_.push(byte)) {
            partial_since_ = last_delivery_;
            return sample;
        }
        return std::nullopt;
    }

private:
    Engine& agent_;
    Source source_;
    std::string identity_;
    std::optional<Millis> last_delivery_, partial_since_;
    std::uint64_t generation_ = 0;
    bool active_ = false;
};

} // namespace pressense
