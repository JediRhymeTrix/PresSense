#include "update_launcher_dispatch_windows.hpp"

namespace pressense::bootstrap {
LauncherExit dispatch_launcher(const LauncherRole role, const std::uint64_t cutoff,
    const EnrollmentCurrent current, void* const state, const LauncherAction first,
    const LauncherAction active, const LauncherAction recover) noexcept {
    if (!current || GetTickCount64() >= cutoff || !current(state) ||
        GetTickCount64() >= cutoff) return LauncherExit::denied;
    LauncherAction selected{};
    switch (role) {
    case LauncherRole::first_enrollment: selected = first; break;
    case LauncherRole::active_slot: selected = active; break;
    case LauncherRole::recovery: selected = recover; break;
    case LauncherRole::disposable: return LauncherExit::denied;
    }
    // Do not fall back to another role when action/authority is missing.
    // The chosen routine retains its own scope fence through actual effects.
    return selected ? selected(state) : LauncherExit::denied;
}
}
