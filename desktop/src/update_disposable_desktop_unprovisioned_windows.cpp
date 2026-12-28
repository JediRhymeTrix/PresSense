#include "update_disposable_desktop_windows.hpp"

namespace pressense::bootstrap {
#if !defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
std::optional<DisposablePriorDesktopOffer> acquire_disposable_prior_desktop_offer() noexcept {
    return {};
}
#endif
std::optional<DisposableDesktopOffer> acquire_disposable_desktop_offer() noexcept {
    return {};
}
}
