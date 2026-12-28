#pragma once

#include "windows_verified_preview.hpp"

#include <array>
#include <charconv>
#include <string_view>

namespace pressense::verified_preview {

struct WireLine {
    std::array<std::uint8_t, 160> bytes{};
    std::size_t used = 0;
};

enum class WireEvent { attached, sample, lost };

inline WireLine ps2_line(std::uint64_t epoch, std::uint64_t at, WireEvent type,
                         const Sample* sample = nullptr) {
    WireLine line;
    if (epoch == 0 || at == 0 || (type == WireEvent::sample) != (sample != nullptr)) return line;
    bool fits = true;
    auto append = [&](std::string_view text) {
        if (text.size() > line.bytes.size() - line.used) { fits = false; return; }
        for (auto c : text) line.bytes[line.used++] = static_cast<std::uint8_t>(c);
    };
    auto decimal = [&](auto value) {
        char digits[24]{};
        const auto result = std::to_chars(digits, digits + sizeof digits, value);
        if (result.ec != std::errc{}) fits = false;
        else append({digits, static_cast<std::size_t>(result.ptr - digits)});
    };
    append("PS2 ");
    decimal(epoch);
    append(" ");
    decimal(at);
    if (type == WireEvent::attached) append(" attached");
    else if (type == WireEvent::lost) append(" lost");
    else {
        // Private owner decodes only raw gate energies, not a live presence
        // conclusion. The legacy DesktopBridge retains its own state/gate.
        append(" frame unknown -1 0");
        for (auto energy : sample->motion) { append(" "); decimal(unsigned(energy)); }
        for (auto energy : sample->still) { append(" "); decimal(unsigned(energy)); }
    }
    if (!fits) line.used = 0;
    return line; // Callback receives an individual line, without delimiters.
}

} // namespace pressense::verified_preview
