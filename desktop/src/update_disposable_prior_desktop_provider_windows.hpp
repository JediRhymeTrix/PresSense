#pragma once
#include "update_disposable_desktop_windows.hpp"
#include "update_disposable_desktop_offer_wire_windows.hpp"

namespace pressense::bootstrap {

// Only the protected native qualification supplier composes this aggregate.
// Capsule is the *already verified* original role6 result, never a role7
// predecessor lease, command/marker or DDO1 frame. The frame offers only the
// read/attribute alias of the real held exclusive writer.
struct ConfiguredRole6PriorDesktopInput final {
    DisposablePriorDesktopOffer original;
    std::shared_ptr<const HeldInstallation> staged_candidate;
    Handle signed_launcher,paired_writer_offer;
    disposable_desktop::OfferScope independently_expected;
};

// Publication happens before pre-main entry in the exact private Desktop;
// failure never moves existing handle custody from the caller.
bool stage_configured_role6_prior_desktop_once(ConfiguredRole6PriorDesktopInput&) noexcept;
bool configured_role6_prior_attempt_observed() noexcept;

}
