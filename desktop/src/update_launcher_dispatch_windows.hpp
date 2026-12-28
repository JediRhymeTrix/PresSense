#pragma once

#include "update_transaction_windows.hpp"

namespace pressense::bootstrap {
// The entry point receives these from a protected provider, not from argv,
// environment, a mutable marker, or self-reported hash.
enum class LauncherRole { first_enrollment, active_slot, recovery, disposable };
enum class LauncherExit : int { completed = 0, denied = 41, fenced = 42 };
using LauncherAction = LauncherExit (*)(void*) noexcept;
LauncherExit dispatch_launcher(LauncherRole, std::uint64_t cutoff,
    EnrollmentCurrent, void*, LauncherAction first, LauncherAction active,
    LauncherAction recover) noexcept;
}
