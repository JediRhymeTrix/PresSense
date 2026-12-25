#include "camera_exposure.hpp"

#include <cstdlib>

using pressense::Exposure;
using pressense::ExposureBurst;

int main() {
    constexpr Exposure black{2, 4, 0};
    constexpr Exposure dim{19, 28, 25};
    constexpr Exposure brighter{37, 35, 56};
    ExposureBurst startup;
    if (startup.record(black) || startup.record(black)) return EXIT_FAILURE;
    if (startup.record(dim) != 1 || startup.record(dim) != 2 || startup.dim != 2) return EXIT_FAILURE;
    if (startup.record(brighter) != 1 || startup.record(brighter) != 2) return EXIT_FAILURE;
    ExposureBurst shut;
    for (int i = 0; i != 20; ++i) if (shut.record(black)) return EXIT_FAILURE;
    if (shut.dark != shut.reported || shut.usable) return EXIT_FAILURE;
    if (startup.record({17, 1, 64}) || startup.stable != 0) return EXIT_FAILURE;
    return EXIT_SUCCESS;
}
