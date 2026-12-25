#pragma once

#include <algorithm>
#include <cstdlib>

namespace pressense {

struct Exposure {
    unsigned mean;
    unsigned spread;
    unsigned above_noise;
    int quality() const {
        if (mean < 7 || above_noise < 8) return 0;
        if (mean >= 32) return spread >= 10 ? 2 : 0;
        return spread >= 14 ? 1 : 0;
    }
};

struct ExposureBurst {
    unsigned reported = 0;
    unsigned dark = 0;
    unsigned dim = 0;
    unsigned usable = 0;
    unsigned last_mean = 0;
    unsigned stable = 0;

    // A single surviving frame or rapid auto-exposure jump is not a usable burst.
    unsigned record(Exposure frame) {
        ++reported;
        const auto quality = frame.quality();
        if (!quality) {
            ++dark;
            stable = 0;
            return stable;
        }
        ++usable;
        if (quality == 1) ++dim;
        const auto delta = std::abs(static_cast<int>(frame.mean) - static_cast<int>(last_mean));
        stable = stable && delta <= 14 ? stable + 1 : 1;
        last_mean = frame.mean;
        return stable;
    }
};

} // namespace pressense
