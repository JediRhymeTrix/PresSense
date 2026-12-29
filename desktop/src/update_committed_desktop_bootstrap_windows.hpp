#pragma once
#include "update_desktop_owner_abi_windows.hpp"
#include "update_first_host_windows.hpp"

namespace pressense::bootstrap {
class CommittedDesktopBootstrapAuthority : public CommittedActiveEnrollmentAuthority, public OwnerEnableAuthority {
public:
    // Holds the exact independently commissioned launcher/owner/profile,
    // recovery supervisor, original cutoff and protected normal-mode scope.
    // No shared validation callback may reacquire the launcher's write lock.
    virtual bool original_startup_current(const EnrollmentScope&, const ReadyScope&,
        std::uint64_t cutoff) noexcept = 0;
};
struct HeldCommittedDesktopBoot final {
    HeldInstallation launcher, desktop;
    EnrollmentScope enrolled;
    ReadyScope ready;
    std::uint64_t original_cutoff;
    std::shared_ptr<CommittedDesktopBootstrapAuthority> original;
    std::unique_ptr<DesktopContinuationAuthority> continuation;
    std::unique_ptr<DesktopOwnerCheckAuthority> check;
    std::unique_ptr<DesktopStageAuthority> stage;
    std::unique_ptr<DesktopActiveSessionAuthority> active;
    std::unique_ptr<NormalEnableReceiptPipe> committed_ack;
};
// The dedicated measured supervisor authenticates this one original supply.
// Ordinary links supply no scope, never taking it from arguments or env.
std::optional<HeldCommittedDesktopBoot> take_independent_committed_desktop_boot_once() noexcept;

class FirstDesktopBootstrapAuthority : public FirstActiveEnrollmentAuthority, public OwnerEnableAuthority {
public:
    // The independent commissioned owner rechecks retirement of the real
    // FIRST acknowledgment and the separately issued startup lease.
    virtual bool original_first_startup_current(const FirstInstallSubject&,const ReadyScope&,
        std::uint64_t startup_cutoff) noexcept = 0;
};
struct HeldFirstDesktopBoot final {
    HeldInstallation launcher, desktop;
    FirstInstallSubject first;
    ReadyScope ready;
    std::uint64_t startup_cutoff;
    std::shared_ptr<FirstDesktopBootstrapAuthority> original;
    std::unique_ptr<DesktopContinuationAuthority> continuation;
    std::unique_ptr<DesktopOwnerCheckAuthority> check;
    std::unique_ptr<DesktopStageAuthority> stage;
    std::unique_ptr<DesktopActiveSessionAuthority> active;
};
// A recognized independently supervised route that cannot attach must refuse,
// never downgrade to the committed receiver. Default build returns no claim.
std::optional<HeldFirstDesktopBoot> take_independent_first_desktop_boot_once(bool& claimed) noexcept;
class SuccessorDesktopBootstrapAuthority : public SuccessorEnrollmentAuthority, public OwnerEnableAuthority {
public:
    virtual bool original_successor_startup_current(const Plan&,const EnrollmentScope&,const ReadyScope&,
        std::uint64_t cutoff) noexcept=0;
    // Exact durable prior->new Commit, same retained candidate/Job and same original.
    virtual bool matches_committed_successor(const Plan&,const EnrollmentScope&,const ReadyScope&,
        HANDLE exact_prior_launcher,const HeldInstallation& prior,const HeldInstallation& next,
        std::uint64_t cutoff) noexcept=0;
};
struct HeldSuccessorDesktopBoot final {
    HeldInstallation prior, candidate;
    Plan plan;
    EnrollmentScope enrolled;
    ReadyScope ready;
    std::uint64_t cutoff;
    std::shared_ptr<SuccessorDesktopBootstrapAuthority> original;
    std::unique_ptr<DesktopContinuationAuthority> continuation;
    std::unique_ptr<DesktopOwnerCheckAuthority> check;
    std::unique_ptr<DesktopStageAuthority> stage;
    std::unique_ptr<DesktopActiveSessionAuthority> active;
};
std::optional<HeldSuccessorDesktopBoot> take_independent_successor_desktop_boot_once(bool& claimed) noexcept;
}
