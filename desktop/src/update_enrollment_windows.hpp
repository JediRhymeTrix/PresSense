#pragma once

#include "update_bootstrap_windows.hpp"
#include "update_held_candidate_windows.hpp"
#include "update_prior_owner_windows.hpp"

namespace pressense::bootstrap {
// Caller supplies an independently enrolled scope. The wire is not authority
// to enroll, create a stage, decide consent, or activate a version.
struct EnrollmentScope {
    Digest install, slot, build, profile;
    std::uint64_t generation;
    bool operator==(const EnrollmentScope&) const noexcept = default;
};
struct InstallScope {
    Digest catalog, artifact;
    std::array<unsigned char, 20> source;
    std::array<char, 64> tag; // zero-padded canonical vX.Y.Z[-stage.N]
    std::uint64_t revision, consent, size, repository_id, release_id;
    std::uint64_t original_cutoff, focus_epoch; // admitted once, GetTickCount64 units
    unsigned char flavor; // managed Windows classic=1, transient=2
    unsigned char channel; // stable=0, beta=1, alpha=2
    bool operator==(const InstallScope&) const noexcept = default;
};
using EnrollmentCurrent = bool (*)(void*) noexcept;

// Private link-time boundary. It must authenticate the actual held
// launcher/startup issuer separately from the inherited enrollment frame.
class EnrollmentStartupAuthority {
public:
    virtual ~EnrollmentStartupAuthority() = default;
    virtual bool authenticate_launcher(HANDLE actual_launcher, const HeldInstallation& held,
        const EnrollmentScope& expected, std::uint64_t original_cutoff) noexcept = 0;
};
struct Plan;
enum class PresendDisposition { not_sent, blocked, uncertain };
bool managed_install_scope_shape(const InstallScope&) noexcept;

// False means a prior post-Create attempt still owns exact process/job pins.
// A successful kill request alone never opens the gate.
bool reap_failed_enrollment_launch() noexcept;
#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
enum class InertEnrollmentFault { none, kill_denied, wait_denied };
void fixture_enrollment_fault(InertEnrollmentFault) noexcept;
HANDLE fixture_failed_enrollment_process() noexcept;
#endif

class AcceptedInstall {
public:
    AcceptedInstall(AcceptedInstall&&) noexcept = default;
    AcceptedInstall& operator=(AcceptedInstall&&) = delete;
    AcceptedInstall(const AcceptedInstall&) = delete;
    const EnrollmentScope& enrollment() const noexcept { return enrollment_; }
    const InstallScope& ticket() const noexcept { return ticket_; }
    const Digest& nonce() const noexcept { return nonce_; }
    const ChildIdentity& requester() const noexcept { return requester_; }
    std::uint64_t cutoff() const noexcept { return cutoff_; }
    bool current() const noexcept;
    bool candidate_pinned(const HeldInstallation&) const noexcept;
    // Only after the separate native graceful quit has positively reaped the
    // exact requesting owner/job. No synthetic marker or copied scope can mint this.
    bool consume_retired() noexcept;
private:
    friend class EnrollmentChannel;
    AcceptedInstall(EnrollmentScope e, InstallScope t, Digest nonce, ChildIdentity requester, std::uint64_t cutoff, Handle child, Handle job) noexcept
        : enrollment_(e), ticket_(t), nonce_(nonce), requester_(requester), cutoff_(cutoff), child_(std::move(child)), job_(std::move(job)) {}
    EnrollmentScope enrollment_;
    InstallScope ticket_;
    Digest nonce_;
    ChildIdentity requester_;
    std::uint64_t cutoff_{};
    Handle child_, job_;
    std::optional<HeldCandidatePins> candidate_;
    bool consumed_{};
};

class ReadyPipe;
struct ReadyScope;
class ReadyObservation;
class ManagedEnableGate;
class EnrollmentChannel {
public:
    // Spawn only the Desktop in the held local slot. No command/handle/path
    // input comes from the request. The provided private job is retained.
    static std::optional<EnrollmentChannel> launch(const HeldInstallation&,
        HANDLE job, const EnrollmentScope&, std::uint64_t cutoff,
        EnrollmentCurrent, void*) noexcept;
    static std::optional<EnrollmentChannel> launch_authorized(const HeldInstallation&, HANDLE job,
        const EnrollmentScope&, std::uint64_t cutoff, EnrollmentCurrent, void*,
        EnrollmentStartupAuthority&) noexcept;
    static std::optional<EnrollmentChannel> launch_paired_authorized(const HeldInstallation& previous,
        const HeldInstallation& destination, HANDLE job, const EnrollmentScope&, std::uint64_t cutoff,
        EnrollmentCurrent, void*, EnrollmentStartupAuthority&, ReadyPipe&, ManagedEnableGate&,
        const ReadyScope&, std::optional<ReadyObservation>&) noexcept;
    HANDLE desktop_process() const noexcept { return child_.value; }
#ifdef PRESSENSE_DESKTOP_OWNER_ABI_INERT_FIXTURE
    bool fixture_trigger_quit() noexcept { return prior_quit_ && prior_quit_->fixture_trigger(); }
    bool fixture_observed_quit_ack() const noexcept { return prior_quit_ && prior_quit_->fixture_acknowledged(); }
#endif
    std::optional<Handle> retire_previous(AcceptedInstall&, const HeldInstallation& previous,
        const HeldInstallation& staged, HANDLE previous_helper, HANDLE profile_pin, const std::wstring& profile,
        EnrollmentCurrent, void*) noexcept;
    // One attempt, fixed trusted expected stage. Caller performs any later
    // quiescence, typed transaction, journal and Ready proof separately.
    bool receive(const HeldInstallation&, const InstallScope& expected,
        std::uint64_t cutoff, EnrollmentCurrent, void*) noexcept;
    std::optional<AcceptedInstall> receive_held_for_adoption(const HeldInstallation& previous, const Inventory& staged,
        const Plan&, const InstallScope& expected, std::uint64_t cutoff, EnrollmentCurrent, void*) noexcept;
#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
    std::optional<AcceptedInstall> receive_for_adoption(const HeldInstallation&, const InstallScope& expected,
        std::uint64_t cutoff, EnrollmentCurrent, void*) noexcept;
#endif
private:
    static std::optional<EnrollmentChannel> launch_impl(const HeldInstallation&, HANDLE job,
        const EnrollmentScope&, std::uint64_t cutoff, EnrollmentCurrent, void*,
        EnrollmentStartupAuthority*, const HeldInstallation* previous = nullptr,
        ReadyPipe* ready = nullptr, ManagedEnableGate* enable = nullptr,
        const ReadyScope* = nullptr, std::optional<ReadyObservation>* = nullptr) noexcept;
    std::optional<AcceptedInstall> receive_owner(const HeldInstallation&, const InstallScope& expected,
        std::uint64_t cutoff, EnrollmentCurrent, void*) noexcept;
    std::optional<HeldInstallation> paired_launcher_slot_;
    Handle child_, job_, reply_;
    ChildIdentity launcher_{}, desktop_{};
    EnrollmentScope scope_{};
    Digest nonce_{};
    std::uint64_t received_cutoff_{};
    CandidateHandleWire received_handles_{};
    std::optional<PriorQuitChannel> prior_quit_;
    bool used_{};
};

 // Exact child-side descriptors from the protected host's atomic HANDLE_LIST.
 // The protected launch code owns disposition until attach succeeds.
struct PairedEnrollmentStreams {
    HANDLE challenge, reply, launcher;
    HANDLE ready_input, ready_output, enable;
};
struct PairedReadyEndpoints {
    Handle input, output, enable;
};
class DesktopEnrollment {
public:
    // Call early (before logs/threads) from the real Desktop entry point.
    // Normal direct/portable launches have no such descriptor pair. No
    // command-line argument, environment secret or registry flag is read.
    static std::optional<DesktopEnrollment> attach(const HeldInstallation&,
        const EnrollmentScope& independently_expected,
        std::uint64_t cutoff, EnrollmentCurrent, void*) noexcept;
    std::optional<PriorQuitEndpoint> take_prior_quit() noexcept;
    HANDLE launcher_process() const noexcept { return launcher_handle_.value; }
    static std::optional<DesktopEnrollment> attach_shipped_authorized(
        const HeldInstallation& previous, const HeldInstallation& destination,
        const EnrollmentScope&, std::uint64_t cutoff, EnrollmentCurrent, void*,
        EnrollmentStartupAuthority&, PairedReadyEndpoints&) noexcept;
    static std::optional<DesktopEnrollment> attach_paired_authorized(
        const HeldInstallation& previous, const HeldInstallation& destination,
        const PairedEnrollmentStreams&, const EnrollmentScope&, std::uint64_t cutoff,
        EnrollmentCurrent, void*, EnrollmentStartupAuthority&) noexcept;
    static std::optional<DesktopEnrollment> attach_authorized(const HeldInstallation&,
        const EnrollmentScope&, std::uint64_t cutoff, EnrollmentCurrent, void*,
        EnrollmentStartupAuthority&) noexcept;
#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
    bool submit(const HeldInstallation&, const InstallScope&,
        std::uint64_t cutoff, EnrollmentCurrent, void*) noexcept;
#endif
private:
    static std::optional<DesktopEnrollment> attach_impl(const HeldInstallation&,
        const EnrollmentScope&, std::uint64_t cutoff, EnrollmentCurrent, void*,
        EnrollmentStartupAuthority*, const HeldInstallation* previous = nullptr,
        const PairedEnrollmentStreams* streams = nullptr, PairedReadyEndpoints* shipped = nullptr) noexcept;
    DesktopEnrollment() = default;
    friend class DesktopContinuation;
    bool binds_reservation(const HeldInstallation&, const EnrollmentScope&, std::uint64_t,
        EnrollmentCurrent, void*, const HeldInstallation*) const noexcept;
    enum class Send { not_sent, attempted, written };
    Send submit_reserved(const HeldInstallation&, const InstallScope&, const CandidateHandleWire&,
        std::uint64_t cutoff, EnrollmentCurrent, void*, const HeldInstallation*) noexcept;
    friend PresendDisposition send_reserved_managed(DesktopEnrollment&, const HeldInstallation&,
        const HeldInstallation&, const Plan&, const EnrollmentScope&, const InstallScope&,
        std::uint64_t, EnrollmentCurrent, void*, const BorrowedCandidateHandles*, const HeldInstallation*) noexcept;
    Handle launcher_handle_, reply_;
    std::uint64_t startup_cutoff_{};
    std::optional<PriorQuitEndpoint> prior_quit_;
    ChildIdentity launcher_{}, desktop_{};
    EnrollmentScope scope_{};
    Digest nonce_{};
    bool used_{};
};
}
