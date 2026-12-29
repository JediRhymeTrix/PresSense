#pragma once
#include "update_disposable_desktop_offer_wire_windows.hpp"
#include <memory>

namespace pressense::bootstrap {
struct Role6DesktopAdmissionExpected final {
    disposable_desktop::OfferScope offer;
    disposable_ingress::Scope signed_scope;
    ChildIdentity issuer;
    std::int64_t utc_expiry{};
    Digest launcher_digest{};
    std::array<unsigned char,20> source{},tree{},workflow{};
};
using Role6DesktopProofFrame=std::array<unsigned char,685>;
std::optional<Role6DesktopProofFrame> encode_role6_desktop_proof(
    const Role6DesktopAdmissionExpected&) noexcept;

// Independently retained and narrowed by the privileged startup broker. Not
// reconstructed from inherited/serialized handle numbers in R6DP or DDO1.
struct Role6DesktopAdmissionPins final {
    std::shared_ptr<const HeldInstallation> issuer_tools,previous,staged;
    Handle verifier,physical_issuer,logical_launcher,logical_job,own_job;
    Handle scratch,profile,excluded_root,excluded_profile,grant,bundle,catalog;
    EnrollmentCurrent current{};
    std::shared_ptr<void> lease;
};

class VerifiedRole6DesktopAdmission final {
public:
    static std::optional<VerifiedRole6DesktopAdmission> consume_once(
        Handle proof,const Role6DesktopAdmissionExpected&,std::shared_ptr<const Role6DesktopAdmissionPins>) noexcept;
    VerifiedRole6DesktopAdmission(VerifiedRole6DesktopAdmission&&) noexcept=default;
    VerifiedRole6DesktopAdmission(const VerifiedRole6DesktopAdmission&)=delete;
    bool still_current() const noexcept;
    const auto& expected() const noexcept {return expected_;}
    const auto& pins() const noexcept {return pins_;}

private:
    VerifiedRole6DesktopAdmission(Role6DesktopAdmissionExpected expected,
        std::shared_ptr<const Role6DesktopAdmissionPins> pins) noexcept:expected_(expected),pins_(std::move(pins)){}
    Role6DesktopAdmissionExpected expected_;
    std::shared_ptr<const Role6DesktopAdmissionPins> pins_;
};

// This sealed native value owns the writer alias paired to the verified
// admission. No unchecked caller can combine a proof with another writer.
class AdmittedRole6DesktopStartup final {
public:
    AdmittedRole6DesktopStartup(AdmittedRole6DesktopStartup&&) noexcept=default;
    AdmittedRole6DesktopStartup(const AdmittedRole6DesktopStartup&)=delete;
    const VerifiedRole6DesktopAdmission& admission() const noexcept {return admission_;}
    HANDLE writer() const noexcept {return held_writer_.value;}
    void release_writer() noexcept {held_writer_=Handle{};}

private:
    friend std::optional<AdmittedRole6DesktopStartup> take_role6_desktop_startup_once(
        const Role6DesktopAdmissionExpected&,std::shared_ptr<const Role6DesktopAdmissionPins>) noexcept;
    AdmittedRole6DesktopStartup(VerifiedRole6DesktopAdmission admission,Handle writer) noexcept
        :admission_(std::move(admission)),held_writer_(std::move(writer)){}
    friend std::optional<AdmittedRole6DesktopStartup>
        acquire_independently_verified_role6_v2_desktop_startup_once() noexcept;
    VerifiedRole6DesktopAdmission admission_;
    Handle held_reviewed_v2_policy_asset_;
    Handle held_writer_;
};
// First bounded frame on independently rooted private Enrollment stdin.
// R6L1 values are two one-use locators, never approval or file/site scope.
std::optional<AdmittedRole6DesktopStartup> take_role6_desktop_startup_once(
    const Role6DesktopAdmissionExpected&,std::shared_ptr<const Role6DesktopAdmissionPins>) noexcept;
// Called only by the protected native pre-main supplier. True retirement is
// the existing private prior termination code. Rejection never falls back.
std::uint32_t run_role6_admitted_prior_before_main_once(AdmittedRole6DesktopStartup) noexcept;
std::uint32_t run_role6_admitted_candidate_before_main_once(AdmittedRole6DesktopStartup) noexcept;
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_DESKTOP_PREMAIN)
// Only the independently linked protected provider implements this. It must
// remeasure the exact local holds under verified original v2 authority and
// derive expected facts apart from R6L1/R6DP/DDO1. Those frames are correlation
// only. No in-tree fallback implementation or default build registration.
std::optional<AdmittedRole6DesktopStartup>
    acquire_independently_verified_role6_v2_desktop_startup_once() noexcept;
#endif
// Only the typed candidate route can report Ready or observe durable Enable.
std::uint32_t run_role6_private_candidate_entry_once(const Role6DesktopAdmissionExpected&,
    std::shared_ptr<const Role6DesktopAdmissionPins>) noexcept;
std::uint32_t run_role6_private_prior_entry_once(const Role6DesktopAdmissionExpected&,
    std::shared_ptr<const Role6DesktopAdmissionPins>) noexcept;
}
