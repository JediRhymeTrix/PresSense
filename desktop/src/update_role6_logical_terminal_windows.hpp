#pragma once
#include "update_disposable_launcher_entry_windows.hpp"

namespace pressense::bootstrap {
// The protected measured issuer reports a checked rollback. This frame
// grants no profile, verifier, writer, child-spawn, or activation capability.
using Role6LogicalTerminalFrame = std::array<unsigned char,124>;
Role6LogicalTerminalFrame encode_role6_logical_terminal(
    const ApprovedDisposableCapsule&,ChildIdentity logical,ChildIdentity candidate) noexcept;
int consume_role6_logical_terminal_once() noexcept;
}
