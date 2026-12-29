#pragma once
#include "update_launcher_dispatch_windows.hpp"
#include "update_transaction_windows.hpp"
#include <memory>

namespace pressense::bootstrap {
// Private link-time adapter, not a DLL or exported function table. The product
// host pulls the inherited process and pipe authority itself; no user input
// gets interpreted as a role, installation path, or image.
class LauncherIngress {
public:
    virtual ~LauncherIngress() = default;
    virtual LauncherRole role() const noexcept = 0;
    virtual std::uint64_t original_cutoff() const noexcept = 0;
    virtual bool current() const noexcept = 0;
    virtual std::optional<LauncherExit> disposable() noexcept { return {}; }
    virtual LauncherExit first_enrollment() noexcept = 0;
    virtual LauncherExit active_slot() noexcept = 0;
    virtual LauncherExit recovery() noexcept = 0;
};
struct FirstInstallSubject;
class InitialIssuerAdmission;
using FirstEnrollmentContinue = LauncherExit (*)(void* context,
    bool (*still_authorized)(void*) noexcept, void* authorization_scope) noexcept;
// Only an already independently admitted inherited issuer can reserve the
// first launcher action. The continuation also owns the local writer/lease.
bool publish_protected_first_enrollment(InitialIssuerAdmission&&, const FirstInstallSubject&,
    bool (*current)(void*) noexcept, FirstEnrollmentContinue, std::shared_ptr<void> scope) noexcept;
// The protected provider may authorize exactly one already enrolled active
// slot. The installation and empty private Job move into the scope; no
// invocation argument, environment selector, bare path or raw digest grants it.
class ProtectedActiveOwner;
// Existing adopted slot plus independently authenticated original owner
// and retained profile lease. A valid journal alone is not enrollment.
// A receipt from the independent actual recovery supervisor. Its exact
// process/Job duplicates and original recovery scope outlive this launcher;
// destroying the local receipt does not withdraw that retained custody.
struct CommittedRuntimeAcknowledgement final {
    ChildIdentity desktop;
    EnrollmentScope enrolled;
    ReadyScope ready;
    std::uint64_t original_cutoff, session_epoch, original_profile_revision, original_focus_epoch;
};

class CommittedActiveRecovery {
public:
    virtual ~CommittedActiveRecovery() = default;
    virtual bool matches(HANDLE exact_process,HANDLE exact_job,const EnrollmentScope&,
        std::uint64_t original_cutoff) noexcept = 0;
    // The separately retained supervisor receives actual post-consume
    // acknowledgement, not a bare event or an issuer's own assertion.
    // Only normal committed startup uses this phase; FIRST is distinct.
    virtual bool consumed_ack_endpoint_current(HANDLE,HANDLE,const ReadyScope&,
        const EnrollmentScope&,const Plan&,std::uint64_t) noexcept { return false; }
    virtual std::optional<CommittedRuntimeAcknowledgement> acknowledge_consumed_committed(
        HANDLE, HANDLE, const ReadyScope&, const EnrollmentScope&, const Plan&, std::uint64_t) noexcept { return {}; }
};
class CommittedActiveAuthority : public OwnerAuthority {
public:
    virtual bool matches_active(const HeldInstallation& journal_previous,const HeldInstallation& active,
        const Plan&,const EnrollmentScope&,std::uint64_t original_cutoff) noexcept = 0;
    // Mandatory before signalling Enable: the actual original recovery
    // supervisor retains these exact objects and prevents a new restart
    // until this owner has been reconciled, including after launcher exit.
    virtual std::unique_ptr<CommittedActiveRecovery> retain_active_for_recovery(
        HANDLE exact_process,HANDLE exact_job,const ReadyObservation&,const ReadyScope&,
        const EnrollmentScope&,std::uint64_t original_cutoff) noexcept = 0;
};
// A different, independently acknowledged startup purpose. The measured
// supervisor's origin is true clean FIRST and natural original retirement,
// not the normal adopted prior->active pointer.
class FirstActiveAuthority {
public:
    virtual ~FirstActiveAuthority() = default;
    virtual bool matches_retired_first(const FirstInstallSubject&,const HeldInstallation& exact_active,
        std::uint64_t fresh_startup_cutoff) noexcept = 0;
    virtual std::unique_ptr<CommittedActiveRecovery> retain_first_active_recovery(const FirstInstallSubject&,
        HANDLE exact_process,HANDLE exact_job,const ReadyObservation&,const ReadyScope&,
        std::uint64_t fresh_startup_cutoff) noexcept = 0;
};
class SuccessorJournalAuthority : public OwnerAuthority {
public:
    // Persist/corroborate actual candidate readiness under the journal and
    // profile leases. This call cannot grant Enable or substitute for Ready.
    virtual bool retain_exact_ready(const Plan&, const ReadyObservation&, HANDLE candidate_process) noexcept = 0;
};

// The independent normal supervisor binds the original signed install
// approval to the held active owner and actual prior retirement. This is not
// the startup lease or an owner/UI status. It may corroborate the exact old
// owner after death, never another owner or a new cutoff for this action.
class CommittedSuccessorAuthority : public SuccessorJournalAuthority, public EnrollmentStartupAuthority {
public:
    virtual bool matches_pending_action(const HeldInstallation& active,HANDLE prior_job,
        const EnrollmentScope&,const InstallScope&,const Plan&,std::uint64_t original_action_cutoff) noexcept = 0;
    virtual bool matches_original_action(const HeldInstallation& active,HANDLE prior_job,
        const EnrollmentScope&,const AcceptedInstall&,const Plan&,std::uint64_t action_cutoff) noexcept = 0;
    // Transfer only into this exact original transaction's retained
    // supervisor. It releases the writer solely at authenticated handoff.
    virtual bool retain_retired_writer(Handle&,const AcceptedInstall&,const Plan&) noexcept = 0;
    // The independently supervised candidate's exact Job must survive this
    // launcher's exit before the one-use event may be signalled.
    virtual bool retains_exact_candidate(const Plan&,const ReadyObservation&,HANDLE actual_candidate,
        HANDLE candidate_job,std::uint64_t original_action_cutoff) noexcept = 0;
};
class ProtectedSuccessorAttempt final {
public:
    ProtectedSuccessorAttempt(ProtectedSuccessorAttempt&&) noexcept = default;
    ProtectedSuccessorAttempt(const ProtectedSuccessorAttempt&) = delete;
    Activation outcome() const noexcept { return outcome_; }
    HANDLE exact_private_job() const noexcept { return job_.value; }
    EnrollmentChannel* channel() noexcept { return channel_ ? &*channel_ : nullptr; }
private:
    friend class ProtectedActiveOwner;
    explicit ProtectedSuccessorAttempt(Handle&& job) noexcept : job_(std::move(job)) {}
    Handle job_;
    Handle fenced_writer_;
    std::optional<EnrollmentChannel> channel_;
    Activation outcome_{Activation::refused};
};
class ProtectedActiveOwner final {
public:
    static std::optional<ProtectedActiveOwner> authorize(HeldInstallation&&, Handle&&,
        const EnrollmentScope&, std::uint64_t original_cutoff,
        std::shared_ptr<EnrollmentStartupAuthority>, EnrollmentCurrent, std::shared_ptr<void>) noexcept;
    ProtectedActiveOwner(ProtectedActiveOwner&&) noexcept = default;
    ProtectedActiveOwner(const ProtectedActiveOwner&) = delete;
    ProtectedActiveOwner& operator=(ProtectedActiveOwner&&) = delete;
    bool current() const noexcept;
    std::uint64_t cutoff() const noexcept { return cutoff_; }
    HANDLE job() const noexcept { return job_.value; }
    bool active_fenced() const noexcept { return active_fenced_; }
    bool active_recovery_current(HANDLE exact_process) noexcept;
    const HeldInstallation& installation() const noexcept { return installation_; }
    bool committed_context_current(const HeldInstallation& journal_previous,
        const Plan&,CommittedActiveAuthority&) const noexcept;
    std::optional<EnrollmentChannel> launch_once(const HeldInstallation& journal_previous,
        const Plan&,CommittedActiveAuthority&) noexcept;
    std::optional<EnrollmentChannel> launch_first_once(const FirstInstallSubject&,FirstActiveAuthority&) noexcept;
    // Separate accepted-update path. Caller must retain the returned attempt
    // through successor ownership/reap; an uncertain step never permits retry.
    std::optional<ProtectedSuccessorAttempt> activate_successor(const HeldInstallation& destination,
        Handle&& candidate_job, AcceptedInstall&, SuccessorJournalAuthority& durable,
        const Plan&, const EnrollmentScope& successor) noexcept;
    std::optional<ProtectedSuccessorAttempt> run_committed_update_once(EnrollmentChannel&,const HeldInstallation& destination,
        Handle&& candidate_job,CommittedSuccessorAuthority&,const InstallScope&,const Plan&,
        const EnrollmentScope& successor,HANDLE previous_helper,HANDLE profile_pin,const std::wstring& canonical_profile) noexcept;
private:
    std::optional<ProtectedSuccessorAttempt> activate_committed_successor(
        const HeldInstallation& destination,Handle&& candidate_job,AcceptedInstall&,CommittedSuccessorAuthority&,
        const Plan&,const EnrollmentScope& successor) noexcept;
    std::optional<ProtectedSuccessorAttempt> activate_scoped_successor(const HeldInstallation&,Handle&&,
        AcceptedInstall&,SuccessorJournalAuthority&,const Plan&,const EnrollmentScope&,
        EnrollmentStartupAuthority&,EnrollmentCurrent,void*,CommittedSuccessorAuthority*) noexcept;
    ProtectedActiveOwner(HeldInstallation&&, Handle&&, EnrollmentScope, std::uint64_t,
        std::shared_ptr<EnrollmentStartupAuthority>, EnrollmentCurrent, std::shared_ptr<void>) noexcept;
    HeldInstallation installation_;
    Handle job_;
    EnrollmentScope scope_{};
    std::uint64_t cutoff_{};
    std::shared_ptr<EnrollmentStartupAuthority> authority_;
    EnrollmentCurrent current_{};
    std::shared_ptr<void> context_;
    std::optional<EnrollmentChannel> fenced_active_;
    std::unique_ptr<CommittedActiveRecovery> active_recovery_;
    bool started_{}, successor_attempted_{}, active_fenced_{};
};
using ActiveOwnerContinue = LauncherExit (*)(EnrollmentChannel&, HANDLE exact_job,
    const HeldInstallation&, void* context, EnrollmentCurrent still_authorized,
    void* authorization_scope) noexcept;
bool publish_protected_active_owner(ProtectedActiveOwner&&,HeldInstallation&& journal_previous,
    const Plan&,std::shared_ptr<CommittedActiveAuthority>,ActiveOwnerContinue,std::shared_ptr<void>) noexcept;
struct CommittedRuntimeInstall final {
    HeldInstallation destination;
    Handle new_job, previous_helper, profile_pin;
    std::wstring canonical_profile;
    InstallScope original_install;
    Plan plan;
    EnrollmentScope successor;
    std::unique_ptr<CommittedSuccessorAuthority> original;
};
enum class CommittedRuntimeWait { naturally_retired, exact_action, fenced };
struct CommittedRuntimeDecision final {
    CommittedRuntimeWait status{CommittedRuntimeWait::fenced};
    std::unique_ptr<CommittedRuntimeInstall> install;
};
class LauncherRuntimeCustodian {
public:
    virtual ~LauncherRuntimeCustodian() = default;
    // Receive exact fenced result or enabled candidate into independent
    // custody; true requires actual regular Desktop takeover proof.
    virtual bool retain_and_confirm(std::optional<ProtectedSuccessorAttempt>&&,const InstallScope&) noexcept = 0;
};
class CommittedLauncherRuntime : public LauncherRuntimeCustodian {
public:
    // Independently retained original supervisor observes this exact child/Job
    // and its actual application-owned opt-in action, or exact natural exit.
    // No startup deadline is recycled as action authority here.
    virtual CommittedRuntimeDecision wait_once(const HeldInstallation& active_native,
        HANDLE actual_desktop,HANDLE actual_job,const Plan& already_committed) noexcept = 0;
};
class FirstLauncherRuntime : public LauncherRuntimeCustodian {
public:
    virtual CommittedRuntimeDecision wait_first_once(const HeldInstallation& active_native,HANDLE actual_desktop,
        HANDLE actual_job,const FirstInstallSubject& authenticated_first) noexcept = 0;
};
bool publish_first_launcher_runtime(ProtectedActiveOwner&&,const FirstInstallSubject&,
    std::shared_ptr<FirstActiveAuthority>,std::shared_ptr<FirstLauncherRuntime>) noexcept;
bool publish_committed_launcher_runtime(ProtectedActiveOwner&&,HeldInstallation&& historical,const Plan&,
    std::shared_ptr<CommittedActiveAuthority>,std::shared_ptr<CommittedLauncherRuntime>) noexcept;
std::unique_ptr<LauncherIngress> acquire_protected_launcher_ingress() noexcept;
int run_managed_launcher() noexcept;
}
