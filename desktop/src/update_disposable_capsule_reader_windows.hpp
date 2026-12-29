#pragma once
#include "update_disposable_launcher_entry_windows.hpp"
#include "update_disposable_desktop_offer_wire_windows.hpp"

namespace pressense::bootstrap {

// All observations come from the separately protected local broker—not the
// signed JSON being checked. Spans and handles are borrowed for synchronous capture;
// callers must not mutate concurrently during capture.
struct NativeDisposableObservations {
    disposable_ingress::Scope scope;
    DisposableWriterBinding writer;
    std::array<unsigned char,20> source{}, tree{}, workflow{};
    Digest launcher{}, approval_artifact{}, kickoff_witness{};
    std::uint64_t workflow_run{}, kickoff_run{}, approval_environment{};
    HANDLE root{}, previous{}, candidate{}, profile{}, installed_root{}, installed_profile{};
    HANDLE launcher_image{}, catalog{};
};

// Independent protected run observer supplies these expected fields;
// they are not parsed from the signed grant under review.
struct ObservedDisposableApproval final {
    Digest request_digest{}, approval_artifact{}, kickoff_witness{};
    std::array<unsigned char,20> source{},tree{},workflow{};
    std::uint64_t workflow_run{},kickoff_run{},environment{};
};
std::optional<Digest> digest_disposable_preapproval(std::string_view) noexcept;

// Serializes only fresh native observations and exact pre-approved artifact
// identity. The template is neither hosted approval nor signed material.
std::optional<std::string> encode_disposable_preapproval_template(
    const NativeDisposableObservations&,const Digest& approval_artifact,
    std::uint64_t approval_environment,std::int64_t issued,std::int64_t expires) noexcept;

class ProvisionedDisposableCapsuleReader final {
public:
    std::optional<ApprovedDisposableCapsule> verify_once(const NativeDisposableObservations&,
        std::shared_ptr<const HeldInstallation> issuer_tools,HANDLE held_verifier,HANDLE actual_issuer,ChildIdentity exact_issuer,
        std::span<const unsigned char> grant,std::span<const unsigned char> bundle,
        EnrollmentCurrent current,std::shared_ptr<void> protection) noexcept;
private:
    bool used_{};
};

// Standalone issuer only. Inputs are kept by its local protected controller;
// the consumer never relays a raw ApprovedDisposableCapsule. This endpoint
// is spent even if verification, transport, or retirement is uncertain.
class DisposableIssuerWriterEndpoint final {
public:
    bool issue_once(Handle pipe,Handle& exclusive_writer,HANDLE issuer,ChildIdentity exact_issuer,
        HANDLE parked_launcher,HANDLE parked_desktop,HANDLE desktop_job,const HeldInstallation& launcher_slot,
        const HeldInstallation& desktop_slot,disposable_desktop::OfferScope,
        const NativeDisposableObservations&,std::shared_ptr<const HeldInstallation> issuer_tools,HANDLE verifier,
        std::span<const unsigned char> grant,std::span<const unsigned char> bundle,
        EnrollmentCurrent,std::shared_ptr<void>) noexcept;
private:
    ProvisionedDisposableCapsuleReader verifier_;
    bool used_{};
};
}
