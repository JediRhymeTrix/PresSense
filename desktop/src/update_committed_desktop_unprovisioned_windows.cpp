#include "update_committed_desktop_bootstrap_windows.hpp"

namespace pressense::bootstrap {
std::optional<HeldCommittedDesktopBoot> take_independent_committed_desktop_boot_once() noexcept {
    // An ordinary link has no measured supervisor. A private role, command
    // marker, inherited pipe or disposable capsule cannot supply this scope.
    return {};
}

std::optional<HeldFirstDesktopBoot> take_independent_first_desktop_boot_once(bool& claimed) noexcept {
    claimed=false;
    return {};
}
std::optional<HeldSuccessorDesktopBoot> take_independent_successor_desktop_boot_once(bool& claimed) noexcept {
    claimed=false;
    return {};
}
}
