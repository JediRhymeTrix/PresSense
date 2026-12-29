#include "update_private_stock_supervisor_windows.hpp"

namespace pressense::bootstrap {
std::optional<ApprovedFirstStockRuntimeSupply> take_reviewed_stock_supervisor_boot_once() noexcept {
    // No settings, env, CLI, suspended PID selector, alternate provider, or
    // protected access added by this dry-build entry.
    return {};
}
}
