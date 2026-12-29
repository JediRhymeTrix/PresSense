#pragma once
#include "update_launcher_ingress_windows.hpp"
#include "update_first_host_windows.hpp"

namespace pressense::bootstrap {
enum class CommittedLauncherIntake { ordinary, staged, denied };
struct HeldCommittedLauncherBoot final {
    HeldInstallation active, historical;
    Handle job;
    EnrollmentScope enrolled;
    Plan already_committed;
    std::uint64_t startup_cutoff{};
    std::shared_ptr<EnrollmentStartupAuthority> startup;
    EnrollmentCurrent current{};
    std::shared_ptr<void> held_original;
    std::shared_ptr<CommittedActiveAuthority> active_authority;
    std::shared_ptr<CommittedLauncherRuntime> runtime;
};
struct HeldFirstRuntimeLauncherBoot final {
    HeldInstallation active;
    Handle job;
    FirstInstallSubject authenticated_first;
    std::uint64_t fresh_startup_cutoff{};
    std::shared_ptr<EnrollmentStartupAuthority> startup;
    EnrollmentCurrent current{};
    std::shared_ptr<void> held_original;
    std::shared_ptr<FirstActiveAuthority> first_authority;
    std::shared_ptr<FirstLauncherRuntime> runtime;
};
struct IndependentCommittedLauncherBoot final {
    bool recognized{};
    std::optional<HeldCommittedLauncherBoot> supply;
    std::optional<HeldFirstRuntimeLauncherBoot> first;
};
// The independently commissioned startup provider discovers and corroborates
// its own exact launcher/owner, retained Job, immutable enrolled profile and
// runtime broker. No args, paths, env, markers or inherited handles alone
// constitute a match or can select this role.
IndependentCommittedLauncherBoot take_independent_committed_launcher_boot_once() noexcept;
CommittedLauncherIntake stage_committed_launcher_from_native_entry() noexcept;
}
