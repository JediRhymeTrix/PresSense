#pragma once

#include "update_canonical_alpha_decoder_windows.hpp"

namespace pressense::bootstrap {
// This record comes only from the independently commissioned linked source,
// below. Neither process arguments, environment nor peer input can select it.
struct ProtectedStockOriginInput {
    Handle record, issuer_image, verifier_image, issuer_process, original_cancel;
    std::shared_ptr<const HeldInstallation> issuer_tools;
    std::shared_ptr<void> original;
    EnrollmentCurrent current{};
    FILE_ID_INFO record_id{}, issuer_file{}, verifier_file{};
    Digest reviewed_record{}, issuer_digest{}, verifier_digest{}, immutable_index{}, immutable_first_archive{};
    std::uint64_t first_archive_asset_id{};
    ChildIdentity issuer{};
    VerifiedIssuerProfile approved{};
    std::int64_t issued{}, expires{};
};

std::optional<ProtectedStockOriginInput> take_independent_stock_origin_once() noexcept;

// Local capability only. It never replaces four literal pins in the child
// or in an independent stock/disposable comparator.
class StockFirstOrigin final {
public:
    static std::optional<StockFirstOrigin> open_once() noexcept;
    StockFirstOrigin(StockFirstOrigin&&) noexcept=default;
    StockFirstOrigin(const StockFirstOrigin&)=delete;
    bool confirms(HANDLE actual,const HeldInstallation&,HANDLE verifier,
        const VerifiedIssuerProfile&,EnrollmentCurrent,const std::shared_ptr<void>& original) noexcept;
    bool current() noexcept { return sample(); }
    std::optional<FirstRole4ArchiveBinding> confirmed_archive() noexcept;
private:
    explicit StockFirstOrigin(ProtectedStockOriginInput&&,std::uint64_t,std::int64_t) noexcept;
    bool sample() noexcept;
    ProtectedStockOriginInput input_;
    std::uint64_t last_tick_{};
    std::int64_t last_utc_{};
    bool fenced_{}, confirmed_{};
};
}
