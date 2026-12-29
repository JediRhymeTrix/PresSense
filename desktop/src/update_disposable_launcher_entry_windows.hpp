#pragma once
#include "update_disposable_issuer_peer_windows.hpp"

namespace pressense::bootstrap {
class ProvisionedDisposableCapsuleReader;
class DisposableCandidateActivation;
inline std::int64_t disposable_utc_now() noexcept {
    FILETIME ft{};
    GetSystemTimePreciseAsFileTime(&ft);
    constexpr std::uint64_t epoch=116444736000000000ULL;
    const auto ticks=(std::uint64_t{ft.dwHighDateTime}<<32)|ft.dwLowDateTime;
    return ticks>=epoch ? static_cast<std::int64_t>((ticks-epoch)/10000000ULL) : 0;
}

enum class DisposableLaunchExit { denied, fenced, private_transaction_completed, private_precommit_reverted };

// Exact NTFS identities supplied only through the independently verified
// signed capsule. The provisioner positively establishes fresh disposable
// ownership separate from the installed application before issuing them.
struct DisposableWriterBinding {
    FILE_ID_INFO scratch_root{}, previous{}, candidate{}, profile_record{};
    FILE_ID_INFO installed_root{}, installed_profile_record{};
    Plan plan{};
};

// This is the protected clean-runner baseline already staged and approved
// separately from the candidate: both IDs and digest are out of band.
class HeldDisposableBaselineExclusions final {
public:
    HeldDisposableBaselineExclusions(HeldDisposableBaselineExclusions&&) noexcept=default;
    HeldDisposableBaselineExclusions(const HeldDisposableBaselineExclusions&)=delete;
    static std::optional<HeldDisposableBaselineExclusions> open_reviewed(
        const HeldInstallation& verified_baseline,const std::wstring& approved_root,const std::wstring& approved_profile,
        const FILE_ID_INFO& root,const FILE_ID_INFO& profile,const Digest& profile_digest) noexcept;
    HANDLE root() const noexcept { return root_.value; }
    HANDLE profile() const noexcept { return profile_.value; }
private:
    HeldDisposableBaselineExclusions(Handle root,Handle profile,Handle parent) noexcept :
        root_(std::move(root)),profile_(std::move(profile)),parent_(std::move(parent)) {}
    Handle root_,profile_,parent_;
};

// Observational only, not capsule/owner authority. Caller retains every
// original handle; the capsule reader and writer independently recheck them.
std::optional<DisposableWriterBinding> observe_disposable_writer_binding(
    HANDLE scratch_root,HANDLE previous,HANDLE candidate,HANDLE profile,
    HANDLE installed_root,HANDLE installed_profile,const Plan&) noexcept;
// Only the independently installed capsule reader can create this proof.
// There is deliberately no factory from a path, bytes, digest or boolean.
class ApprovedDisposableCapsule final {
public:
    ApprovedDisposableCapsule(ApprovedDisposableCapsule&& other) noexcept
        : scope_(std::exchange(other.scope_, {})), original_(std::exchange(other.original_, 0)), binding_(other.binding_),
          expiry_(std::exchange(other.expiry_,0)), effective_(std::exchange(other.effective_,0)), material_(other.material_), launcher_(other.launcher_) {}
    ApprovedDisposableCapsule(const ApprovedDisposableCapsule&) = delete;
    ApprovedDisposableCapsule& operator=(ApprovedDisposableCapsule&&) = delete;
    const disposable_ingress::Scope& scope() const noexcept { return scope_; }
    std::uint64_t original_cutoff() const noexcept { return original_; }
    std::uint64_t effective_cutoff() const noexcept { return effective_; }
    const DisposableWriterBinding& binding() const noexcept { return binding_; }
    const std::array<Digest,2>& signed_material_digests() const noexcept { return material_; }
    std::int64_t utc_expiry() const noexcept { return expiry_; }
    const Digest& launcher_digest() const noexcept { return launcher_; }
    bool still_current() const noexcept {
        const auto now=disposable_utc_now();
        return original_ && effective_ && now>0 && now<expiry_ && GetTickCount64()<effective_;
    }
private:
    friend class ProvisionedDisposableCapsuleReader;
class DisposableCandidateActivation;
    explicit ApprovedDisposableCapsule(disposable_ingress::Scope scope, DisposableWriterBinding binding,
        std::int64_t expiry, std::uint64_t effective,std::array<Digest,2> material,Digest launcher) noexcept
        : scope_(scope), original_(scope.original_cutoff), binding_(binding), expiry_(expiry), effective_(effective), material_(material), launcher_(launcher) {}
    disposable_ingress::Scope scope_{};
    std::uint64_t original_{};
    DisposableWriterBinding binding_{};
    std::int64_t expiry_{};
    std::uint64_t effective_{};
    std::array<Digest,2> material_{};
    Digest launcher_{};
};

// This callback belongs to the protected disposable writer, not the
// installed profile or real enrollment coordinator. It must retain its
// exact native transaction/job/profile leases across every irreversible step.
class ProtectedDisposableWriter {
public:
    virtual ~ProtectedDisposableWriter() = default;
    virtual bool current_exact(const disposable_ingress::Scope&, HANDLE held_profile_record) noexcept = 0;
    virtual DisposableLaunchExit run_once(const ApprovedDisposableCapsule&,const disposable_ingress::Scope&, HANDLE held_profile_record,
        EnrollmentCurrent current, void* retained_cutoff_scope) noexcept = 0;
};

// The separately commissioned scratch owner capability is distinct from an
// installed OwnerAuthority. There is no conversion or fallback to production.
class DisposableOwnerAuthority : public OwnerAuthority {
public:
    virtual bool exact_disposable_lease(const DisposableWriterBinding&, HANDLE held_isolated_root,
        HANDLE held_profile_record) noexcept = 0;
};

// Uses the existing native transactional journal and accepts no target path.
// The trusted provisioner supplies the retained isolation lease and its real
// per-effect OwnerAuthority; the broker arranges separate witnessed rollback.
std::unique_ptr<ProtectedDisposableWriter> make_disposable_transaction_writer(
    const ApprovedDisposableCapsule&, Handle held_isolated_root, HeldInstallation previous,
    HeldInstallation candidate, Handle installed_root_exclusion, Handle installed_profile_exclusion,
    std::unique_ptr<DisposableOwnerAuthority>,std::shared_ptr<DisposableCandidateActivation>) noexcept;

// Private associated launcher entry, not exposed through argv, environment,
// public dispatch, or normal startup. The default build has no capsule issuer.
DisposableLaunchExit run_protected_disposable_launcher_once(
    std::optional<ApprovedDisposableCapsule>, std::optional<ProtectedDisposablePeer>,
    Handle held_profile_record, std::unique_ptr<ProtectedDisposableWriter>,
    std::uint64_t wrapper_cap, EnrollmentCurrent broker_current,
    std::shared_ptr<void> protection) noexcept;
}
