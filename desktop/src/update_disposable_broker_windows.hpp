#pragma once
#include "update_disposable_capsule_reader_windows.hpp"

namespace pressense::bootstrap {
struct ReceivedDisposableStartup;
// Internal one-attempt bridge. The protected provisioner owns the disposable
// namespace, held verifier/issuer, exact current lease, and an independent
// retirement/rollback observation. No API accepts destination path strings.
struct DisposableBrokerInputs final {
    NativeDisposableObservations observations;
    std::shared_ptr<const HeldInstallation> issuer_tools;
    Handle issuer, verifier, scratch_root, profile, launcher_image, catalog;
    Handle installed_root, installed_profile;
    std::optional<HeldInstallation> previous,candidate;
    std::optional<ProtectedDisposablePeer> ingress;
    std::unique_ptr<DisposableOwnerAuthority> owner;
    std::shared_ptr<DisposableCandidateActivation> activation;
    ChildIdentity exact_issuer{};
    EnrollmentCurrent current{};
    std::shared_ptr<void> protection;
    std::uint64_t wrapper_cap{};
};

class DisposableBroker final {
public:
   // Success means a private committed journal only. It never admits an
   // installation, proves rollback, or authorizes cleanup of an uncertain run.
    DisposableLaunchExit run_once(DisposableBrokerInputs,
        std::span<const unsigned char> grant,std::span<const unsigned char> bundle) noexcept;
    DisposableLaunchExit run_received_once(DisposableBrokerInputs) noexcept;
private:
    bool attempted_{};
};

// Internal startup slot shared with managed enrollment and owner, not argv/env.
// Call only from the independently protected inherited provider, with the
// actual already-associated launcher Job and a separately measured final PE.
bool publish_protected_disposable_startup(DisposableBrokerInputs,
    std::shared_ptr<const HeldInstallation> measured_launcher,Handle exact_launch_job,
    const ReceivedDisposableStartup&) noexcept;}
