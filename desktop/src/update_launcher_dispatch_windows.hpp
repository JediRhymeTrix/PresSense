#pragma once

#include "update_transaction_windows.hpp"

namespace pressense::bootstrap {
// The entry point receives these from a protected provider, not from argv,
// environment, a mutable marker, or self-reported hash.
enum class LauncherRole { first_enrollment, active_slot, recovery, disposable };
// Code 43 is exclusive to the protected disposable branch. It is an
// acknowledgement of local containment, never a successful install or an
// independently proven issuer/witness observation.
enum class LauncherExit : int { completed = 0, denied = 41, fenced = 42, disposable_precommit_reverted = 43 };
using LauncherAction = LauncherExit (*)(void*) noexcept;
LauncherExit dispatch_launcher(LauncherRole, std::uint64_t cutoff,
    EnrollmentCurrent, void*, LauncherAction first, LauncherAction active,
    LauncherAction recover) noexcept;
}
