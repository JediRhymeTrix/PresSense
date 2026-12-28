#pragma once
#include "update_exact_alpha_reader_windows.hpp"
namespace pressense::bootstrap {
// The protected provider supplies the complete canonical response prefix from
// independently authenticated release/inventory/workflow metadata, with the
// signed_at key next. Nothing from the verifier pipe initializes this scope.
class CanonicalAlphaDecoder final : public AlphaVerifiedDecoder {
public:
    CanonicalAlphaDecoder(std::string exact_prefix, VerifiedIssuerProfile independent,
        std::uint64_t cutoff) noexcept;
    std::optional<VerifiedIssuerProfile> decode_verified(
        std::span<const unsigned char>, const Digest&) noexcept override;
private:
    std::string prefix_;
    VerifiedIssuerProfile expected_{};
    std::uint64_t cutoff_{};
    bool used_{};
};
}
