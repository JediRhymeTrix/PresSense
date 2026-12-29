#pragma once
#include "update_disposable_launcher_entry_windows.hpp"

namespace pressense::bootstrap {
// A real cooperative quit/ACK, exact owner Job retirement and exclusive
// scratch writer lease. No conversion to an ordinary enrolled owner.
class QuiescedDisposablePrior final {
public:
    QuiescedDisposablePrior(QuiescedDisposablePrior&&) noexcept = default;
    QuiescedDisposablePrior(const QuiescedDisposablePrior&)=delete;
    bool current(const ApprovedDisposableCapsule&,EnrollmentCurrent,void*) const noexcept;
    std::optional<Handle> duplicate_candidate_offer(const ApprovedDisposableCapsule&,EnrollmentCurrent,void*) const noexcept;
private:
    friend class EnrollmentChannel;
    QuiescedDisposablePrior(Handle writer,Handle root,Handle profile,Handle job,Handle owner,
        DisposableWriterBinding binding,ChildIdentity exact,Digest grant,std::uint64_t cutoff) noexcept :
        root_(std::move(root)),profile_(std::move(profile)),job_(std::move(job)),owner_(std::move(owner)),
        writer_(std::move(writer)),binding_(binding),identity_(exact),grant_(grant),cutoff_(cutoff) {}
    Handle root_,profile_,job_,owner_,writer_;
    DisposableWriterBinding binding_{};
    ChildIdentity identity_{};
    Digest grant_{};
    std::uint64_t cutoff_{};
};

enum class DisposablePriorDisposition { refused, fenced, retired_with_writer };
struct DisposablePriorResult final {
    DisposablePriorDisposition disposition{DisposablePriorDisposition::refused};
    std::optional<QuiescedDisposablePrior> prior;
};

// An observed failed-update recovery only: an exact Awaiting→Reverted
// record, no Commit, actual candidate retirement and unchanged profile.
class DisposableRevertedObservation final {
public:
    DisposableRevertedObservation(DisposableRevertedObservation&& other) noexcept :
        candidate_(other.candidate_),signed_(other.signed_),scope_(other.scope_),
        cutoff_(std::exchange(other.cutoff_,0)) {}
    DisposableRevertedObservation(const DisposableRevertedObservation&)=delete;
    const ChildIdentity& retired_candidate() const noexcept { return candidate_; }
    const Digest& signed_scope() const noexcept { return signed_; }
    std::uint64_t original_cutoff() const noexcept { return cutoff_; }
    bool matches_original(const disposable_ingress::Scope& expected) const noexcept {
        return cutoff_ && cutoff_==expected.original_cutoff && GetTickCount64()<cutoff_ && signed_!=Digest{}
            && candidate_.session==expected.session && candidate_.pid && candidate_.pid!=expected.pid
            && candidate_.creation && disposable_ingress::scope_record(scope_)==disposable_ingress::scope_record(expected);
    }
private:
    friend std::optional<DisposableRevertedObservation> observe_disposable_reverted(
        const ApprovedDisposableCapsule&,const HeldInstallation&,const HeldInstallation&,
        HANDLE,HANDLE,HANDLE,HANDLE,OwnerAuthority&,const TerminalRetirement&,ChildIdentity,
        EnrollmentCurrent,void*) noexcept;
    DisposableRevertedObservation(ChildIdentity candidate,Digest signed_scope,disposable_ingress::Scope scope) noexcept :
        candidate_(candidate),signed_(signed_scope),scope_(scope),cutoff_(scope.original_cutoff) {}
    ChildIdentity candidate_{};
    Digest signed_{};
    disposable_ingress::Scope scope_{};
    std::uint64_t cutoff_{};
};
std::optional<DisposableRevertedObservation> observe_disposable_reverted(
    const ApprovedDisposableCapsule&,const HeldInstallation& previous,const HeldInstallation& staged,
    HANDLE scratch,HANDLE profile,HANDLE installed_root,HANDLE installed_profile,OwnerAuthority&,
    const TerminalRetirement&,ChildIdentity expected_candidate,EnrollmentCurrent,void*) noexcept;
}
