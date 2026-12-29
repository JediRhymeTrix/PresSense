#pragma once

#include "update_disposable_native_owner_windows.hpp"

namespace pressense::bootstrap {
class Role6WitnessRelay;

// Original issuer-side authority only. Supplying a frame, a PID, an exit
// or a complete journal without the observed parked native child cannot
// construct this object. Callers retain the original obtained authority and
// both installed exclusions; this type never creates or changes a journal.
class Role6IssuerRevertedObservation final {
    friend class OriginalRole6Execution;
public:
    static std::unique_ptr<Role6IssuerRevertedObservation> retain_commissioned_once(
        std::shared_ptr<const ApprovedDisposableCapsule>,
        std::shared_ptr<const HeldInstallation> previous,std::shared_ptr<const HeldInstallation> staged,
        HANDLE exact_launcher,Handle scratch,Handle profile,Handle excluded_root,Handle excluded_profile,
        std::shared_ptr<DisposableOwnerAuthority>,EnrollmentCurrent,std::shared_ptr<void>) noexcept;

    bool expects_original(const ApprovedDisposableCapsule&) const noexcept;

    // Require the exact observed pre-Resume kernel objects, delivered by the
    // original protected owner. Query-only aliases suffice; no effect rights.
    bool retain_observed_parked_candidate_once(const PROCESS_INFORMATION&,HANDLE exact_candidate_job) noexcept;
    std::optional<DisposableRevertedObservation> take_exact_reverted_once(
        const Digest& original_signed_scope,std::uint64_t original_cutoff) noexcept;

private:
    Role6IssuerRevertedObservation() noexcept=default;
    bool current() const noexcept;
    std::shared_ptr<const ApprovedDisposableCapsule> approved_;
    std::shared_ptr<const HeldInstallation> previous_,staged_;
    std::shared_ptr<DisposableOwnerAuthority> owner_;
    std::shared_ptr<void> protection_;
    EnrollmentCurrent verify_{};
    Handle launcher_,scratch_,profile_,excluded_root_,excluded_profile_,candidate_process_;
    ChildIdentity launcher_birth_{};
    std::optional<TerminalRetirement> candidate_;
    Role6WitnessRelay* witness_relay_{};
    HANDLE relay_launcher_job_{};
    bool capture_attempted_{},take_attempted_{};
};

}
