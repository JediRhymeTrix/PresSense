#pragma once
#include "update_desktop_continuation_windows.hpp"
#include "update_disposable_launcher_entry_windows.hpp"

namespace pressense::bootstrap {
// The separately protected product supplier supplies these actual owned
// native inputs. No renderer, argument, environment, or wire marker can
// instantiate the independently verified capsule or authority objects.
struct DisposableDesktopIssuer final {
    std::shared_ptr<const HeldInstallation> tools;
    Handle verifier,process,logical_launcher_job;
    ChildIdentity birth{};
};
struct DisposableDesktopOffer final {
    ApprovedDisposableCapsule capsule;
    HeldInstallation launcher,candidate;
    Handle scratch,profile,installed_root,installed_profile,profile_writer,exact_desktop_job;
    std::shared_ptr<void> lifecycle;
    EnrollmentCurrent current{};
    std::uint64_t generation{},native_startup_cutoff{};
    std::optional<DisposableDesktopIssuer> physical;
};

// Pre-main product compositor: actual native Enrollment -> Ready -> Enable
// -> private scratch lifecycle. No production owner token is published.
// Distinct protected source role. An ordinary or next-slot startup is not
// allowed to enter the predecessor-only cooperative Quit lifecycle.
struct DisposablePriorDesktopOffer final { DisposableDesktopOffer held; Digest predecessor_build; };
std::optional<DisposablePriorDesktopOffer> acquire_disposable_prior_desktop_offer() noexcept;
bool prepare_disposable_desktop_before_main(DisposableDesktopOffer) noexcept;
std::optional<DisposableDesktopOffer> acquire_disposable_desktop_offer() noexcept;
}

// 0 absent, 1 real cooperative retirement, 41 protected startup refused.
extern "C" std::uint32_t ps_update_disposable_desktop_lifecycle() noexcept;
