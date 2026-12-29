#pragma once
#include <string_view>

namespace pressense::developer {

struct LiveSuffix {
    int count;
    bool desktop, developer, allowed;
};

// Internal helper launch option only. It is neither approval to publish
// nor a usable subscription until the exact owning pipe sends a new epoch.
// Do not call this for replay, capture, validation, or one-shot controls.
[[nodiscard]] constexpr LiveSuffix live_suffix(std::string_view second_last, std::string_view last,
                                                bool native_observer_supported) noexcept {
    constexpr auto option = "--developer-events-v1";
    if (last == option) return {0, false, false, false};
    if (last != "--telemetry") return {0, false, false, true};
    if (second_last != option) return {1, true, false, true};
    return {2, true, native_observer_supported, native_observer_supported};
}

} // namespace pressense::developer
