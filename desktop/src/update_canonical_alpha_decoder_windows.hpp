#pragma once
#include "update_exact_alpha_reader_windows.hpp"
namespace pressense::bootstrap {
// The protected provider supplies the complete canonical response prefix from
// independently authenticated release/inventory/workflow metadata, with the
// signed_at key next. Nothing from the verifier pipe initializes this scope.
// Independently retained immutable FIRST publication facts. The exact
// verified Role4 prefix must corroborate all three when this is supplied.
struct FirstRole4ArchiveBinding {
    Digest index_sha256{},enrollment_sha256{};
    std::uint64_t enrollment_asset_id{};
};
class CanonicalAlphaDecoder final : public AlphaVerifiedDecoder {
public:
    CanonicalAlphaDecoder(std::string exact_prefix, VerifiedIssuerProfile independent,std::uint64_t cutoff) noexcept;
    CanonicalAlphaDecoder(std::string exact_prefix, VerifiedIssuerProfile independent,
        std::uint64_t cutoff,std::optional<FirstRole4ArchiveBinding> archive) noexcept;
    std::optional<VerifiedIssuerProfile> decode_verified(
        std::span<const unsigned char>, const Digest&) noexcept override;
private:
    std::string prefix_;
    VerifiedIssuerProfile expected_{};
    std::uint64_t cutoff_{};
    std::optional<FirstRole4ArchiveBinding> archive_;
    bool used_{};
};
}
