#include "update_committed_launcher_bootstrap_windows.hpp"
#include "update_standard_interactive_windows.hpp"

#include <atomic>
#include <utility>

namespace pressense::bootstrap {
CommittedLauncherIntake stage_committed_launcher_from_native_entry() noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set())return CommittedLauncherIntake::denied;
    auto original=take_independent_committed_launcher_boot_once();
    if(!original.recognized)
        return (original.supply || original.first)?CommittedLauncherIntake::denied:CommittedLauncherIntake::ordinary;
    if(static_cast<bool>(original.supply)==static_cast<bool>(original.first)
        || !standard_interactive_token())return CommittedLauncherIntake::denied;
    if(original.first){
        auto& x=*original.first;
        const auto now=GetTickCount64();
        if(!x.current || !x.held_original || !x.first_authority || !x.runtime || !x.startup || !x.job
            || now>=x.fresh_startup_cutoff || x.fresh_startup_cutoff-now>5000
            || x.authenticated_first.inventory!=x.active.pinned_inventory()
            || !x.first_authority->matches_retired_first(x.authenticated_first,x.active,x.fresh_startup_cutoff))
            return CommittedLauncherIntake::denied;
        auto owner=ProtectedActiveOwner::authorize(std::move(x.active),std::move(x.job),
            x.authenticated_first.enrollment,x.fresh_startup_cutoff,std::move(x.startup),x.current,std::move(x.held_original));
        if(!owner || !publish_first_launcher_runtime(std::move(*owner),x.authenticated_first,
            std::move(x.first_authority),std::move(x.runtime)))return CommittedLauncherIntake::denied;
        return CommittedLauncherIntake::staged;
    }
    auto& x=*original.supply;
    const auto now=GetTickCount64();
    if(!x.current||!x.held_original||!x.active_authority||!x.runtime||!x.startup||!x.job
        || !x.enrolled.generation || now>=x.startup_cutoff || x.startup_cutoff-now>5000
        || x.already_committed.installation!=x.enrolled.install
        || x.already_committed.next_slot!=x.enrolled.slot
        || x.already_committed.approved_release!=x.enrolled.build
        || x.already_committed.previous_profile!=x.enrolled.profile
        || !x.historical.unchanged() || !x.active.unchanged()) return CommittedLauncherIntake::denied;
    auto owner=ProtectedActiveOwner::authorize(std::move(x.active),std::move(x.job),x.enrolled,
        x.startup_cutoff,std::move(x.startup),x.current,std::move(x.held_original));
    if(!owner || !publish_committed_launcher_runtime(std::move(*owner),std::move(x.historical),x.already_committed,
        std::move(x.active_authority),std::move(x.runtime)))return CommittedLauncherIntake::denied;
    return CommittedLauncherIntake::staged;
}
}
