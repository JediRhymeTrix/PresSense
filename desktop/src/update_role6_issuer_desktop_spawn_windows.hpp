#pragma once
#include "update_disposable_desktop_offer_wire_windows.hpp"
#include "update_enrollment_windows.hpp"
#include "update_role6_desktop_admission_windows.hpp"
#include "update_transaction_windows.hpp"
#include <memory>
#include <utility>

namespace pressense::bootstrap {
class Role6V2VerifiedIssuerLaunch;
class Role6IssuerEnrollmentPipes;
class IssuerParkedRole6Desktop;
struct Role6V2PriorAckDelivery;

// Native proof of the exact previous Desktop's dedicated v2 admission.
// The protected observer is a mandatory link-time boundary; no legacy
// enrollment reply, raw transport frame or caller bool can mint this type.
class Role6V2PriorAdmission final {
public:
    Role6V2PriorAdmission(Role6V2PriorAdmission&& other) noexcept :
        original_(std::exchange(other.original_,nullptr)),child_(other.child_),
        commitment_(other.commitment_),cutoff_(std::exchange(other.cutoff_,0)) {}
    Role6V2PriorAdmission(const Role6V2PriorAdmission&)=delete;
private:
    friend class IssuerParkedRole6Desktop;
    friend std::optional<Role6V2PriorAdmission> observe_independently_verified_role6_v2_prior_admission_once(
        Role6V2VerifiedIssuerLaunch&,const IssuerParkedRole6Desktop&,Handle) noexcept;
    Role6V2PriorAdmission(Role6V2VerifiedIssuerLaunch& original,ChildIdentity child,Digest commitment,
        std::uint64_t cutoff) noexcept :
        original_(&original),child_(child),commitment_(commitment),cutoff_(cutoff) {}
    Role6V2VerifiedIssuerLaunch* original_{};
    ChildIdentity child_{};
    Digest commitment_{};
    std::uint64_t cutoff_{};
};
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_ISSUER_CUSTODY)
// Reply alias is only a locator. Before producing evidence, the observer
// must verify exact native peer/Job and a predecessor-only response bound
// to the protected policy context, original receipt and current lease.
std::optional<Role6V2PriorAdmission> observe_independently_verified_role6_v2_prior_admission_once(
    Role6V2VerifiedIssuerLaunch&,const IssuerParkedRole6Desktop&,Handle reply) noexcept;
#endif
class Role6V2CandidateBootstrap final {
public:
    Role6V2CandidateBootstrap(Role6V2CandidateBootstrap&& rhs) noexcept :
        original_(std::exchange(rhs.original_,nullptr)),child_(rhs.child_),scope_(rhs.scope_),
        asset_sha_(rhs.asset_sha_),cutoff_(std::exchange(rhs.cutoff_,0)),
        asset_(std::move(rhs.asset_)),process_(std::move(rhs.process_)),job_(std::move(rhs.job_)),
        ack_read_(std::move(rhs.ack_read_)),enrollment_read_(std::move(rhs.enrollment_read_)),
        startup_nonce_(rhs.startup_nonce_),enrollment_(rhs.enrollment_) {}
    Role6V2CandidateBootstrap(const Role6V2CandidateBootstrap&)=delete;
private:
    friend class IssuerParkedRole6Desktop;
    friend std::optional<Role6V2CandidateBootstrap> authenticate_measured_v2_candidate_bootstrap_once(
        Role6V2VerifiedIssuerLaunch&,const IssuerParkedRole6Desktop&) noexcept;
    Role6V2CandidateBootstrap(Role6V2VerifiedIssuerLaunch& original,ChildIdentity child,Digest scope,Digest asset_sha,
        std::uint64_t cutoff,Handle immutable_asset,Handle exact_process,Handle exact_job,Handle exact_ack_read,
        Handle exact_enrollment_read,Digest original_startup_nonce,EnrollmentScope enrollment) noexcept :
        original_(&original),child_(child),scope_(scope),asset_sha_(asset_sha),cutoff_(cutoff),
        asset_(std::move(immutable_asset)),process_(std::move(exact_process)),job_(std::move(exact_job)),
        ack_read_(std::move(exact_ack_read)),enrollment_read_(std::move(exact_enrollment_read)),
        startup_nonce_(original_startup_nonce),enrollment_(enrollment) {}
    Role6V2VerifiedIssuerLaunch* original_{};
    ChildIdentity child_{};
    Digest scope_{},asset_sha_{};
    std::uint64_t cutoff_{};
    Handle asset_,process_,job_,ack_read_,enrollment_read_;
    Digest startup_nonce_{};
    EnrollmentScope enrollment_{};
};
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_ISSUER_CUSTODY)
// Mandatory independently measured local commissioner. Must hold approved
// candidate-specific asset, original authorized lease, and actual installed
// bootstrap custody for this parked child. A frame/receipt alone is not a
// bootstrap and this cannot be built from an already running child's ACK.
std::optional<Role6V2CandidateBootstrap> authenticate_measured_v2_candidate_bootstrap_once(
    Role6V2VerifiedIssuerLaunch&,const IssuerParkedRole6Desktop&) noexcept;
#endif
class Role6V2CandidateAdmission final {
public:
    Role6V2CandidateAdmission(Role6V2CandidateAdmission&& rhs) noexcept :
        original_(std::exchange(rhs.original_,nullptr)),child_(rhs.child_),
        scope_(rhs.scope_),cutoff_(std::exchange(rhs.cutoff_,0)) {}
    Role6V2CandidateAdmission(const Role6V2CandidateAdmission&)=delete;
private:
    friend class IssuerParkedRole6Desktop;
    Role6V2CandidateAdmission(Role6V2VerifiedIssuerLaunch& original,ChildIdentity child,Digest scope,
        std::uint64_t cutoff) noexcept : original_(&original),child_(child),scope_(scope),cutoff_(cutoff) {}
    Role6V2VerifiedIssuerLaunch* original_{};
    ChildIdentity child_{};
    Digest scope_{};
    std::uint64_t cutoff_{};
};
class Role6V2CandidateFailedReady final {
public:
    Role6V2CandidateFailedReady(Role6V2CandidateFailedReady&& rhs) noexcept :
        retired_(std::move(rhs.retired_)),scope_(rhs.scope_),cutoff_(std::exchange(rhs.cutoff_,0)) {}
    Role6V2CandidateFailedReady(const Role6V2CandidateFailedReady&)=delete;
private:
    friend class IssuerParkedRole6Desktop;
    Role6V2CandidateFailedReady(TerminalRetirement retired,Digest scope,std::uint64_t cutoff) noexcept :
        retired_(std::move(retired)),scope_(scope),cutoff_(cutoff) {}
    TerminalRetirement retired_;
    Digest scope_{};
    std::uint64_t cutoff_{};
};
class Role6V2CandidateEnabledAck final {
public:
    Role6V2CandidateEnabledAck(Role6V2CandidateEnabledAck&& rhs) noexcept :
        child_(rhs.child_),scope_(rhs.scope_),cutoff_(std::exchange(rhs.cutoff_,0)) {}
    Role6V2CandidateEnabledAck(const Role6V2CandidateEnabledAck&)=delete;
private:
    friend class IssuerParkedRole6Desktop;
    Role6V2CandidateEnabledAck(ChildIdentity child,Digest scope,std::uint64_t cutoff) noexcept :
        child_(child),scope_(scope),cutoff_(cutoff) {}
    ChildIdentity child_{};
    Digest scope_{};
    std::uint64_t cutoff_{};
};
enum class Role6V2TransactionOutcome { refused, fenced, committed_unacknowledged, committed_enabled, precommit_reverted };
class Role6V2DurableReverted final {
public:
    Role6V2DurableReverted(Role6V2DurableReverted&& rhs) noexcept :
        retired_(std::move(rhs.retired_)),original_(rhs.original_),plan_(rhs.plan_),commitment_(rhs.commitment_),
        effective_(std::exchange(rhs.effective_,0)) {}
    Role6V2DurableReverted(const Role6V2DurableReverted&)=delete;
    const ChildIdentity& candidate() const noexcept {return retired_.identity();}
    const disposable_ingress::Scope& original() const noexcept {return original_;}
    const Plan& plan() const noexcept {return plan_;}
    const TerminalRetirement& retirement() const noexcept {return retired_;}
    const Digest& commitment() const noexcept {return commitment_;}
    std::uint64_t effective_cutoff() const noexcept {return effective_;}
private:
    friend class IssuerParkedRole6Desktop;
    Role6V2DurableReverted(TerminalRetirement retired,disposable_ingress::Scope original,Plan plan,
        Digest commitment,std::uint64_t effective) noexcept :
        retired_(std::move(retired)),original_(original),plan_(plan),commitment_(commitment),effective_(effective) {}
    TerminalRetirement retired_;
    disposable_ingress::Scope original_{};
    Plan plan_{};
    Digest commitment_{};
    std::uint64_t effective_{};
};
// A v2 witness can retain the real exclusive writer but cannot publish a
// Ready, claim a Commit or enter the legacy v1 transaction.
class Role6V2QuiescedPrior final {
public:
    Role6V2QuiescedPrior(Role6V2QuiescedPrior&&) noexcept=default;
    Role6V2QuiescedPrior(const Role6V2QuiescedPrior&)=delete;
private:
    friend class IssuerParkedRole6Desktop;
    Role6V2QuiescedPrior(std::shared_ptr<Role6V2VerifiedIssuerLaunch> original,Handle writer,Handle root,
        Handle profile,Handle owner,Handle job,ChildIdentity prior) noexcept :
        original_(std::move(original)),root_(std::move(root)),profile_(std::move(profile)),
        owner_(std::move(owner)),job_(std::move(job)),writer_(std::move(writer)),prior_(prior) {}
    std::shared_ptr<Role6V2VerifiedIssuerLaunch> original_;
    bool still_current() noexcept;
    Handle root_,profile_,owner_,job_,writer_;
    ChildIdentity prior_{};
};
// The issuer owns the full Job/process/thread. A failed measurement after
// CreateProcess leaves custody here, never on the signed singleton Launcher.
class IssuerParkedRole6Desktop final {
public:
    bool park_once(const DisposableEnrollmentOrigin&,const HeldInstallation& logical_launcher,
        HANDLE exact_logical_launcher,HANDLE logical_launcher_job,const HeldInstallation& desktop,
        disposable_desktop::Purpose,const STARTUPINFOEXW&,const PriorQuitChannel&,EnrollmentCurrent,void*,ReadyPipe* = nullptr,ManagedEnableGate* = nullptr) noexcept;
    // Candidate launch consumes the original real retired-owner lease.
    // Neither this operation nor the writer observation resumes the child.
    bool park_v2_candidate_with_prior_once(Role6V2QuiescedPrior,Role6IssuerEnrollmentPipes&,ReadyPipe&,ManagedEnableGate&) noexcept;
    std::optional<Handle> take_v2_candidate_writer_observation_once() noexcept;
    bool park_v2_prior_with_retirement_once(std::shared_ptr<Role6V2VerifiedIssuerLaunch>,
        HANDLE enrollment_read,HANDLE enrollment_write) noexcept;
    // The positive result requires a live authenticated child to return the
    // park's exact cooperative Quit ACK and then exit naturally, exhausting
    // the singleton Job. Not a substitute for child startup admission.
    std::optional<Role6V2QuiescedPrior> retire_v2_prior_once(Role6V2PriorAdmission) noexcept;
    // Correlation aliases only: the protected child bootstrap must already
    // own and independently stage the matching reviewed local policy.
    struct V2PolicyAliases final {
        std::uintptr_t read_policy{},write_ack{};
        Handle issuer_ack_read;
    };
    std::optional<V2PolicyAliases> publish_v2_prior_policy_once(const Role6DesktopAdmissionExpected& independently_staged,
        HANDLE held_local_manifest,HANDLE exact_initial_writer,const Digest& protected_prior_build,
        const Digest& pinned_issuer,const Digest& pinned_verifier,const Digest& pinned_desktop) noexcept;
    std::optional<V2PolicyAliases> publish_v2_candidate_policy_once(const Role6DesktopAdmissionExpected& independently_staged,
        HANDLE held_local_manifest,const Digest& pinned_issuer,const Digest& pinned_verifier,const Digest& pinned_desktop,
        ReadyPipe&,ManagedEnableGate&) noexcept;
    // Starts only the exact separately provisioned private pre-main. This
    // operation never writes a journal or signals Enable.
    bool resume_v2_provisioned_candidate_once(Role6V2CandidateBootstrap) noexcept;
    // Admission alone is not Ready, Commit, enable or permission to mutate.
    std::optional<Role6V2CandidateAdmission> observe_v2_candidate_admission_once(Handle) noexcept;
    std::optional<ReadyObservation> observe_v2_admitted_candidate_ready_once(
        Role6V2CandidateAdmission,ReadyPipe&,ManagedEnableGate&) noexcept;
    // Positive only after issuer-owned resume, armed Ready, exact zero-byte
    // EOF and verified OS retirement. Does not claim durable rollback.
    std::optional<Role6V2CandidateFailedReady> observe_v2_candidate_failed_ready_retirement_once(ReadyPipe&) noexcept;
    std::optional<Role6V2CandidateEnabledAck> observe_v2_candidate_enable_ack_once(const ReadyObservation&) noexcept;
    // Single issuer thread. This requires real measured candidate admission
    // before it may enter the existing durable journal. Retain the owner on
    // any uncertain terminal; it still owns the writer and candidate Job.
    Role6V2TransactionOutcome execute_v2_candidate_transaction_once(Role6V2CandidateAdmission,
        ReadyPipe&,ManagedEnableGate&) noexcept;
    std::optional<Role6V2DurableReverted> take_v2_durable_reverted_once() noexcept;
    std::optional<ChildIdentity> identity() const noexcept {return admitted_?std::optional(identity_):std::nullopt;}
    const PROCESS_INFORMATION& native() const noexcept {return native_;}
    HANDLE exact_job() const noexcept {return job_.value;}
    const std::array<std::uintptr_t,2>& prior_quit_child_aliases() const noexcept {return quit_aliases_;}
    const std::array<std::uintptr_t,3>& ready_child_aliases() const noexcept {return ready_aliases_;}
    bool abort_and_reap() noexcept;
private:
    friend std::optional<Role6V2CandidateBootstrap> authenticate_measured_v2_candidate_bootstrap_once(
        Role6V2VerifiedIssuerLaunch&,const IssuerParkedRole6Desktop&) noexcept;
    friend std::optional<Role6V2PriorAckDelivery> take_measured_role6_v2_prior_ack_delivery_once(
        const Role6V2VerifiedIssuerLaunch&,const IssuerParkedRole6Desktop&) noexcept;
    std::optional<V2PolicyAliases> publish_v2_desktop_policy_once(const Role6DesktopAdmissionExpected&,
        HANDLE manifest,HANDLE writer,const Digest& build,const Digest& issuer,const Digest& verifier,const Digest& desktop,
        Role6V2VerifiedIssuerLaunch&,disposable_desktop::Purpose) noexcept;
    // V2 only parks the exact independently measured role. It does not
    // transfer an owner writer or resume the process.
    bool park_v2_once(Role6V2VerifiedIssuerLaunch&,disposable_desktop::Purpose,
        HANDLE enrollment_read,HANDLE enrollment_write,const PriorQuitChannel&,
        ReadyPipe* = nullptr,ManagedEnableGate* = nullptr) noexcept;
    bool park_measured(const HeldInstallation&,HANDLE logical,ChildIdentity logical_birth,ChildIdentity issuer,
        disposable_desktop::Purpose,const STARTUPINFOEXW&,const PriorQuitChannel&,
        EnrollmentCurrent,void*,ReadyPipe*,ManagedEnableGate*) noexcept;
    // Keep original logical and filesystem custody until the child Job closes.
    std::shared_ptr<Role6V2VerifiedIssuerLaunch> v2_prior_original_;
    std::optional<Role6V2QuiescedPrior> v2_candidate_prior_;
    Handle process_,thread_,job_;
    PROCESS_INFORMATION native_{};
    ChildIdentity identity_{};
    std::array<std::uintptr_t,2> quit_aliases_{};
    std::array<std::uintptr_t,3> ready_aliases_{};
    bool attempted_{},admitted_{},abort_requested_{};
    std::optional<PriorQuitChannel> v2_prior_quit_;
    bool v2_prior_retirement_attempted_{},v2_candidate_observation_attempted_{};
    bool v2_policy_publish_attempted_{},v2_candidate_ack_attempted_{},v2_candidate_ready_attempted_{};
    bool v2_candidate_resume_attempted_{},v2_candidate_resumed_by_issuer_{},v2_candidate_failed_ready_attempted_{};
    std::uint64_t v2_candidate_resume_cutoff_{},v2_candidate_ready_cutoff_{};
    std::optional<TerminalRetirement> v2_candidate_exact_retirement_;
    Handle v2_candidate_bootstrap_asset_,v2_candidate_exact_ready_read_;
    Handle v2_candidate_exact_enrollment_reply_,v2_candidate_exact_enable_event_;
    Digest v2_candidate_startup_nonce_{};
    std::optional<Role6DesktopAdmissionExpected> v2_candidate_enrolled_expected_;
    bool v2_candidate_ready_authenticated_{},v2_candidate_enable_attempted_{},v2_transaction_attempted_{};
    std::optional<Role6V2DurableReverted> v2_durable_reverted_;
    std::array<Handle,3> v2_candidate_exact_gate_aliases_;
    mutable Handle v2_prior_ack_read_;
    mutable std::optional<Role6DesktopAdmissionExpected> v2_prior_ack_expected_;
};
}
