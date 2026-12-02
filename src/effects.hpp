#pragma once

#include <array>
#include <optional>
#include <string_view>

namespace pressense {

enum class Animation { instant, linear, ease, crt, spiral, wave, flicker, dissolve };
inline constexpr std::array<std::string_view, 8> animation_names{
    "instant", "linear", "ease", "crt", "spiral", "wave", "flicker", "dissolve"
};

std::optional<Animation> animation_by_name(std::string_view name);
std::string_view name(Animation animation);
bool has_pattern(Animation animation);

struct Shade {
    int opacity = 0;
    int coverage = 1000; // Progress in thousandths for pattern effects.
    Animation pattern = Animation::instant;
    bool operator==(const Shade&) const = default;
};

constexpr int mask_columns = 32;
constexpr int mask_rows = 18;
using EffectCurve = std::array<int, 5>;
inline constexpr EffectCurve default_effect_curve{0, 250, 500, 750, 1000};
EffectCurve parse_effect_curve(std::string_view text);
using Mask = std::array<bool, mask_columns * mask_rows>;

Mask animation_mask(Animation effect, int coverage);
Shade animation_frame(Animation effect, int start, int target, int progress,
                      int intensity, int black_point,
                      const EffectCurve& curve = default_effect_curve);

} // namespace pressense
