#pragma once
#include "update_disposable_broker_windows.hpp"
#include "update_disposable_startup_transport_windows.hpp"

namespace pressense::bootstrap {
class Role6IssuerRevertedObservation;
class Role6V2IssuerReservation;
// A move-only preapproval observation. Kept alongside the original parked
// launcher; it contains no approval or ability to resume the process.
class ReservedDisposableInputs final {
public:
    ReservedDisposableInputs(ReservedDisposableInputs&& other) noexcept :
        observed_(std::exchange(other.observed_,{})),stage_(std::move(other.stage_)),
        request_digest_(std::exchange(other.request_digest_,{})),artifact_(other.artifact_),
        environment_(other.environment_),exported_(std::exchange(other.exported_,true)),
        evidence_attempted_(std::exchange(other.evidence_attempted_,true)) {}
    ReservedDisposableInputs(const ReservedDisposableInputs&)=delete;
    const NativeDisposableObservations& observations() const noexcept { return observed_; }
    const DisposableStageHandles& stage() const noexcept { return stage_; }
private:
    friend class ParkedDisposableLaunch;
    ReservedDisposableInputs(NativeDisposableObservations o,DisposableStageHandles h) noexcept :
        observed_(o),stage_(std::move(h)) {}
    NativeDisposableObservations observed_;
    DisposableStageHandles stage_;
    Digest request_digest_{},artifact_{};
    std::uint64_t environment_{};
    bool exported_{},evidence_attempted_{};
};
enum class ParkedDisposablePurpose { legacy, logical_terminal };
enum class DisposableResume { denied_before_resume, fenced_after_attempt, material_sent };
// A measured, parked launcher. Its actual PID/creation can be supplied
// to a remote issuer for a grant; it is not a proof of authorization or apply.
class ParkedDisposableLaunch final {
    friend class OriginalRole6Execution;
    friend class CommissionedOriginalRole6Issuer;
    friend class Role6V2IssuerReservation;
public:
    ParkedDisposableLaunch(ParkedDisposableLaunch&&) noexcept = default;
    ParkedDisposableLaunch(const ParkedDisposableLaunch&)=delete;
    static std::optional<ParkedDisposableLaunch> create(
        std::shared_ptr<const HeldInstallation> issuer_tools,Handle verifier,
        std::shared_ptr<const HeldInstallation> launcher, const Digest& expected_launcher,
        Digest challenge,std::uint64_t cutoff,
        EnrollmentCurrent,std::shared_ptr<void> original,ParkedDisposablePurpose = ParkedDisposablePurpose::legacy) noexcept;
    std::optional<ChildIdentity> identity() const noexcept { return admitted_ ? std::optional(identity_) : std::nullopt; }
    // Read-only witness observation of these exact already-owned objects.
    // No inherited aliases, process mutation, job control or transfer.
    std::optional<std::array<Handle,2>> duplicate_witness_observation() const noexcept {
        if(!admitted_||resume_attempted_||!process_||!job_)return {};
        const auto self=GetCurrentProcess();
        std::array<Handle,2> out;
        if(!DuplicateHandle(self,process_.value,self,&out[0].value,
            PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,0)
            ||!DuplicateHandle(self,job_.value,self,&out[1].value,JOB_OBJECT_QUERY,FALSE,0))return {};
        return out;
    }
    std::optional<ReservedDisposableInputs> reserve_observed_inputs_once(
        const DisposableStageHandles& independently_held, const HeldDisposableBaselineExclusions&,const Plan&,
        const std::array<unsigned char,20>& approved_source,
        const std::array<unsigned char,20>& approved_tree,
        const std::array<unsigned char,20>& approved_workflow) noexcept;
    std::optional<std::string> preview_approval_request_once(ReservedDisposableInputs&,
        const Digest& exact_approval_artifact,std::uint64_t approved_environment,
        std::int64_t issued,std::int64_t expires) noexcept;
    // Correlation only; exact signed grant and role-6 verification remain
    // mandatory. An incomplete or ambiguous observed approval spends it.
    bool correlate_approval_once(ReservedDisposableInputs&,const ObservedDisposableApproval&) noexcept;
    DisposableResume resume_authorized_once(const ApprovedDisposableCapsule&,const DisposableStageHandles&,
        std::span<const unsigned char> grant,std::span<const unsigned char> bundle) noexcept;
    DisposableResume resume_authorized_with_candidate_observation_once(const ApprovedDisposableCapsule&,
        const DisposableStageHandles&,std::span<const unsigned char> grant,std::span<const unsigned char> bundle,
        Role6IssuerRevertedObservation&) noexcept;
    std::optional<ProtectedDisposableReceipt> observe_signed_retirement_once(
        ProtectedDisposablePeer retirement) noexcept;
    std::optional<ProtectedDisposableReceipt> observe_signed_precommit_reverted_retirement_once(
        ProtectedDisposablePeer,const DisposableRevertedObservation&,const disposable_ingress::Scope&) noexcept;
    bool acknowledge_role6_reverted_terminal_once(const ApprovedDisposableCapsule&,
        const DisposableRevertedObservation&) noexcept;
    // A clean negative retirement, not a successful transaction witness.
    bool abort_and_reap() noexcept;
private:
    ParkedDisposableLaunch()=default;
    std::optional<ReservedDisposableInputs> reserve_observed_v2_inputs_once(
        const DisposableStageHandles&,const HeldDisposableBaselineExclusions&,const Plan&,
        const std::array<unsigned char,20>&,const std::array<unsigned char,20>&,
        const std::array<unsigned char,20>&) noexcept;
    std::optional<ReservedDisposableInputs> reserve_observed_inputs_impl(
        const DisposableStageHandles&,const HeldDisposableBaselineExclusions&,const Plan&,
        const std::array<unsigned char,20>&,const std::array<unsigned char,20>&,
        const std::array<unsigned char,20>&,bool v2_file_custody) noexcept;
    DisposableResume resume_authorized_impl(const ApprovedDisposableCapsule&,const DisposableStageHandles&,
        std::span<const unsigned char>,std::span<const unsigned char>,Role6IssuerRevertedObservation*) noexcept;
    bool same_parked_reservation(const NativeDisposableObservations&) noexcept;
    // Destruction in reverse order closes the job before dropping image holds.
    std::shared_ptr<const HeldInstallation> issuer_, launcher_;
    std::shared_ptr<void> original_;
    Handle verifier_, issuer_process_, process_, thread_, job_,bootstrap_writer_;
    ChildIdentity identity_{};
    std::uint64_t cutoff_{};
    Digest expected_launcher_{}, challenge_{}, signed_scope_{};
    EnrollmentCurrent check_{};
    bool logical_terminal_only_{},reservation_attempted_{}, admitted_{}, abort_requested_{}, resume_attempted_{}, resumed_{}, material_sent_{}, retirement_attempted_{};
};
}
