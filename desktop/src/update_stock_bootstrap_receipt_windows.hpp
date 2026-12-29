#pragma once
#include "update_stock_first_issuer_source_windows.hpp"
#include "update_stock_first_origin_windows.hpp"
#include "update_stock_psi1_prepared_record_windows.hpp"

namespace pressense::bootstrap {
// Entire input is prepared from the independently commissioned local actor.
// Inherited bytes never supply handles, display paths, policy, or a lease.
struct ApprovedStockLocalBundle final {
    StockFirstProgram program;
    ProtectedStockOriginInput origin;
    Digest request_sha256{},prefix_sha256{};
    std::optional<PreparedStockPsi1Namespace> prepared_record_namespace;
};
std::optional<ApprovedStockLocalBundle> take_prepared_stock_local_bundle_once() noexcept;
}
