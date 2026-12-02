#include "effects.hpp"

#include <algorithm>
#include <charconv>
#include <cmath>
#include <cstdint>
#include <numbers>
#include <stdexcept>

namespace pressense {

std::optional<Animation> animation_by_name(std::string_view value) {
    const auto it = std::find(animation_names.begin(), animation_names.end(), value);
    if (it == animation_names.end()) return std::nullopt;
    return static_cast<Animation>(it - animation_names.begin());
}

std::string_view name(Animation animation) {
    return animation_names[static_cast<std::size_t>(animation)];
}

EffectCurve parse_effect_curve(std::string_view text) {
    EffectCurve curve{};
    for (std::size_t i = 0; i < curve.size(); ++i) {
        const auto comma = text.find(',');
        auto token = text.substr(0, comma);
        const auto first = token.find_first_not_of(" \t");
        if (first == token.npos || (comma == text.npos) != (i == curve.size() - 1)) {
            throw std::runtime_error("effect_curve requires five comma-separated integers");
        }
        token = token.substr(first, token.find_last_not_of(" \t") - first + 1);
        const auto result = std::from_chars(token.data(), token.data() + token.size(), curve[i]);
        if (result.ec != std::errc{} || result.ptr != token.data() + token.size() ||
            curve[i] < 0 || curve[i] > 1000) {
            throw std::runtime_error("effect_curve values must be between 0 and 1000");
        }
        text.remove_prefix(comma == text.npos ? text.size() : comma + 1);
    }
    if (curve.front() != 0 || curve.back() != 1000 || !std::is_sorted(curve.begin(), curve.end())) {
        throw std::runtime_error("effect_curve must start at 0, end at 1000, and never decrease");
    }
    return curve;
}

bool has_pattern(Animation effect) {
    return effect == Animation::crt || effect == Animation::spiral ||
           effect == Animation::wave || effect == Animation::dissolve;
}

namespace {

using Thresholds = std::array<int, mask_columns * mask_rows>;

Thresholds build_field(Animation effect) {
    Thresholds thresholds{};
    for (int row = 0; row < mask_rows; ++row) {
        for (int col = 0; col < mask_columns; ++col) {
            const auto i = static_cast<std::size_t>(row * mask_columns + col);
            const double y = 2.0 * (row + 0.5) / mask_rows - 1.0;
            const double x = 2.0 * (col + 0.5) / mask_columns - 1.0;
            double phase = 0.0;
            switch (effect) {
            case Animation::spiral: {
                const double radius = std::hypot(x, y) / std::numbers::sqrt2;
                const double turn = std::atan2(y, x) / (2 * std::numbers::pi) + 0.5;
                const double helix = turn + 1.25 * radius;
                phase = (helix - std::floor(helix)) * 0.55 + radius * 0.45;
                break;
            }
            case Animation::wave:
                phase = 0.5 + 0.34 * x + 0.15 * std::sin(3.5 * y + x);
                break;
            case Animation::dissolve: {
                auto cell = static_cast<std::uint32_t>(i) + 1;
                cell ^= cell >> 16;
                cell *= 0x7feb352dU;
                cell ^= cell >> 15;
                cell *= 0x846ca68bU;
                cell ^= cell >> 16;
                thresholds[i] = 1 + static_cast<int>(cell % 999);
                continue;
            }
            default: phase = 1.0 - std::abs(y); break;
            }
            thresholds[i] = 1 + static_cast<int>(std::clamp(phase, 0.0, 1.0) * 998);
        }
    }
    return thresholds;
}

const Thresholds& field(Animation effect) {
    static const auto crt = build_field(Animation::crt);
    static const auto spiral = build_field(Animation::spiral);
    static const auto wave = build_field(Animation::wave);
    static const auto dissolve = build_field(Animation::dissolve);
    if (effect == Animation::spiral) return spiral;
    if (effect == Animation::wave) return wave;
    if (effect == Animation::dissolve) return dissolve;
    return crt;
}

} // namespace

Mask animation_mask(Animation effect, int coverage) {
    Mask filled{};
    if (coverage >= 1000 || !has_pattern(effect)) {
        filled.fill(true);
    } else if (coverage > 0) {
        const auto& thresholds = field(effect);
        std::transform(thresholds.begin(), thresholds.end(), filled.begin(),
                       [coverage](int value) { return value <= coverage; });
    }
    return filled;
}

Shade animation_frame(Animation effect, int start, int target, int progress,
                      int intensity, int black_point, const EffectCurve& curve) {
    const auto time = std::clamp(progress, 0, 1000);
    if (time == 1000 || effect == Animation::instant) return {target};
    if (time == 0) return {start};
    const auto segment = static_cast<std::size_t>(time / 250);
    const auto midpoint = time % 250;
    // Keep the optional flicker envelope on its own fixed, linear timebase.
    const auto t = effect == Animation::flicker ? time :
        curve[segment] + midpoint * (curve[segment + 1] - curve[segment]) / 250;
    if (t == 0) return {start};
    if (t == 1000) return {target};
    intensity = std::clamp(intensity, 0, 100);
    black_point = std::clamp(black_point, 0, 35);
    // Adjust the effect's darkness curve. The compositor leaves display calibration alone.
    const auto darker = t + t * (1000 - t) * black_point / 100'000;
    const auto blend = [start, target](int amount) {
        return start + (target - start) * amount / 1000;
    };
    if (has_pattern(effect) && start == 0 && intensity > 0) {
        return {blend(darker + (1000 - darker) * intensity / 100), darker, effect};
    }

    int shaped = darker;
    if (effect == Animation::flicker) {
        // One shallow dip during the entire transition. Agent also enforces a minimum duration.
        const auto depth = std::min(3, target / 10) * intensity / 100;
        const auto envelope = std::max(0, 250 - std::abs(darker - 500));
        const auto modulation = (target - start) * darker * 250 - depth * envelope * 1000;
        return {std::clamp(start + modulation / 250'000, 0, target)};
    }
    if (effect != Animation::linear) {
        shaped = darker * darker * (3000 - 2 * darker) / 1'000'000;
        shaped = darker + (shaped - darker) * intensity / 100;
    }
    return {blend(shaped)};
}

} // namespace pressense
