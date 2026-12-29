#pragma once

#include "update_stock_first_parent_windows.hpp"
#include "update_first_custody_pipe_windows.hpp"
#include "update_stock_bootstrap_endpoint_windows.hpp"

namespace pressense::bootstrap {
// This program contract stays internal to the separately commissioned link.
// Only that provider can supply the original stock proof and its continuation.
enum class StockFirstProgramPurpose { unconfigured, legacy_qualification, handoff_original_to_supervisor };
struct StockFirstProgram {
    StockFirstParentOriginal owner;
    LauncherExit (*complete)(StockFirstParent&, EnrollmentCurrent, void*) noexcept{};
    StockFirstProgramPurpose purpose{StockFirstProgramPurpose::unconfigured};
    // Only the original protected source can supply both measured endpoints.
    // The actual stock entry constructs its own one-shot custodial sender.
    std::optional<FirstCustodyPipe> supervisor_pipe;
};
// The commissioned supplier may draw this peer only from its independently
// approved already-held original. Its returned endpoint must be empty.
std::optional<ApprovedStockBootstrapPeer> take_approved_stock_bootstrap_peer_once() noexcept;
// Called only after the entry independently checked that same original peer.
std::optional<StockFirstProgram> acquire_stock_first_program(const ApprovedStockBootstrapPeer&) noexcept;
}
