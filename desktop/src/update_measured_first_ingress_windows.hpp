#pragma once
#include "update_canonical_alpha_decoder_windows.hpp"
#include "update_launcher_ingress_windows.hpp"
#include <utility>

namespace pressense::bootstrap {
class MeasuredFirstVerifier {
public:
    MeasuredFirstVerifier(MeasuredFirstVerifier&&) noexcept=default;
    MeasuredFirstVerifier(const MeasuredFirstVerifier&)=delete;
    static std::optional<MeasuredFirstVerifier> park(const HeldInstallation& issuer_tools,
        const HeldInstallation& native_target,std::uint64_t cutoff,EnrollmentCurrent,void*) noexcept;
    HANDLE borrowed_input() const noexcept { return run_.borrowed_input(); }
    void close_input() noexcept { run_.close_input(); }
    bool resume_once(EnrollmentCurrent,void*) noexcept;
private:
    friend bool publish_measured_first_launcher(struct MeasuredFirstInputs&&,EnrollmentCurrent,
        FirstEnrollmentContinue,std::shared_ptr<void>) noexcept;
    MeasuredFirstVerifier(Handle&& image,AlphaVerifierRun&& run,std::uint64_t cutoff) noexcept
        : image_(std::move(image)),run_(std::move(run)),cutoff_(cutoff) {}
    Handle image_;
    AlphaVerifierRun run_;
    std::uint64_t cutoff_{};
};

// Private native commissioning boundary. Only a verifier minted from a
// measured held image before CreateProcess can supply the supervised I/O.
struct MeasuredFirstInputs {
    HeldInstallation issuer_tools, first_launcher;
    ChildIdentity expected_issuer;
    VerifiedIssuerProfile expected_profile;
    std::string exact_response_prefix;
    MeasuredFirstVerifier verifier;
};

// Required before preparing the verifier process. Independently provisioned
// source/build pins only; an archive/stream cannot provision its own verifier.
bool measured_first_images_commissioned(const HeldInstallation& issuer_tools, HANDLE verifier_image) noexcept;

// Read-only held-image eligibility for a separately authorized disposable ceremony.
// It cannot mint production admission or accept even an inert fixture by itself.
bool measured_disposable_first_images(const HeldInstallation& disposable_tools, HANDLE held_verifier_image) noexcept;
bool measured_role6_issuer_readiness_tools(const HeldInstallation&,HANDLE) noexcept;

// Claims at most one publication in an actual inherited first-launcher
// process. The existing protected ingress later consumes the bootstrap ACK
// protocol; this function never grants rights through argv, env or a file.
bool publish_measured_first_launcher(MeasuredFirstInputs&&, EnrollmentCurrent,
    FirstEnrollmentContinue, std::shared_ptr<void>) noexcept;
}
