#pragma once
#include "update_disposable_capsule_reader_windows.hpp"
#include <memory>

namespace pressense::bootstrap {
class AlphaVerifierRun;
class Role6OriginalObserverChannel;
inline constexpr std::uint64_t role6_v2_environment=32415283730ull;

// Public observation values are independently held by the original protected
// owner, never manufactured from grant/receipt bytes by this method.
struct Role6V2VerifierExpectation final {
    std::array<unsigned char,20> source{},tree{},signer_commit{};
    Digest approval_leaf{},owner_witness{},verifier_image{};
    std::uint64_t repository{},workflow{},run{},kickoff_workflow{},kickoff_run{},environment{};
    std::uint64_t original_cutoff{},effective_cutoff{};
    std::int64_t issued{},expires{};
    bool operator==(const Role6V2VerifierExpectation&) const noexcept=default;
};
struct Role6V2OriginalPins;

#if defined(PRESSENSE_PRIVATE_ROLE6_V2_MEASURED_LAUNCHER)
// Dedicated host supplies these as independently commissioned post-link
// pins, not from the Collector, executable, argv, environment or proof.
// No stock definition: a guarded link without the real provider fails.
struct Role6V2VerifierPostLinkPins final {
    Digest image{};
    std::array<unsigned char,20> signer_commit{};
};
const Role6V2VerifierPostLinkPins* commissioned_role6_v2_verifier_pins() noexcept;
#endif

// The measured Collector proved the original read-only observation custody
// and returned exactly the expected public envelope. This is not a signature
// proof. It only permits the existing pinned local verifier to check it.
class Role6V2ObservedMaterial final {
public:
    Role6V2ObservedMaterial(Role6V2ObservedMaterial&&) noexcept;
    Role6V2ObservedMaterial(const Role6V2ObservedMaterial&)=delete;
private:
    friend class Role6OriginalObserverChannel;
    friend class Role6V2BlindedCommitment;
    Role6V2ObservedMaterial() noexcept=default;
    Role6V2VerifierExpectation expected_{};
    Digest commitment_{};
    std::vector<unsigned char> grant_,bundle_;
    bool unused_{};
};
class Role6V2LocalReceipt final {
public:
    Role6V2LocalReceipt(Role6V2LocalReceipt&&) noexcept;
    Role6V2LocalReceipt(const Role6V2LocalReceipt&)=delete;
private:
    friend class Role6V2BlindedCommitment;
    Role6V2LocalReceipt(Digest grant,Digest bundle,Digest commitment,Role6V2VerifierExpectation expected,
        std::int64_t utc_floor,std::uint64_t tick_floor) noexcept:
        grant_(grant),bundle_(bundle),commitment_(commitment),expected_(expected),utc_floor_(utc_floor),
        tick_floor_(tick_floor),unused_(true){}
    Digest grant_{},bundle_{},commitment_{};
    Role6V2VerifierExpectation expected_{};
    std::int64_t utc_floor_{};
    std::uint64_t tick_floor_{};
    bool unused_{};
};

// Private native validation input; not a wire format. All are independently
// held for the one original reservation, never obtained from its hosted proof.
struct Role6V2OriginalPins final {
    const NativeDisposableObservations& measured;
    const HeldInstallation& previous;
    const HeldInstallation& candidate;
    HANDLE logical_launcher{},logical_launcher_job{};
    std::uint64_t original_cutoff{};
    EnrollmentCurrent current{};
    const std::shared_ptr<void>& original;
};

// This is a blinded correlation value, not signed evidence or transaction
// authority. No methods serialize a private leaf or export the local salt.
struct Role6V2ConsumedClock final {
    std::uint64_t effective_cutoff{},tick_floor{};
    std::int64_t utc_floor{};
};
// A private only input from the separate approved frozen-build record.
// The independent pin must come from commissioning, never the held bytes or
// a hosted signer response. No product fields appear in the hosted envelope.
class Role6V2FrozenProduct final {
public:
    static std::shared_ptr<const Role6V2FrozenProduct> pin(
        HANDLE protected_record, const Digest& independently_approved_record,
        HANDLE managed_package_manifest,HANDLE catalog,const HeldInstallation& candidate,
        std::uint64_t original_cutoff,EnrollmentCurrent,std::shared_ptr<void> original) noexcept;
    Role6V2FrozenProduct(const Role6V2FrozenProduct&)=delete;
    bool matches_stage(const HeldInstallation& candidate,HANDLE catalog,const Digest& approved_release,
        std::uint64_t original_cutoff,EnrollmentCurrent,const std::shared_ptr<void>& original) const noexcept;
    const Digest& binding() const noexcept {return protected_record_pin_;}
private:
    Role6V2FrozenProduct()=default;
    Handle record_,package_manifest_,catalog_;
    std::array<unsigned char,20> source_{},tree_{};
    Digest protected_record_pin_{},package_pin_{},catalog_pin_{},release_pin_{};
    FILE_ID_INFO candidate_id_{};
    Inventory inventory_{};
    std::uint64_t cutoff_{};
    EnrollmentCurrent current_{};
    std::shared_ptr<void> original_;
};


class Role6V2BlindedCommitment final {
public:
    static std::unique_ptr<Role6V2BlindedCommitment> mint(
        const Role6V2OriginalPins&,std::shared_ptr<const Role6V2FrozenProduct>) noexcept;
    ~Role6V2BlindedCommitment() noexcept;
    Role6V2BlindedCommitment(const Role6V2BlindedCommitment&)=delete;
    Role6V2BlindedCommitment& operator=(const Role6V2BlindedCommitment&)=delete;
    const Digest& opaque() const noexcept {return digest_;}
    bool matches_original(const Role6V2OriginalPins&,const Digest& claimed) const noexcept;
    // The private path parks the exact linked role-9 image only after
    // checking the original measured scope and the sealed Collector proof.
    // No request bytes or local salt are exposed to its caller.
    std::optional<Role6V2LocalReceipt> exchange_checked_evidence_once(
        const Role6V2OriginalPins&,Role6V2ObservedMaterial&&,const HeldInstallation& measured_issuer,
        HANDLE exact_issuer,ChildIdentity issuer_birth,HANDLE exact_verifier) noexcept;
    // One native consumer may rebind the verifier receipt to the same exact
    // measured commitment before entering a separately authorized operation.
    // A successful check is evidence only, never a writer or spawn capability.
    std::optional<Role6V2ConsumedClock> consume_checked_evidence_once(Role6V2LocalReceipt&&,const Role6V2OriginalPins&,
        const Role6V2VerifierExpectation& independently_expected,const Digest& independently_held_grant,
        const Digest& independently_held_bundle) noexcept;

private:
    friend class Role6OriginalObserverChannel;
    std::optional<std::string> rebuild_public_expectation(
        const Role6V2OriginalPins&,const Role6V2VerifierExpectation&) const noexcept;
    Role6V2BlindedCommitment() noexcept=default;
    Digest salt_{},digest_{};
    std::shared_ptr<const Role6V2FrozenProduct> product_;
    std::uint64_t cutoff_{};
    bool evidence_attempted_{};
    EnrollmentCurrent current_{};
    std::shared_ptr<void> original_;
};

}
