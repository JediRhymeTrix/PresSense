#pragma once
#include "update_park_disposable_launcher_windows.hpp"
#include "update_disposable_material_windows.hpp"

namespace pressense::bootstrap {
struct VerifiedOriginalRole6Launch final {
    std::shared_ptr<ParkedDisposableLaunch> launcher;
    ReservedDisposableInputs reserved;
    std::shared_ptr<const ApprovedDisposableCapsule> verified;
    ReceivedDisposableMaterial signed_material;
};

// Invoked in the independently measured native issuer. The source/tree/workflow
// are supplied by its protected observer configuration, never by the result ZIP.
// On refusal keep this object until abort_and_reap_once() positively retires it.
class OriginalRole6Launch final {
public:
    OriginalRole6Launch()=default;
    OriginalRole6Launch(const OriginalRole6Launch&)=delete;
    std::optional<std::string> reserve_once(
        std::shared_ptr<const HeldInstallation> issuer,std::shared_ptr<const HeldInstallation> prior_launcher,
        HANDLE exact_verifier,const Digest& expected_launcher,Digest challenge,std::uint64_t original_cutoff,
        EnrollmentCurrent,std::shared_ptr<void>,const DisposableStageHandles&,
        const HeldDisposableBaselineExclusions&,const Plan&,
        const std::array<unsigned char,20>& source,const std::array<unsigned char,20>& tree,
        const std::array<unsigned char,20>& workflow,const Digest& approved_leaf,
        std::int64_t issued,std::int64_t expires) noexcept;
    std::optional<VerifiedOriginalRole6Launch> verify_observed_approval_once(
        const ObservedDisposableApproval&,ReceivedDisposableMaterial) noexcept;
    bool abort_and_reap_once() noexcept;
    bool owns_parked_reservation() const noexcept {return static_cast<bool>(launcher_);}
private:
    bool current() const noexcept;
    std::shared_ptr<ParkedDisposableLaunch> launcher_;
    std::shared_ptr<const HeldInstallation> issuer_;
    std::optional<ReservedDisposableInputs> reserved_;
    Handle verifier_,actual_issuer_;
    ChildIdentity issuer_birth_{};
    EnrollmentCurrent check_{};
    std::shared_ptr<void> protection_;
    std::uint64_t cutoff_{};
    bool attempted_{},previewed_{},verify_attempted_{};
};
}
