#include "update_disposable_broker_windows.hpp"
#include <algorithm>
#include "update_disposable_material_windows.hpp"
#include "update_disposable_candidate_observer_windows.hpp"
#include "update_disposable_candidate_windows.hpp"

namespace pressense::bootstrap {
DisposableLaunchExit DisposableBroker::run_once(DisposableBrokerInputs in,
    std::span<const unsigned char> grant,std::span<const unsigned char> bundle) noexcept {
    if (std::exchange(attempted_,true) || !in.issuer_tools || !in.issuer || !in.verifier
        || !in.scratch_root || !in.profile || !in.launcher_image || !in.catalog || !in.installed_root
        || !in.installed_profile || !in.previous || !in.candidate || !in.ingress || !in.owner
        || !in.activation || !in.current || !in.protection || !in.wrapper_cap || !in.observations.scope.original_cutoff)
        return DisposableLaunchExit::denied;
    const auto deadline=(std::min)(in.wrapper_cap,in.observations.scope.original_cutoff);
    if (GetTickCount64()>=deadline) return DisposableLaunchExit::denied;
    // Take every observation handle from the protected owner's move-only
    // bundle, never from numeric aliases in a request or signed grant.
    auto& observation=in.observations;
    observation.root=in.scratch_root.value;
    observation.previous=in.previous->held_directory();
    observation.candidate=in.candidate->held_directory();
    observation.profile=in.profile.value;
    observation.installed_root=in.installed_root.value;
    observation.installed_profile=in.installed_profile.value;
    observation.launcher_image=in.launcher_image.value;
    observation.catalog=in.catalog.value;
    struct CurrentScope final {
        std::uint64_t deadline;
        EnrollmentCurrent verify;
        std::shared_ptr<void> protection;
        static bool check(void* value) noexcept {
            const auto& self=*static_cast<CurrentScope*>(value);
            return GetTickCount64()<self.deadline && self.verify(self.protection.get())
                && GetTickCount64()<self.deadline;
        }
    };
    std::shared_ptr<CurrentScope> current;
    try { current=std::make_shared<CurrentScope>(CurrentScope{deadline,in.current,in.protection}); }
    catch (...) { return DisposableLaunchExit::denied; }
    const auto binding=observe_disposable_writer_binding(observation.root,observation.previous,
        observation.candidate,observation.profile,observation.installed_root,observation.installed_profile,
        observation.writer.plan);
    if (!binding || binding->plan.previous_profile!=observation.scope.profile)
        return DisposableLaunchExit::denied;
    observation.writer=*binding;
    ProvisionedDisposableCapsuleReader reader;
    auto capsule=reader.verify_once(observation,in.issuer_tools,in.verifier.value,in.issuer.value,
        in.exact_issuer,grant,bundle,CurrentScope::check,current);
    if (!capsule || GetTickCount64()>=deadline) return DisposableLaunchExit::denied;
#if defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
    auto observer=connect_bound_role6_candidate_observer(in.issuer_tools,in.issuer.value,in.exact_issuer,in.verifier.value,
        *capsule,CurrentScope::check,current);
    if(!observer||!in.activation->attach_commissioned_observer_once(std::move(observer))
        ||!CurrentScope::check(current.get())||!capsule->still_current()) return DisposableLaunchExit::denied;
#endif
    auto writer=make_disposable_transaction_writer(*capsule,std::move(in.scratch_root),
        std::move(*in.previous),std::move(*in.candidate),std::move(in.installed_root),
        std::move(in.installed_profile),std::move(in.owner),in.activation);
    if (!writer) return DisposableLaunchExit::denied;
    // The reader and writer share the original scope; an authenticated
    // inherited receipt is consumed before the first writer effect.
    return run_protected_disposable_launcher_once(std::move(capsule),std::move(in.ingress),
        std::move(in.profile),std::move(writer),deadline,CurrentScope::check,std::move(current));
}

DisposableLaunchExit DisposableBroker::run_received_once(DisposableBrokerInputs in) noexcept {
    if (attempted_ || !in.issuer_tools || !in.issuer || !in.verifier) return DisposableLaunchExit::denied;
    auto material=receive_disposable_material_once(*in.issuer_tools,in.verifier.value,in.issuer.value,
        in.exact_issuer,in.observations.scope,in.wrapper_cap,in.current,in.protection);
    if (!material) {
        attempted_=true;
        return DisposableLaunchExit::denied;
    }
    return run_once(std::move(in),material->grant,material->bundle);
}
}
