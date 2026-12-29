#pragma once
#include "update_launcher_ingress_windows.hpp"
#include "update_normal_enable_receipt_windows.hpp"

#include <memory>

namespace pressense::bootstrap {
// Scope held by the independent commissioned supervisor; it owns the
// protected enrollment and profile writer. Its decision is not derived from
// a caller's command, the startup event, or the mutable journal alone.
struct CommittedSessionEpoch final {
    std::uint64_t session_epoch{}, profile_revision{}, focus_epoch{};
    bool operator==(const CommittedSessionEpoch&) const = default;
};
class OriginalCommittedSession {
public:
    virtual ~OriginalCommittedSession() = default;
    virtual std::optional<CommittedSessionEpoch> sample_exact(const ChildIdentity& supervisor,
        const ChildIdentity& launcher, const ChildIdentity& desktop,
        const EnrollmentScope&, const Plan&) noexcept = 0;
    // Corroborate the original authenticated, consumed Enable, not the event
    // alone or a caller Boolean. This is only valid under the startup cutoff.
    virtual bool corroborate_consumed_enable(const ChildIdentity& desktop,
        const ReadyScope&, std::uint64_t original_cutoff) noexcept = 0;
};

// Construct and retain in the independent supervisor, not in the launcher or
// Desktop. A broker receives its own narrowly duplicated child+Job handles
// from the already authenticated startup transaction before acknowledging custody.
// This object is runtime membership/readback only; it cannot issue an action
// lease, reopen a new owner, signal Enable, or authorize a journal mutation.
class CommittedSessionCustody final {
public:
    static std::unique_ptr<CommittedSessionCustody> hold_before_enable(
        std::shared_ptr<OriginalCommittedSession>, HeldInstallation&& supervisor_image,
        HeldInstallation&& launcher_image, HeldInstallation&& historical, HeldInstallation&& active,
        HANDLE launcher, HANDLE desktop, HANDLE job, const ReadyObservation&, const ReadyScope&,
        const EnrollmentScope&, const Plan&, std::uint64_t startup_cutoff,
        std::unique_ptr<NormalEnableReceiptPipe>) noexcept;
    CommittedSessionCustody(const CommittedSessionCustody&) = delete;
    ~CommittedSessionCustody() = default;
    bool launch_custody_current(HANDLE desktop, HANDLE job, const EnrollmentScope&,
        std::uint64_t exact_startup_cutoff) noexcept;
    // Only the pre-effect one-shot capability uses the unread pipe state.
    bool consumed_ack_endpoint_current(HANDLE desktop,HANDLE job,const ReadyScope&,const EnrollmentScope&,
        const Plan&,std::uint64_t exact_startup_cutoff) noexcept;
    // Only after the original independent Ready/Commit/Enable handshake has
    // been corroborated by the commissioned supervisor. No membership can
    // survive a revoked owner, changed physical slot, or lost child Job.
    bool complete_enable_once() noexcept;
    std::optional<CommittedSessionEpoch> read_active() noexcept;
    // Receiver for original supervisor transport. Runs only in the held
    // independent process, after the issuer's Enable transaction returned.
    std::optional<CommittedRuntimeAcknowledgement> acknowledge_committed_for_launcher(
        HANDLE exact_desktop,HANDLE exact_job,const ReadyScope&,const EnrollmentScope&,
        const Plan&,std::uint64_t original_cutoff) noexcept;
private:
    CommittedSessionCustody(std::shared_ptr<OriginalCommittedSession>, HeldInstallation&&,
        HeldInstallation&&, HeldInstallation&&, HeldInstallation&&, Handle&&,
        Handle&&, Handle&&, Handle&&, ChildIdentity, ChildIdentity, ChildIdentity,
        EnrollmentScope, Plan, std::uint64_t) noexcept;
    std::optional<CommittedSessionEpoch> sample() noexcept;
    std::optional<CommittedSessionEpoch> read_committed() noexcept;
    static bool during_read(void*) noexcept;

    std::shared_ptr<OriginalCommittedSession> original_;
    HeldInstallation supervisor_image_, launcher_image_, historical_, active_;
    Handle self_, launcher_, desktop_, job_;
    ChildIdentity supervisor_id_{}, launcher_id_{}, desktop_id_{};
    ReadyScope initial_ready_{};
    EnrollmentScope enrolled_{};
    Plan plan_{};
    std::uint64_t startup_cutoff_{}, runtime_epoch_{};
    bool checking_{}, fenced_{}, enable_attempted_{}, enabled_{};
    std::unique_ptr<NormalEnableReceiptPipe> consumed_ack_;
};
}
