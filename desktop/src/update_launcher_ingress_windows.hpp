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
class SuccessorJournalAuthority : public OwnerAuthority {
public:
    // Persist/corroborate actual candidate readiness under the journal and
    // profile leases. This call cannot grant Enable or substitute for Ready.
    virtual bool retain_exact_ready(const Plan&, const ReadyObservation&, HANDLE candidate_process) noexcept = 0;
};class ProtectedSuccessorAttempt final {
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
    const HeldInstallation& installation() const noexcept { return installation_; }
    std::optional<EnrollmentChannel> launch_once() noexcept;
    // Separate accepted-update path. Caller must retain the returned attempt
    // through successor ownership/reap; an uncertain step never permits retry.
    std::optional<ProtectedSuccessorAttempt> activate_successor(const HeldInstallation& destination,
        Handle&& candidate_job, AcceptedInstall&, SuccessorJournalAuthority& durable,
        const Plan&, const EnrollmentScope& successor) noexcept;
private:
    ProtectedActiveOwner(HeldInstallation&&, Handle&&, EnrollmentScope, std::uint64_t,
        std::shared_ptr<EnrollmentStartupAuthority>, EnrollmentCurrent, std::shared_ptr<void>) noexcept;
    HeldInstallation installation_;
    Handle job_;
    EnrollmentScope scope_{};
    std::uint64_t cutoff_{};
    std::shared_ptr<EnrollmentStartupAuthority> authority_;
    EnrollmentCurrent current_{};
    std::shared_ptr<void> context_;
    bool started_{}, successor_attempted_{};
};
using ActiveOwnerContinue = LauncherExit (*)(EnrollmentChannel&, HANDLE exact_job,
    const HeldInstallation&, void* context, EnrollmentCurrent still_authorized,
    void* authorization_scope) noexcept;
bool publish_protected_active_owner(ProtectedActiveOwner&&, ActiveOwnerContinue, std::shared_ptr<void>) noexcept;
std::unique_ptr<LauncherIngress> acquire_protected_launcher_ingress() noexcept;
int run_managed_launcher() noexcept;
}
