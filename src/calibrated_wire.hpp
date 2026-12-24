#pragma once

#include "calibrated_presence.hpp"

namespace pressense::calibrated {

inline constexpr std::size_t model_header_bytes = 4;
inline constexpr std::size_t model_pose_bytes = 1 + 4 * gates;
inline constexpr std::size_t model_bytes = model_header_bytes + classes * model_pose_bytes;
using ModelBytes = std::array<std::uint8_t, model_bytes>;

// Canonical little-endian byte order. The native profile may split this value
// across the header and four bounded per-pose settings; the byte identity in
// a frozen draft and its holdout must be identical to these reconstructed bytes.
inline std::optional<ModelBytes> encode(const Model& model) {
    if (!model.valid()) return std::nullopt;
    ModelBytes result{};
    result[0] = static_cast<std::uint8_t>(model.version & 255u);
    result[1] = static_cast<std::uint8_t>(model.version >> 8u);
    result[2] = static_cast<std::uint8_t>(model.separation & 255u);
    result[3] = static_cast<std::uint8_t>(model.separation >> 8u);
    std::size_t offset = model_header_bytes;
    for (const auto& state : model.states) {
        result[offset++] = state.tolerance;
        for (const auto& band : state.bands) {
            result[offset++] = band.lower;
            result[offset++] = band.median;
            result[offset++] = band.upper;
            result[offset++] = band.weight;
        }
    }
    return result;
}

inline std::optional<Model> decode(std::span<const std::uint8_t> bytes) {
    if (bytes.size() != model_bytes) return std::nullopt;
    Model result;
    result.version = unsigned(bytes[0]) | (unsigned(bytes[1]) << 8u);
    result.separation = static_cast<std::uint16_t>(unsigned(bytes[2]) | (unsigned(bytes[3]) << 8u));
    std::size_t offset = model_header_bytes;
    for (auto& state : result.states) {
        state.tolerance = bytes[offset++];
        for (auto& band : state.bands)
            band = {bytes[offset++], bytes[offset++], bytes[offset++], bytes[offset++]};
    }
    return result.valid() ? std::optional<Model>{result} : std::nullopt;
}

} // namespace pressense::calibrated
