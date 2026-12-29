#pragma once
#if !defined(PRESSENSE_PRIVATE_STOCK_ADMIN_RECORD_WORKER) || defined(PRESSENSE_PRIVATE_STOCK_SUPERVISOR) || \
    defined(PRESSENSE_PRIVATE_STOCK_ORIGIN) || defined(PRESSENSE_REVIEWED_STOCK_ISSUER_TARGET)
#error "The PSI1 record writer is exclusively for its separately commissioned Admin/SYSTEM worker"
#endif

#include "update_stock_first_origin_windows.hpp"

namespace pressense::bootstrap {
// External protected owner scope must authenticate exact frozen inputs and
// approve an exact protected NTFS CREATE_NEW record handle, not a caller path.
struct HeldReviewedStockNamespace final {
    Handle directory;
    FILE_ID_INFO directory_id{};
};
class ReviewedStockRecordAward {
public:
    virtual ~ReviewedStockRecordAward()=default;
    virtual std::optional<HeldReviewedStockNamespace> take_reviewed_record_namespace() noexcept=0;
    // Corroborate this same protected record identity during both writer and
    // fresh readonly phases. A handle object intentionally changes at seal.
    virtual bool current_exact(const ProtectedStockOriginInput&,HANDLE exact_record,HANDLE exact_issuer,
        HANDLE exact_original_job) noexcept=0;
};
struct PublishedStockPsi1 final {
    Handle readonly_record;
    FILE_ID_INFO id{};
    Digest sha256{};
};
// Only the separately approved Admin/SYSTEM writer links this TU; never link
// it into the ordinary launcher, stock issuer or regular medium supervisor.
// The controller supplies the original approved newly created record and
// independently pre-held protected directory. It must not expose other
// writable aliases. Writer ownership is consumed; only a new Windows file
// open denying write/delete may be published. Failures leave it fenced.
std::optional<PublishedStockPsi1> write_reviewed_stock_psi1_once(ProtectedStockOriginInput&&,
    HANDLE exact_issuer,HANDLE exact_original_job,ReviewedStockRecordAward&) noexcept;
}
