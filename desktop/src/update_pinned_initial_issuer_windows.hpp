#pragma once
#include "update_initial_issuer_windows.hpp"
namespace pressense::bootstrap {
// Populated only by the protected supervised Alpha verifier/receipt reader.
// TTL is the authenticated statement's Unix UTC expiry, not a local deadline.
struct VerifiedIssuerProfile {
    FirstInstallSubject subject{};
    std::array<unsigned char, 20> issuer_workflow{};
    Digest statement_digest{}, core_inventory_digest{}, consent_nonce{};
    std::int64_t signed_at{}, expires_at{};
};
// Trust is injected by the protected host, never from the candidate.
// Issuer and verifier each refer to their actual captured process handle.
class SupervisedAlphaRole {
public:
    virtual ~SupervisedAlphaRole() = default;
    virtual std::optional<VerifiedIssuerProfile> verify(HANDLE issuer, HANDLE held_verifier,
        const Digest& challenge, std::uint64_t cutoff) noexcept = 0;
};
class PinnedInitialIssuerProvider final : public InitialIssuerTrust {
public:
    PinnedInitialIssuerProvider(HeldInstallation&& independently_enrolled_tools,
        Handle&& independently_held_verifier, const ChildIdentity& expected_issuer, const ChildIdentity& launcher,
        const std::array<unsigned char,20>& issuer_workflow, const Digest& consent_nonce,
        SupervisedAlphaRole& verifier) noexcept;
    std::int64_t authenticate(HANDLE, const HeldInstallation&, const FirstInstallSubject&,
        std::uint64_t cutoff) noexcept override;
private:
    HeldInstallation tools_;
    Handle verifier_image_;
    ChildIdentity issuer_{}, launcher_{};
    std::array<unsigned char,20> workflow_{};
    Digest nonce_{};
    SupervisedAlphaRole& verifier_;
    bool attempted_{};
};
}
