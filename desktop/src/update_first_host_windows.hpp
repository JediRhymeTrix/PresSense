#pragma once

#include "update_enrollment_windows.hpp"
#include <memory>

namespace pressense::bootstrap {

// Product contract for an independently provisioned keyless installer issuer.
// The canonical signature policy must bind this entire subject and the
// exact held role inventory. The Windows receipt alone is never its issuer.
struct FirstInstallSubject {
    EnrollmentScope enrollment{};
    InstallScope release{};
    Inventory inventory{};
    bool operator==(const FirstInstallSubject&) const noexcept = default;
};

#ifdef PRESSENSE_FIRST_HOST_INERT_FIXTURE
void fixture_first_host_retirement_blocked(bool) noexcept;
void fixture_first_host_before_ack(void (*callback)(void*) noexcept, void* context) noexcept;
#endif
class InitialIssuerAdmission;
class MeasuredFirstCustodySender;
class ParkedFirstAcknowledgment final {
public:
    ParkedFirstAcknowledgment(ParkedFirstAcknowledgment&&) noexcept = default;
    ParkedFirstAcknowledgment(const ParkedFirstAcknowledgment&) = delete;
    const FirstInstallSubject& subject() const noexcept {return subject_;}
    const HeldInstallation& exact_target() const noexcept {return target_;}
    const ChildIdentity& identity() const noexcept {return identity_;}
private:
    friend class FirstInstallerHost;
    friend class MeasuredFirstCustodySender;
    friend class MeasuredFirstCustodyReceiver;
    ParkedFirstAcknowledgment(FirstInstallSubject subject,HeldInstallation&& target,ChildIdentity identity,
        Handle&& launcher,Handle&& job,Handle&& ack) noexcept
        : subject_(subject),target_(std::move(target)),identity_(identity),
          launcher_(std::move(launcher)),job_(std::move(job)),ack_(std::move(ack)) {}
    FirstInstallSubject subject_;
    HeldInstallation target_;
    ChildIdentity identity_;
    Handle launcher_,job_,ack_;
};
class ObservedFirstAcknowledgment final {
public:
    ObservedFirstAcknowledgment(ObservedFirstAcknowledgment&&) noexcept = default;
    ObservedFirstAcknowledgment(const ObservedFirstAcknowledgment&) = delete;
    const FirstInstallSubject& subject() const noexcept {return subject_;}
    const HeldInstallation& exact_target() const noexcept {return target_;}
    const ChildIdentity& identity() const noexcept {return identity_;}
    bool original_naturally_retired() const noexcept;
private:
    friend class FirstInstallerHost;
    friend class MeasuredFirstCustodySender;
    friend class MeasuredFirstCustodyReceiver;
    ObservedFirstAcknowledgment(FirstInstallSubject subject,HeldInstallation&& target,ChildIdentity identity,
        Handle&& launcher,Handle&& job,Handle&& ack) noexcept
        : subject_(subject), target_(std::move(target)), identity_(identity),
          launcher_(std::move(launcher)),job_(std::move(job)),ack_(std::move(ack)) {}
    FirstInstallSubject subject_;
    HeldInstallation target_;
    ChildIdentity identity_;
    Handle launcher_,job_,ack_;
};
class FirstAcknowledgmentCustodian {
public:
    virtual ~FirstAcknowledgmentCustodian() = default;
    // The child is still suspended. Verify the exact live mapped launcher,
    // compare Job and held slot, reserve the original, and do not consume ACK
    // bytes. This grants neither successful ACK nor a new startup lease.
    virtual bool retain_parked_first(ParkedFirstAcknowledgment&&) noexcept = 0;
    // The independently commissioned stock supervisor retains this verified
    // original, then proves retirement before creating a distinct regular
    // startup. It cannot treat the live ACK as permission to spawn in its Job.
    virtual bool retain_observed_first(ObservedFirstAcknowledgment&&) noexcept = 0;
};
class FirstInstallerHost {
public:
    FirstInstallerHost(const FirstInstallerHost&) = delete;
    FirstInstallerHost(FirstInstallerHost&&) = delete;
    FirstInstallerHost();
    ~FirstInstallerHost();
    // Returns true only if an independently provisioned trust provider has
    // authenticated the held slot and a one-shot receipt reached its launcher.
    // After CreateProcess succeeds this object retains the exact child/job
    // until this caller observes root, job, and receipt pipe retirement.
    bool launch(const std::wstring& root, const FirstInstallSubject&,
        EnrollmentCurrent, void*) noexcept;
    // The protected issuer retains this admitted instance through native
    // launch/ACK. It cannot be supplied by an ordinary path-based caller.
    bool launch_authenticated(InitialIssuerAdmission&&, const FirstInstallSubject&,
        EnrollmentCurrent, void*,FirstAcknowledgmentCustodian* = nullptr) noexcept;
    bool retire() noexcept;
private:
    bool launch_impl(const std::wstring& root, const FirstInstallSubject&,
        EnrollmentCurrent, void*, InitialIssuerAdmission*,FirstAcknowledgmentCustodian* = nullptr) noexcept;
    Handle child_, job_, ack_;
    std::optional<HeldInstallation> held_;
    std::unique_ptr<InitialIssuerAdmission> authenticated_;
    bool launched_{},custody_ack_observed_{};
    std::uint64_t custody_cutoff_{};
};

// Returns a single in-process claim, never a transferable token. Independent
// issuer authentication must use the inherited process, not a PID from the wire.
bool consume_authenticated_first_installer(InitialIssuerAdmission&, const FirstInstallSubject&,
    EnrollmentCurrent, void*) noexcept;
bool consume_first_installer(const HeldInstallation&, const FirstInstallSubject&,
    EnrollmentCurrent, void*) noexcept;
}
