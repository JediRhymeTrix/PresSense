#pragma once

#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <mutex>
#include <optional>
#include <string_view>
#include <variant>

namespace pressense::developer {

// These are effects of the committed controller, never raw observations. No
// string supplied by a sensor, display, user, file, or HTTP target enters an event.
enum class Direction : std::uint8_t { away, returning };
// Desktop-owned records belong to the Rust registry, not the native PSE1 wire.
#define PRESSENSE_DESKTOP_DEVELOPER_EVENT(id, wire, settings, cli, mcp, developer, webhook)
enum class EventName : std::uint8_t {
#define PRESSENSE_DEVELOPER_EVENT(id, wire, settings, cli, mcp, developer, webhook) id,
#define PRESSENSE_DEVELOPER_ACTION(id, wire)
#include "developer_events_registry.inc"
#undef PRESSENSE_DEVELOPER_ACTION
#undef PRESSENSE_DEVELOPER_EVENT
};
enum class DisplayAction : std::uint8_t {
#define PRESSENSE_DEVELOPER_EVENT(id, wire, settings, cli, mcp, developer, webhook)
#define PRESSENSE_DEVELOPER_ACTION(id, wire) id,
#include "developer_events_registry.inc"
#undef PRESSENSE_DEVELOPER_ACTION
#undef PRESSENSE_DEVELOPER_EVENT
};
enum class Surface : std::uint8_t { settings, cli_read, mcp_read, developer, webhook };

struct Descriptor {
    EventName name;
    std::string_view wire;
    std::uint8_t surfaces;
    [[nodiscard]] constexpr bool declared(Surface surface) const noexcept {
        const auto bit = static_cast<unsigned>(surface);
        return bit < 5 && (surfaces & (1U << bit)) != 0;
    }
};
inline constexpr auto descriptors = std::to_array<Descriptor>({
#define PRESSENSE_DEVELOPER_EVENT(id, wire, settings, cli, mcp, developer, webhook) \
    {EventName::id, wire, (settings | (cli << 1) | (mcp << 2) | (developer << 3) | (webhook << 4))},
#define PRESSENSE_DEVELOPER_ACTION(id, wire)
#include "developer_events_registry.inc"
#undef PRESSENSE_DEVELOPER_ACTION
#undef PRESSENSE_DEVELOPER_EVENT
});
enum class Trigger : std::uint8_t { away, returning, recovery, early_evidence, manual, policy };
enum class Scope : std::uint8_t { session, scoped_outputs, individual_output };
struct ConfirmedPresence { Direction direction; };
struct WillDispatch { DisplayAction action; Trigger trigger; Scope scope; };
using Payload = std::variant<ConfirmedPresence, WillDispatch>;
enum class PresenceState : std::uint8_t { unknown, occupied, pending, away };

inline constexpr std::uint32_t schema_version = 1;

[[nodiscard]] constexpr EventName identify(Payload payload) noexcept {
    if (const auto* p = std::get_if<ConfirmedPresence>(&payload)) {
        return p->direction == Direction::away ? EventName::PresenceAway : EventName::PresenceReturn;
    }
    return EventName::DisplayWillRun;
}

[[nodiscard]] constexpr std::string_view event_name(Payload payload) noexcept {
    const auto id = identify(payload);
    for (const auto& entry : descriptors) if (entry.name == id) return entry.wire;
    return "";
}

[[nodiscard]] constexpr std::string_view action_name(DisplayAction action) noexcept {
    switch (action) {
#define PRESSENSE_DEVELOPER_EVENT(id, wire, settings, cli, mcp, developer, webhook)
#define PRESSENSE_DEVELOPER_ACTION(id, wire) case DisplayAction::id: return wire;
#include "developer_events_registry.inc"
#undef PRESSENSE_DEVELOPER_ACTION
#undef PRESSENSE_DEVELOPER_EVENT
    }
    return "";
}

#undef PRESSENSE_DESKTOP_DEVELOPER_EVENT

// Feed only accepted presence changes from one continuous monitoring epoch.
// A loss or pause breaks the episode; reconnection is not itself a Return.
class PresenceEdges {
public:
    [[nodiscard]] std::optional<ConfirmedPresence> accept(PresenceState state) noexcept {
        const auto last = state_;
        if (state == PresenceState::pending ||
            (state == PresenceState::away && last == PresenceState::unknown)) return std::nullopt;
        state_ = state;
        if (state == PresenceState::away && last == PresenceState::occupied) return ConfirmedPresence{Direction::away};
        if (state == PresenceState::occupied && last == PresenceState::away) return ConfirmedPresence{Direction::returning};
        return std::nullopt;
    }
    void prime_occupied() noexcept {
        if (state_ == PresenceState::unknown) state_ = PresenceState::occupied;
    }
    void reset() noexcept { state_ = PresenceState::unknown; }

private:
    PresenceState state_ = PresenceState::unknown;
};

// Single native policy-owner observer. The owner supplies a verified source
// incarnation and a nonblocking sink; this never validates source identity,
// selects a backend, changes eligibility, or owns the physical operation.
class LiveTap {
public:
    using Offer = void (*)(void*, std::uint64_t, std::uint64_t, Payload) noexcept;

    bool bind(std::uint64_t epoch, void* context, Offer offer) noexcept {
        if (!epoch || epoch <= newest_ || !context || !offer) return false;
        newest_ = epoch;
        context_ = context;
        offer_ = offer;
        edges_.reset();
        return true;
    }

    void retire(std::uint64_t epoch) noexcept {
        if (epoch != newest_) return;
        offer_ = nullptr;
        context_ = nullptr;
        edges_.reset();
    }

    // Call with an accepted detector verdict, not a frame, probable posture,
    // pending camera, action success, or display state. Duplicate stable state
    // is harmless. The source owner retires on pause, loss, mode or route change.
    void confirmed(std::uint64_t epoch, std::uint64_t time, PresenceState state) noexcept {
        if (!offer_ || epoch != newest_) return;
        if (const auto edge = edges_.accept(state)) offer_(context_, epoch, time, *edge);
    }

    // Invoke only at the final eligible dispatch boundary, immediately before
    // the actual backend call. A failed offer can't veto that call. Recovery
    // actions are typed separately and never prime a presence episode.
    void will_dispatch(std::uint64_t epoch, std::uint64_t time, WillDispatch action) noexcept {
        if (!offer_ || epoch != newest_ || action_name(action.action).empty()) return;
        offer_(context_, epoch, time, action);
    }

private:
    std::uint64_t newest_ = 0;
    void* context_ = nullptr;
    Offer offer_ = nullptr;
    PresenceEdges edges_;
};

struct Record {
    std::uint64_t epoch;
    std::uint64_t sequence;
    std::uint64_t monotonic_ms;
    Payload payload;
};

enum class Admission : std::uint8_t { queued, closed, dropped };

// Create one queue lazily for an explicitly enabled stream. Producers never
// wait, never format JSON, and never own the slow listener or the network.
// Consumers may wait for each other off the dispatch path, but should not keep
// the queue locked while doing downstream work. Disable closes and discards;
// enabling again must create a new queue with a fresh, nonzero stream epoch.
class Queue {
public:
    static constexpr std::size_t capacity = 32;
    explicit Queue(std::uint64_t epoch) noexcept : epoch_(epoch), open_(epoch != 0) {}

    [[nodiscard]] Admission try_push(std::uint64_t monotonic_ms, Payload payload) noexcept {
        if (!open_.load(std::memory_order_acquire)) return Admission::closed;
        try {
            std::unique_lock lock(mutex_, std::try_to_lock);
            if (!lock.owns_lock()) return pressure();
            if (!open_.load(std::memory_order_acquire)) return Admission::closed;
            if (size_ == capacity || last_sequence_ == std::numeric_limits<std::uint64_t>::max()) return pressure();
            items_[(head_ + size_) % capacity] = {epoch_, ++last_sequence_, monotonic_ms, payload};
            ++size_;
            return Admission::queued;
        } catch (...) {
            // An observer failure must never suppress an otherwise eligible action.
            return pressure();
        }
    }

    [[nodiscard]] std::optional<Record> take() {
        const std::lock_guard lock(mutex_);
        if (!open_.load(std::memory_order_acquire) || size_ == 0) return std::nullopt;
        const auto item = items_[head_];
        head_ = (head_ + 1) % capacity;
        --size_;
        return item;
    }

    [[nodiscard]] std::uint64_t dropped() const noexcept { return dropped_.load(std::memory_order_relaxed); }
    [[nodiscard]] bool open() const noexcept { return open_.load(std::memory_order_acquire); }

    void close() {
        // Invalidate the stream even if an off-path consumer holds the mutex.
        open_.store(false, std::memory_order_release);
        const std::lock_guard lock(mutex_);
        size_ = 0;
    }

private:
    [[nodiscard]] Admission pressure() noexcept {
        dropped_.fetch_add(1, std::memory_order_relaxed);
        return Admission::dropped;
    }

    static_assert(std::atomic<std::uint64_t>::is_always_lock_free, "event pressure accounting must not block dispatch");
    const std::uint64_t epoch_;
    std::atomic<bool> open_;
    std::atomic<std::uint64_t> dropped_{0};
    std::mutex mutex_;
    std::array<Record, capacity> items_{};
    std::size_t head_{0};
    std::size_t size_{0};
    std::uint64_t last_sequence_{0};
};

} // namespace pressense::developer
