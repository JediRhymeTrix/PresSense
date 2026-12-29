#include "update_stock_first_issuer_source_windows.hpp"

namespace pressense::bootstrap {
std::optional<ApprovedStockBootstrapPeer> take_approved_stock_bootstrap_peer_once() noexcept { return {}; }
std::optional<StockFirstProgram> acquire_stock_first_program(const ApprovedStockBootstrapPeer&) noexcept { return {}; }
}
