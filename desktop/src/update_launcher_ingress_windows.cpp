#include "update_launcher_ingress_windows.hpp"
#include "update_disposable_supplier_windows.hpp"
#include "update_first_supplier_windows.hpp"
#include "update_committed_launcher_bootstrap_windows.hpp"

namespace pressense::bootstrap {
int run_managed_launcher() noexcept {
    const auto disposable=stage_disposable_from_native_entry();
    if(disposable==DisposableStartupIntake::denied)return static_cast<int>(LauncherExit::denied);
    if(disposable==DisposableStartupIntake::ordinary){
        // A recognized but refused committed launcher never falls into FIRST.
        const auto normal=stage_committed_launcher_from_native_entry();
        if(normal==CommittedLauncherIntake::denied ||
            (normal==CommittedLauncherIntake::ordinary && stage_measured_first_from_native_entry()==FirstStartupIntake::denied))
            return static_cast<int>(LauncherExit::denied);
    }
    auto ingress = acquire_protected_launcher_ingress();
    if (!ingress) return static_cast<int>(LauncherExit::denied);
    auto& scope = *ingress;
    const auto role = scope.role();
    if (role == LauncherRole::disposable)
        return static_cast<int>(scope.disposable().value_or(LauncherExit::denied));
    const auto cutoff = scope.original_cutoff();
    const auto current = [](void* p) noexcept { return static_cast<LauncherIngress*>(p)->current(); };
    const auto first = [](void* p) noexcept { return static_cast<LauncherIngress*>(p)->first_enrollment(); };
    const auto active = [](void* p) noexcept { return static_cast<LauncherIngress*>(p)->active_slot(); };
    const auto recover = [](void* p) noexcept { return static_cast<LauncherIngress*>(p)->recovery(); };
    return static_cast<int>(dispatch_launcher(role, cutoff, current, &scope, first, active, recover));
}
}
