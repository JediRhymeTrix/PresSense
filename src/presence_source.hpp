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
        if (const auto report = parser_.push(byte)) return report->sample;
        return std::nullopt;
    }
private:
    RadarParser parser_;
};

} // namespace pressense
