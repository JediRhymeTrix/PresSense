#include "update_disposable_launcher_entry_windows.hpp"
#include <atomic>
#include <utility>

namespace pressense::bootstrap {
namespace {
std::atomic_flag attempted;

// Take the exact record lease before executing any callback. Rechecks use
// the same writer, frozen scope, and original deadline for the whole action.
struct RunScope final {
    // Retain the profile record until after the writer destroys its leases.
    Handle held_record;
    std::unique_ptr<ProtectedDisposableWriter> writer;
    disposable_ingress::Scope scope;
    std::uint64_t deadline;
    const ApprovedDisposableCapsule& signed_capsule;
    EnrollmentCurrent broker_current;
    std::shared_ptr<void> protection;

    static bool current(void* opaque) noexcept {
        const auto& self=*static_cast<const RunScope*>(opaque);
        return self.signed_capsule.still_current() && self.deadline && GetTickCount64()<self.deadline
            && self.broker_current(self.protection.get()) && self.writer->current_exact(self.scope,self.held_record.value)
            && self.broker_current(self.protection.get()) && GetTickCount64()<self.deadline && self.signed_capsule.still_current();
    }
};
}
DisposableLaunchExit run_protected_disposable_launcher_once(
    std::optional<ApprovedDisposableCapsule> approved, std::optional<ProtectedDisposablePeer> peer,
    Handle profile, std::unique_ptr<ProtectedDisposableWriter> writer, std::uint64_t cap,
    EnrollmentCurrent broker_current, std::shared_ptr<void> protection) noexcept {
    if (attempted.test_and_set() || !approved || !approved->still_current() || !peer || !profile || !writer || !cap || !broker_current || !protection)
        return DisposableLaunchExit::denied;

    const auto scope=approved->scope();
    const auto cutoff=approved->original_cutoff();
    if (!cutoff || cutoff!=scope.original_cutoff || GetTickCount64()>=std::min(cutoff,cap))
        return DisposableLaunchExit::denied;

    RunScope held{std::move(profile),std::move(writer),scope,std::min(cutoff,cap),*approved,broker_current,std::move(protection)};
    Handle read_lease;
    const auto self=GetCurrentProcess();
    // The reader takes ownership of a duplicate of the exact existing native
    // record, never a reopened name; our original remains held for the writer.
    if (!DuplicateHandle(self,held.held_record.value,self,&read_lease.value,
            FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE,FALSE,0)
        || !peer->verify_inherited_ingress_once(held.scope,std::move(read_lease),cap))
        return DisposableLaunchExit::denied;

    // The preread is effect-free, including via writer callbacks. Only the
    // verified capsule + authenticated inherited receipt may reach the writer.
    if (!RunScope::current(&held)) return DisposableLaunchExit::fenced;
    const auto outcome=held.writer->run_once(held.signed_capsule,held.scope,held.held_record.value,RunScope::current,&held);
    return RunScope::current(&held) ? outcome : DisposableLaunchExit::fenced;
}
}
