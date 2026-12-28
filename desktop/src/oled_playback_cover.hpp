#pragma once

namespace pressense {
template <typename Desktop, typename Current, typename Raise>
bool guarded_playback_raise(Desktop desktop, Current still_current, Raise raise) {
    return desktop() && still_current() && raise() && still_current();
}

// All closures synchronous. A slow desktop check cannot carry a prior
// media proof forward to actual visibility or follow-up raise.
template <typename Desktop, typename Current, typename Show, typename Raise, typename Update>
bool guarded_playback_cover(Desktop desktop, Current still_current,
                            Show show, Raise raise, Update update) {
    if (!desktop() || !still_current() || !show() ||
        !still_current() || !raise() || !still_current()) return false;
    update();
    return still_current();
}
}
