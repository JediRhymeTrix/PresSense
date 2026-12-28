#pragma once
#include <array>
#include <cstddef>
#include <string_view>

namespace pressense::bootstrap::first_issuer_pins {
using ImageDigest = std::array<unsigned char, 32>;

struct DomainPins {
    std::string_view issuer, verifier;
};
struct BuildPins {
    DomainPins production, disposable;
};

constexpr bool canonical_pin(std::string_view pin) noexcept {
    if (pin.size() != 64) return false;
    bool nonzero = false;
    for (const char c : pin) {
        if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f'))) return false;
        nonzero = nonzero || c != '0';
    }
    return nonzero;
}
constexpr bool exact_pin(std::string_view pin, const ImageDigest& observed) noexcept {
    constexpr char hex[] = "0123456789abcdef";
    if (!canonical_pin(pin)) return false;
    for (std::size_t i = 0; i < observed.size(); ++i)
        if (pin[2*i] != hex[observed[i] >> 4] || pin[2*i+1] != hex[observed[i] & 15]) return false;
    return true;
}
constexpr bool separated(const BuildPins& set) noexcept {
    const std::array values{set.production.issuer, set.production.verifier,
        set.disposable.issuer, set.disposable.verifier};
    for (std::size_t i = 0; i < values.size(); ++i) {
        if (!canonical_pin(values[i])) return false;
        for (std::size_t j = 0; j < i; ++j)
            if (values[i] == values[j]) return false;
    }
    return true;
}
// Image matching is a prerequisite, never a verifier verdict or admission.
constexpr bool matches_production(const BuildPins& set, const ImageDigest& issuer,
    const ImageDigest& verifier) noexcept {
    return separated(set) && exact_pin(set.production.issuer, issuer) && exact_pin(set.production.verifier, verifier);
}
constexpr bool matches_disposable(const BuildPins& set, const ImageDigest& issuer,
    const ImageDigest& verifier) noexcept {
    return separated(set) && exact_pin(set.disposable.issuer, issuer) && exact_pin(set.disposable.verifier, verifier);
}
}
