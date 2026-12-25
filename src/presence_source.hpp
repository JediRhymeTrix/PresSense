#pragma once

#include "radar.hpp"

#include <optional>
#include <string_view>

namespace pressense {

enum class Occupancy { unknown, absent, present };

struct SourceCapabilities {
    std::string_view adapter;
    bool gate_energy = false;
    bool distance = false;
    bool confidence = false;
};

// Only a fresh, currently owned observation reaches policy. Gate-based sources
// provide samples for profile-specific thresholds. Other sources provide a verdict.
struct PresenceReading {
    Occupancy occupancy = Occupancy::unknown;
    std::optional<Sample> gates;
    std::optional<unsigned> distance_cm;
    std::optional<unsigned> confidence_percent;
};

class Ld2410Source {
public:
    static constexpr SourceCapabilities capabilities() { return {"ld2410-usb", true, false, false}; }
    void reset() { parser_.reset(); }
    std::optional<Sample> push(std::uint8_t byte) {
        const auto decoded = parser_.push_decode(byte);
        if (decoded.engineering) return decoded.engineering->sample;
        return std::nullopt;
    }
private:
    RadarParser parser_;
};

} // namespace pressense
