#pragma once
#include "update_disposable_native_owner_windows.hpp"

namespace pressense::bootstrap {
class Role6CandidateObserverClient;
// Lifetime owned by the independently protected outer supplier. This owns
// the actual scratch candidate Job/channel/Ready and can never issue an
// ordinary startup or supply a signed capsule.
class DisposableCandidateActivation final {
public:
    static std::shared_ptr<DisposableCandidateActivation> prepare(
        std::shared_ptr<EnrollmentStartupAuthority>,std::uint64_t generation,
        std::shared_ptr<Role6CandidateObserverClient> observer={}) noexcept;
    bool attach_commissioned_observer_once(std::shared_ptr<Role6CandidateObserverClient>) noexcept;
    Activation promote_once(const ApprovedDisposableCapsule&,
        const HeldInstallation& previous,const HeldInstallation& candidate,
        OwnerAuthority& prior,EnrollmentCurrent,void*) noexcept;
    // Only this actual attempted native activation can mint the observation.
    // A failed Enable after Commit is never a precommit rollback.
    bool recover_precommit_once(const ApprovedDisposableCapsule&,
        const HeldInstallation& previous,const HeldInstallation& staged,OwnerAuthority&,
        HANDLE scratch,HANDLE profile,HANDLE excluded_root,HANDLE excluded_profile,EnrollmentCurrent,void*) noexcept;
    std::optional<DisposableRevertedObservation> take_observed_reverted_once(
        const disposable_ingress::Scope&,EnrollmentCurrent,void*) noexcept;
    EnrollmentChannel* channel() noexcept { return channel_ ? &*channel_ : nullptr; }
    bool corroborate_held_ready(const ApprovedDisposableCapsule&) const noexcept;
    HANDLE job() const noexcept { return job_.value; }
    const std::optional<TerminalRetirement>& captured_candidate() const noexcept { return retired_; }
private:
    explicit DisposableCandidateActivation(std::shared_ptr<EnrollmentStartupAuthority> authority,
        std::uint64_t generation,std::shared_ptr<Role6CandidateObserverClient> observer) noexcept :
        authority_(std::move(authority)),observer_(std::move(observer)),generation_(generation) {}
    std::shared_ptr<EnrollmentStartupAuthority> authority_;
    std::shared_ptr<Role6CandidateObserverClient> observer_;
    std::uint64_t generation_{};
    Handle job_;
    std::optional<ManagedEnableGate> gate_;
    std::optional<EnrollmentChannel> channel_;
    std::optional<ReadyObservation> ready_;
    std::optional<TerminalRetirement> retired_;
    std::optional<DisposableRevertedObservation> reverted_;
    std::optional<Activation> result_;
    Digest original_grant_{};
    bool spent_{},launch_attempted_{},rollback_attempted_{},rollback_taken_{};
};
}
