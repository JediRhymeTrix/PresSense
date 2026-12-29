#pragma once
#if !defined(PRESSENSE_REVIEWED_STOCK_ISSUER_TARGET) || !defined(PRESSENSE_PRIVATE_STOCK_ORIGIN) || \
    defined(PRESSENSE_PRIVATE_STOCK_ADMIN_RECORD_WORKER) || defined(PRESSENSE_PRIVATE_STOCK_SUPERVISOR)
#error "The reviewed stock supply is for the isolated independently commissioned issuer only"
#endif

#include "update_stock_bootstrap_receipt_windows.hpp"

namespace pressense::bootstrap {
// Issued by the separately reviewed owner/operator transport, before resume.
// Holds both halves of one original. No wire fields or startup arguments
// hydrate this input; the later stock pipe signals receipt only.
struct AlreadyHeldReviewedStockIssuerOriginal final {
    ApprovedStockBootstrapPeer supervisor;
    ApprovedStockLocalBundle local;
    Digest challenge{},binding{};
};
// The exact privately reviewed operator source must implement this capability
// supplier; intentionally no default definition or alternate source here.
std::optional<AlreadyHeldReviewedStockIssuerOriginal> take_already_held_reviewed_stock_issuer_original_once() noexcept;
}
