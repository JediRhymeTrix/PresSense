#include "../desktop/src/oled_playback_cover.hpp"

int main() {
    using pressense::guarded_playback_cover;
    bool current = true;
    int show = 0, raise = 0, update = 0;
    const auto valid = [&] { return current; };
    const auto shown = [&] { ++show; return true; };
    const auto raised = [&] { ++raise; return true; };
    const auto updated = [&] { ++update; };
    if (guarded_playback_cover([&] { current = false; return true; },
        valid, shown, raised, updated) || show || raise || update) return 1;
    current = true;
    if (guarded_playback_cover([] { return true; }, valid,
        [&] { ++show; current = false; return true; }, raised, updated) ||
        show != 1 || raise || update) return 2;
    current = true;
    if (guarded_playback_cover([] { return true; }, valid, shown,
        [&] { ++raise; current = false; return true; }, updated) ||
        show != 2 || raise != 1 || update) return 3;
    current = true;
    if (!guarded_playback_cover([] { return true; }, valid, shown, raised, updated) ||
        show != 3 || raise != 2 || update != 1) return 4;
    // Ignore was valid before the native desktop check, but Require now
    // wins and there is no playback proof for the old permit.
    current = true;
    if (pressense::guarded_playback_raise([&] { current = false; return true; },
        valid, raised) || raise != 2) return 5;
    current = true;
    if (pressense::guarded_playback_raise([] { return true; }, valid,
        [&] { ++raise; current = false; return true; }) || raise != 3) return 6;
    return 0;
}
