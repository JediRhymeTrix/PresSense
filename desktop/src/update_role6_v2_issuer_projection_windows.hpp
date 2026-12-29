#pragma once
#include "update_role6_original_observer_channel_windows.hpp"

namespace pressense::bootstrap {
class Role6V2PriorAdmission;
class Role6V2CandidateBootstrap;
class IssuerParkedRole6Desktop;

// V2 custody is not an ApprovedDisposableCapsule. It cannot be passed to a
// legacy launcher or use its transaction writer, even after verification.
class Role6V2VerifiedIssuerLaunch final {
public:
    Role6V2VerifiedIssuerLaunch(Role6V2VerifiedIssuerLaunch&&) noexcept=default;
    Role6V2VerifiedIssuerLaunch(const Role6V2VerifiedIssuerLaunch&)=delete;
    // Single issuing thread. This guard is not a transaction authority.
    bool still_current() noexcept;
    bool abort_and_reap_once() noexcept;

private:
    friend class Role6V2IssuerReservation;
    friend class IssuerParkedRole6Desktop;
    friend std::optional<Role6V2CandidateBootstrap> authenticate_measured_v2_candidate_bootstrap_once(
        Role6V2VerifiedIssuerLaunch&,const IssuerParkedRole6Desktop&) noexcept;
    friend class Role6V2QuiescedPrior;
    friend std::optional<Role6V2PriorAdmission> observe_independently_verified_role6_v2_prior_admission_once(
        Role6V2VerifiedIssuerLaunch&,const IssuerParkedRole6Desktop&,Handle) noexcept;
    Role6V2VerifiedIssuerLaunch(ParkedDisposableLaunch,ReservedDisposableInputs,
        std::shared_ptr<const HeldInstallation> issuer,std::shared_ptr<const HeldInstallation> previous,
        std::shared_ptr<const HeldInstallation> candidate,Handle exact_issuer,Handle verifier,
        Handle approved_grant,Handle approved_bundle,ChildIdentity issuer_birth,
        std::unique_ptr<Role6V2BlindedCommitment> commitment,
        std::array<Digest,2> artifacts,Role6V2VerifierExpectation independent,Role6V2ConsumedClock clock,
        EnrollmentCurrent,std::shared_ptr<void>) noexcept;

    // Close Launcher Job before dropping opened images, profile and exclusions.
    std::shared_ptr<const HeldInstallation> issuer_,previous_,candidate_;
    std::shared_ptr<void> lease_;
    EnrollmentCurrent current_{};
    Handle exact_issuer_,verifier_,grant_,bundle_;
    ChildIdentity issuer_birth_{};
    std::unique_ptr<Role6V2BlindedCommitment> commitment_;
    std::array<Digest,2> artifacts_{};
    Role6V2VerifierExpectation independent_{};
    Role6V2ConsumedClock clock_{};

    ReservedDisposableInputs reserved_;
    ParkedDisposableLaunch launcher_;
    std::array<bool,2> desktop_park_attempted_{};
    bool prior_ack_attempted_{};
};

// Exact local scratch route, opt-in only. No registration or positive caller.
// Unlike OriginalRole6Launch, it never emits a raw preapproval template.
class Role6V2IssuerReservation final {
public:
    Role6V2IssuerReservation()=default;
    Role6V2IssuerReservation(const Role6V2IssuerReservation&)=delete;
    std::optional<Digest> reserve_once(std::shared_ptr<const HeldInstallation> issuer,
        std::shared_ptr<const HeldInstallation> previous,std::shared_ptr<const HeldInstallation> candidate,
        Handle held_verifier,const Digest& independently_pinned_launcher,const Digest& challenge,
        const DisposableStageHandles&,const HeldDisposableBaselineExclusions&,const Plan&,
        const std::array<unsigned char,20>& independently_pinned_source,
        const std::array<unsigned char,20>& independently_pinned_tree,
        const std::array<unsigned char,20>& independently_pinned_signer,
        std::shared_ptr<const Role6V2FrozenProduct>,
        std::uint64_t original_cutoff,EnrollmentCurrent,std::shared_ptr<void> original_lease) noexcept;
    // The sealed commitment privately parks the exact measured local verifier.
    // The separate local owner must hold exact approved grant and bundle
    // files. Neither the Collector nor the verifier supplies expected facts.
    std::optional<Role6V2VerifiedIssuerLaunch> verify_once(Role6OriginalObserverChannel&,
        const Role6V2VerifierExpectation& independently_observed,Handle approved_grant,Handle approved_bundle) noexcept;
    bool abort_and_reap_once() noexcept;

private:
    bool current() const noexcept;
    std::shared_ptr<const HeldInstallation> issuer_,previous_,candidate_;
    std::shared_ptr<void> lease_;
    EnrollmentCurrent current_{};
    Handle exact_issuer_,verifier_;
    ChildIdentity issuer_birth_{};
    std::uint64_t cutoff_{};
    std::optional<ReservedDisposableInputs> reserved_;
    std::unique_ptr<Role6V2BlindedCommitment> commitment_;
    std::optional<ParkedDisposableLaunch> launcher_;
    bool attempted_{},verification_attempted_{};
};
}
