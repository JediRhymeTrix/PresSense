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
        EnrollmentCurrent, void*) noexcept;
    bool retire() noexcept;
private:
    bool launch_impl(const std::wstring& root, const FirstInstallSubject&,
        EnrollmentCurrent, void*, InitialIssuerAdmission*) noexcept;
    Handle child_, job_, ack_;
    std::optional<HeldInstallation> held_;
    std::unique_ptr<InitialIssuerAdmission> authenticated_;
    bool launched_{};
};

// Returns a single in-process claim, never a transferable token. Independent
// issuer authentication must use the inherited process, not a PID from the wire.
bool consume_authenticated_first_installer(InitialIssuerAdmission&, const FirstInstallSubject&,
    EnrollmentCurrent, void*) noexcept;
bool consume_first_installer(const HeldInstallation&, const FirstInstallSubject&,
    EnrollmentCurrent, void*) noexcept;
}
