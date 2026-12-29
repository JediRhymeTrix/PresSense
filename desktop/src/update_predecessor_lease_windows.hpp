#pragma once
#include "update_disposable_launcher_entry_windows.hpp"
#include <atomic>

namespace pressense::bootstrap {
class VerifiedPredecessorPermit;
// Separate predecessor-only admission. No candidate, installer, publication,
// role-6 capsule, or writable handle is represented here.
struct PredecessorScope final {
    Digest nonce{},baseline_image{},scratch_profile_digest{};
    FILE_ID_INFO scratch{},profile{},excluded_root{},excluded_profile{};
    ChildIdentity issuer{},desktop{};
    std::uint64_t cutoff{},logon{},request_alias{},ack_alias{},ready_alias{},prd_alias{};
};

class PredecessorLease final {
public:
    PredecessorLease(PredecessorLease&& other) noexcept :
        profile_(std::move(other.profile_)),root_(std::move(other.root_)),issuer_(std::move(other.issuer_)),
        job_(std::move(other.job_)),excluded_root_(std::move(other.excluded_root_)),
        excluded_profile_(std::move(other.excluded_profile_)),scope_(std::exchange(other.scope_,{})),
        serving_(std::exchange(other.serving_,true)),protected_current_(other.protected_current_),
        protected_scope_(std::move(other.protected_scope_)) {}
    PredecessorLease(const PredecessorLease&)=delete;
    bool current() const noexcept;
    bool restrict_to_protected_scope(EnrollmentCurrent,std::shared_ptr<void>) noexcept;
    // Isolated pre-main only. Divests the exclusive scratch lock before the
    // inherited native ACK. Must not return to the ordinary Desktop loop.
    bool serve_quit_once(HANDLE inherited_request,HANDLE inherited_ack,HANDLE inherited_ready) noexcept;
private:
    friend class PredecessorChannel;
    PredecessorLease(Handle profile,Handle root,Handle issuer,Handle job,Handle excluded_root,
        Handle excluded_profile,PredecessorScope scope) noexcept :
        profile_(std::move(profile)),root_(std::move(root)),issuer_(std::move(issuer)),job_(std::move(job)),
        excluded_root_(std::move(excluded_root)),excluded_profile_(std::move(excluded_profile)),scope_(scope) {}
    Handle profile_,root_,issuer_,job_,excluded_root_,excluded_profile_;
    PredecessorScope scope_{};
    bool serving_{};
    EnrollmentCurrent protected_current_{};
    std::shared_ptr<void> protected_scope_;
};

bool verify_predecessor_scratch_binding(HANDLE scratch,HANDLE profile,
    HANDLE excluded_root,HANDLE excluded_profile,const PredecessorScope&) noexcept;

// Internal clean-runner share-denying lock, never a user profile writer.
Handle hold_predecessor_scratch_writer(HANDLE scratch,HANDLE profile,
    HANDLE excluded_root,HANDLE excluded_profile,const PredecessorScope&) noexcept;

// Same unnamed singleton Job object established before issuer or controller
// startup. The query alias is only for the issuer's explicit inheritance list;
// its owner closes the parent's copy immediately after authenticated birth.
struct PredecessorJobBirth final {
    Handle controller_job,issuer_query_alias;
    static std::optional<PredecessorJobBirth> prepare() noexcept;
};

// Both sides require independently expected scope from the reviewed isolated
// runner. The process down the pipe is never authorized by frame contents.
class PredecessorChannel final {
public:
    bool send_once(Handle pipe,const HeldInstallation& measured_issuer,HANDLE verifier,HANDLE issuer,
        const HeldInstallation& baseline,HANDLE parked_child,HANDLE exact_job,
        HANDLE scratch,HANDLE profile,const HeldDisposableBaselineExclusions&,const PredecessorScope&) noexcept;
    bool confirm_independently_parked_once(Handle confirmation,Handle prd,Handle controller_receipt,
        const HeldInstallation& measured_issuer,HANDLE verifier,HANDLE issuer,
        const HeldInstallation& baseline,HANDLE parked_child,HANDLE exact_job,
        HANDLE scratch,HANDLE profile,const HeldDisposableBaselineExclusions&,const PredecessorScope&) noexcept;
    // Only the separately measured issuer consumes this admission. The
    // parked identity is correlated with an independently retained original
    // scope, not accepted as authorization from the Controller's request.
    bool confirm_held_job_once(Handle confirmation,Handle prd,Handle controller_receipt,
        const HeldInstallation& measured_issuer,HANDLE verifier,const HeldInstallation& baseline,
        Handle issuer_query_job,HANDLE scratch,HANDLE profile,const HeldDisposableBaselineExclusions&,
        const PredecessorScope& expected) noexcept;
    // Issuer-only entry after independently resolving its immutable setup
    // and original lease. Startup slots: stdin=private Supervisor request,
    // stdout=query-only exact singleton Job, stderr=Supervisor query/sync.
    // No argument, environment or public stdout participates.
    bool confirm_inherited_once(const HeldInstallation& supervisor_image,ChildIdentity supervisor_birth,
        HANDLE immutable_setup,Digest independently_approved_setup,Digest independently_approved_supervisor,const HeldInstallation& issuer_tools,
        HANDLE verifier,const HeldInstallation& baseline,HANDLE scratch,HANDLE profile,
        const HeldDisposableBaselineExclusions&,const PredecessorScope& independently_expected,
        EnrollmentCurrent,std::shared_ptr<void> original_scope) noexcept;
    std::optional<PredecessorLease> receive_once(Handle pipe,const HeldInstallation& measured_issuer,
        HANDLE verifier,HANDLE issuer,const HeldInstallation& baseline,HANDLE self,HANDLE exact_job,
        Handle scratch,Handle profile,const HeldDisposableBaselineExclusions&,const PredecessorScope&) noexcept;
private:
    std::atomic_flag spent_{},held_job_attempted_{};
};

// Generated only from the retained reservation; peer IDs are checked
// against held images, not endpoint names. Clients use read-only rights.
using PredecessorIssuerPipes=std::array<Handle,4>; // PBC, PRD, PIR1, distinct PIR0 request
std::optional<PredecessorIssuerPipes> create_issuer_predecessor_pipes_once(
    const HeldInstallation& supervisor,HANDLE measured_supervisor,ChildIdentity supervisor_birth,
    const Digest& approved_supervisor,const Digest& original_nonce,std::uint64_t original_cutoff) noexcept;
std::optional<PredecessorIssuerPipes> open_issuer_predecessor_pipes_once(
    const HeldInstallation& issuer,HANDLE measured_issuer,ChildIdentity issuer_birth,
    const Digest& verified_issuer_image,const Digest& original_nonce,std::uint64_t original_cutoff) noexcept;

// Owns fixed setup facts; issuer allocates its local endpoints only after PIS0. The
// approved setup digest is selected by independent commissioning policy,
// never read out of the same supplied file or obtained from PIR0.
struct HeldPredecessorIssuerSetup final {
    Handle immutable_setup,verifier,scratch,profile;
    Digest independently_approved_setup,independently_approved_supervisor;
    std::shared_ptr<const HeldInstallation> supervisor,issuer,baseline;
    ChildIdentity supervisor_birth;
    HeldDisposableBaselineExclusions exclusions;
    PredecessorScope fixed_scope;
    EnrollmentCurrent live{};
    std::shared_ptr<void> protection;
};
bool serve_held_predecessor_issuer_once(HeldPredecessorIssuerSetup&&) noexcept;

// Link-only ingress from the separately reviewed runner authority. These
// are independently expected scope + actual held read-only objects, not
// decoded claims from the PRD channel. No normal PE links a supplier.
struct ProtectedPredecessorBirth final {
    std::shared_ptr<const HeldInstallation> issuer_tools,baseline;
    Handle verifier,scratch,profile;
    HeldDisposableBaselineExclusions exclusions;
    PredecessorScope expected;
    EnrollmentCurrent protected_current{};
    std::shared_ptr<void> protected_scope;
};
enum class PredecessorBirthResult { ordinary, denied, retired };
using SupplyPredecessorBirth=std::optional<ProtectedPredecessorBirth>(*)(HANDLE issuer,
    HANDLE job,ChildIdentity self) noexcept;
PredecessorBirthResult consume_predecessor_native_birth(SupplyPredecessorBirth) noexcept;
using SupplyIndependentPredecessorBirth=std::optional<ProtectedPredecessorBirth>(*)(HANDLE issuer,
    HANDLE job,ChildIdentity self,Handle independently_located_setup_reader,
    HANDLE independently_measured_controller,Handle desktop_policy_locator) noexcept;
PredecessorBirthResult consume_independent_predecessor_birth(SupplyIndependentPredecessorBirth) noexcept;

// Exact inherited child capabilities commissioned before independent park.
struct IndependentPredecessorStreams final {
    Handle custody,job_query,issuer,quit,ack,ready,prd,setup_reader;
};
class ReadOnlyPredecessorView final {
public:
    ReadOnlyPredecessorView(ReadOnlyPredecessorView&&) noexcept=default;
    ReadOnlyPredecessorView(const ReadOnlyPredecessorView&)=delete;
private:
    friend class IndependentPredecessorController;
    friend class BoundControllerObservation;
    friend class PredecessorIssuerRequest;
    friend class ParkedPredecessorIssuer;
    friend class HeldControllerRetirement;
    ReadOnlyPredecessorView() noexcept=default;
    Handle process,job;
    PredecessorScope scope{};
};
// The protected Supervisor consumes a measured controller view, never
// caller-provided wire bytes. The request client is retained from exact issuer
// startup and closes on every return; false after writing is uncertain.
class PredecessorIssuerRequest final {
public:
    bool deliver_once(Handle issuer_request_client,ReadOnlyPredecessorView,
        HANDLE held_exact_issuer,std::uint64_t original_cutoff,EnrollmentCurrent,
        std::shared_ptr<void> held_reservation) noexcept;
private:
    std::atomic_flag spent_{};
};
// Dedicated build-only runner owns full-process and thread rights. Its
// measured issuer receives separately duplicated read-only observations,
// never this controller or permission to resume, terminate, or enroll.
class IndependentPredecessorController final {
public:
    bool park_once(std::shared_ptr<const HeldInstallation> baseline,
        std::shared_ptr<const HeldInstallation> issuer_tools,Handle verifier,
        Handle exact_issuer,Handle exact_job,IndependentPredecessorStreams,PriorQuitChannel,Handle exact_ready_wait,
        Handle scratch,Handle profile,HeldDisposableBaselineExclusions,
        VerifiedPredecessorPermit&& independently_verified,EnrollmentCurrent,
        std::shared_ptr<void> reservation_protection) noexcept;
    std::optional<ReadOnlyPredecessorView> observe_once() noexcept;
    bool publish_birth_once() noexcept;
    // The exact issuer sends a distinct bounded receipt to the controller
    // only after matching PBC and PRD. No raw caller bool can resume a child.
    bool resume_and_retire_once(Handle issuer_receipt) noexcept;
private:
    friend class BoundControllerObservation;
    std::atomic_flag touched_{},observed_{},published_{},resumed_{};
    std::shared_ptr<const HeldInstallation> baseline_,issuer_tools_;
    std::shared_ptr<void> protection_;
    EnrollmentCurrent current_{};
    std::optional<HeldDisposableBaselineExclusions> exclusions_;
    std::optional<PriorQuitChannel> quit_;
    Handle verifier_,issuer_,scratch_,profile_,process_,thread_,job_,birth_writer_,ready_wait_;
    PredecessorScope scope_{};
    std::uint64_t custody_alias_{},issuer_alias_{},setup_alias_{},permit_original_cutoff_{};
    std::int64_t permit_expiry_utc_{};
    bool parked_{},birth_sent_{};
};

// Private build-only supervisor. If startup or retirement becomes uncertain,
// the object retains the exact process and Job for the supervising caller.
class CleanRunnerPredecessor final {
public:
    bool launch_quit_once(const HeldInstallation& measured_issuer,HANDLE verifier,
        const HeldInstallation& baseline,Handle scratch,Handle profile,
        const HeldDisposableBaselineExclusions&,PredecessorScope prepared) noexcept;
private:
    std::atomic_flag spent_{};
    Handle scratch_,profile_,process_,job_;
};
}
