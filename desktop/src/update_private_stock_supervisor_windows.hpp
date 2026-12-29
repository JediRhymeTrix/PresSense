#pragma once
#include "update_first_regular_supervisor_windows.hpp"
#include "update_stock_psi1_channel_windows.hpp"

namespace pressense::bootstrap {
class FirstStockRuntimeCustodian {
public:
    virtual ~FirstStockRuntimeCustodian()=default;
    // Already retained supervisor owns the exact regular process/Job even
    // after this adapter ends. Fenced outcomes must be reconciled, not retried.
    virtual bool retain_original_runtime_outcome(FirstEnrollmentRuntimeResult&&) noexcept=0;
};
struct ApprovedFirstStockRuntimeSupply final {
    SupervisedStockFirstRequest stock;
    ApprovedStockPsi1Channel protected_record_channel;
    std::optional<ApprovedStockBootstrapPeer> independently_held_bootstrap;
    Handle original_bootstrap_cancel;
    std::shared_ptr<AwardedRegularFirstHandoff> regular;
    std::shared_ptr<FirstStockRuntimeCustodian> custody;
};
std::optional<ApprovedFirstStockRuntimeSupply> take_reviewed_stock_supervisor_boot_once() noexcept;
std::optional<FirstEnrollmentRuntimeResult> run_reviewed_stock_supervisor_once(
    ApprovedFirstStockRuntimeSupply&&) noexcept;
}
