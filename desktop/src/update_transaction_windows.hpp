#pragma once
#include "update_bootstrap_windows.hpp"
#include "update_ready_windows.hpp"
#include "update_enrollment_windows.hpp"
#include "update_terminal_windows.hpp"
namespace pressense::bootstrap {

class AcceptedInstall;
struct FirstInstallSubject;
class FirstActiveAuthority;

// The router constructs these values from its independently enrolled inputs,
// never from a user-editable command, environment variable, or record alone.
struct Plan {
    Digest installation, approved_release, previous_profile, previous_slot, next_slot;
    std::uint64_t consent_generation{};
    bool operator==(const Plan&) const = default;
};
enum class Slot { previous, candidate, fenced };
enum class Outcome { committed, rolled_back, refused, fenced };

// Implemented by the authenticated supervised owner. All methods are called
// with the transaction file lease held; production must also retain the
// exact application/profile-writer lease in the implementation.
class OwnerAuthority {
public:
    virtual ~OwnerAuthority() = default;
    virtual bool exact_current_scope(const Plan&) noexcept = 0;
    virtual bool old_owner_effects_and_writer_quiesced(const Plan&) noexcept = 0;
    virtual bool same_profile_revision(const Plan&) noexcept = 0;
    // Launch via the authenticated parked-child path; must bind native PID,
    // creation/held image, generation, profile revision, and exact private Ready.
    virtual bool start_and_observe_exact_candidate_ready(const Plan&) noexcept = 0;
    virtual bool candidate_retired(const Plan&) noexcept = 0;
    // Check a persisted exact Ready receipt after interruption, not a marker/boolean.
    virtual bool corroborate_durable_ready(const Plan&) noexcept = 0;
    virtual bool prior_pair_and_profile_safe(const Plan&) noexcept = 0;
};

// Creates nothing unless explicit authority succeeds. On ambiguity leaves the
// append-only fence in place. Committed record is this generation's active
// pointer, readable only through the same router/guard; it does not replace
// running files or copy any profile.
Outcome promote_local(const HeldInstallation& previous, const HeldInstallation& candidate,
                      OwnerAuthority& owner, const Plan& plan) noexcept;
std::optional<HeldInstallation> repin_adopted(const HeldInstallation& previous,
    const Inventory& authenticated_inventory, const Plan& authenticated_plan) noexcept;
// Recovery requires independently authenticated Plan + inventory. A partial
// or missing mapping never promotes or deletes a candidate.
Outcome recover_adopted(const HeldInstallation& previous, const Inventory& authenticated_inventory,
    OwnerAuthority&, const Plan& authenticated_plan) noexcept;
Outcome recover_local(const HeldInstallation& previous, const HeldInstallation& candidate,
                      OwnerAuthority& owner, const Plan& plan) noexcept;
// Read-back only: exact Reverted journal, never an unchanged-clean slot or
// a post-Commit undo. An independent caller must retain the real owner/proofs.
bool read_durable_reverted_journal(const HeldInstallation& previous,const HeldInstallation& candidate,
    OwnerAuthority&,const Plan&,EnrollmentCurrent,void*) noexcept;
// Exact committed/adopted held pair observation only. This never creates a
// lock, grants a runtime or action lease, or replaces the original role gate.
bool read_held_committed_session_facts(const HeldInstallation&, const HeldInstallation&,
    const Plan&, EnrollmentCurrent, void*) noexcept;
// Candidate-side exact immutable Commit/adoption readback, not writer authority.
bool corroborate_role6_committed_pair(const HeldInstallation&,const HeldInstallation&,
    const Plan&,EnrollmentCurrent,void*) noexcept;
// Independent witness may read this journal without possessing OwnerAuthority.
// The callback corroborates exact independent pins/lease under the existing
// transaction lock. True is journal evidence only.
bool read_held_reverted_journal_facts(const HeldInstallation& previous,const HeldInstallation& candidate,
    const Plan&,EnrollmentCurrent,void*) noexcept;
Slot lookup_local(const HeldInstallation& previous, const HeldInstallation& candidate,
                  OwnerAuthority& owner, const Plan& plan) noexcept;

// Before allocating fresh scratch, an enrolled owner must check this bounded
// native lane under its existing install-owner transaction routing. Missing
// or malformed entitlement is never treated as a clean existing reservation.
bool managed_reservation_clear(const HeldInstallation& previous) noexcept;
// Caller owns one freshly minted local stage; `blocked` did not reserve that
// new stage. `uncertain` reserved it (or may have); preserve the exact pins and
// directory for later recovery. There is no positive acknowledgement here.
PresendDisposition send_reserved_managed(DesktopEnrollment&, const HeldInstallation& previous,
    const HeldInstallation& prepared, const Plan&, const EnrollmentScope&, const InstallScope&,
    std::uint64_t cutoff, EnrollmentCurrent, void*, const BorrowedCandidateHandles* borrowed = nullptr, const HeldInstallation* launcher_slot = nullptr) noexcept;
// Restart/ambiguity reader. Authentication comes from independently supplied
// scope and signed inventory, not from the journal. Never promotes or deletes.
std::optional<HeldInstallation> repin_reserved(const HeldInstallation& previous,
    const Inventory&, const Plan&, const EnrollmentScope&, const InstallScope&) noexcept;

#ifdef PRESSENSE_PRESEND_INERT_FIXTURE
void fixture_presend_leaf_probe(void (*probe)(void*) noexcept) noexcept;
unsigned fixture_presend_marker_attempts() noexcept;
PresendDisposition fixture_reserve_managed(const HeldInstallation&, const HeldInstallation&,
    const Plan&, const EnrollmentScope&, const InstallScope&, std::uint64_t, EnrollmentCurrent, void*,
    bool (*send_attempt)(void*) noexcept) noexcept;
#endif

// Negative or missing proof never sends a terminal response or releases the
// stage. Holds the existing guarded adoption/scope records across egress.
using TerminalRotationProof = bool (*)(void*, const TerminalScope&, TerminalResult,
    const ChildIdentity&, std::uint64_t original_cutoff) noexcept;
// Resume only from a matching durable rotation intent and an independently
// authenticated original ACK. A missing/unknown disposition stays fenced.
bool resume_terminal_rotation(const HeldInstallation&, const HeldInstallation&, OwnerAuthority&,
    const Plan&, const TerminalScope&, TerminalResult, const ChildIdentity&, std::uint64_t original_cutoff,
    std::uint64_t recovery_cutoff, EnrollmentCurrent, TerminalRotationProof, void*) noexcept;

class DurableTerminalWriter {
public:
    static bool emit_rotate(TerminalPipe&, const HeldInstallation& previous, const HeldInstallation& staged,
        const HeldInstallation& recipient, const PROCESS_INFORMATION&, HANDLE job, OwnerAuthority&,
        const Plan&, const TerminalScope&, TerminalResult, std::uint64_t, EnrollmentCurrent, void*) noexcept;
    static bool emit(TerminalPipe&, const HeldInstallation& previous, const HeldInstallation& staged,
        const HeldInstallation& recipient, const PROCESS_INFORMATION&, HANDLE job, OwnerAuthority&,
        const Plan&, const TerminalScope&, TerminalResult, std::uint64_t, EnrollmentCurrent, void*,
        const TerminalRetirement* old_job = nullptr, const TerminalRetirement* candidate_job = nullptr) noexcept;
};
#ifdef PRESSENSE_TERMINAL_INERT_FIXTURE
void fixture_terminal_rotation_probe(void (*probe)(void*, unsigned) noexcept) noexcept;
bool fixture_seed_durable_terminal(const HeldInstallation&, const HeldInstallation&, const Plan&,
    const TerminalScope&, TerminalResult, std::uint64_t) noexcept;
bool fixture_check_durable_terminal(const HeldInstallation&, const HeldInstallation&, OwnerAuthority&,
    const Plan&, const TerminalScope&, TerminalResult, std::uint64_t, EnrollmentCurrent, void*) noexcept;
#endif

// An unnamed per-launch gate. The candidate gets only SYNCHRONIZE on the
// specifically inherited handle; the old owner never hands out SetEvent.
enum class Activation { enabled, refused, fenced, committed_not_enabled };

class ManagedEnableGate {
public:
    static std::optional<ManagedEnableGate> create() noexcept;
    HANDLE child_wait_only() const noexcept { return child_.value; }
#ifdef PRESSENSE_PAIRED_INERT_FIXTURE
    bool fixture_signal(const ReadyObservation& ready, const ReadyScope& scope) noexcept {
        return process_ && ready.same_live_child(process_.value, scope) && SetEvent(event_.value);
    }
#endif
    // This is only called by the factory immediately after creating the
    // suspended exact job member that inherited child_wait_only().
    bool bind_parked(const HeldInstallation&, const PROCESS_INFORMATION&, HANDLE job, DWORD session) noexcept;
    // The authenticated launcher retains its job, profile lease and exact
    // held images through the complete operation. ready is filled only by
    // its factory after the existing Awaiting record has been flushed.
    Activation promote_and_enable(const HeldInstallation& previous, const HeldInstallation& candidate,
        OwnerAuthority&, const Plan&, const std::optional<ReadyObservation>& ready,
        ReadyCurrent current, void* context) noexcept;
    Activation promote_received(const HeldInstallation& previous, const HeldInstallation& candidate,
        OwnerAuthority&, const Plan&, AcceptedInstall&,
        const std::optional<ReadyObservation>& ready, ReadyCurrent current, void* context) noexcept;
    // effect_attempted is diagnostic custody only, never authorization or
    // proof that the native one-use event actually became signalled.
    bool enable_committed(const HeldInstallation& previous, const HeldInstallation& candidate,
        OwnerAuthority&, const Plan&, const ReadyObservation&,
        ReadyCurrent current, void* context, bool* effect_attempted = nullptr) noexcept;
    bool enable_authenticated_first(const HeldInstallation& active,const FirstInstallSubject&,FirstActiveAuthority&,
        const ReadyObservation&,std::uint64_t fresh_startup_cutoff,ReadyCurrent,void*,bool* effect_attempted) noexcept;
private:
    friend class IssuerParkedRole6Desktop;
    // Native Ready from the exact v2 already-running private candidate.
    bool bind_v2_admitted_ready(const HeldInstallation&,const PROCESS_INFORMATION&,HANDLE job,DWORD session,
        const ReadyObservation&,const ReadyScope&) noexcept;
    Handle event_, child_, process_;
    bool consumed_{};
};

}
