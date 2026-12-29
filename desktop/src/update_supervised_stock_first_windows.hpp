#pragma once
#include "update_first_custody_pipe_windows.hpp"
#include "update_stock_bootstrap_endpoint_windows.hpp"

namespace pressense::bootstrap {
struct SupervisedStockFirstRequest final {
    std::shared_ptr<const HeldInstallation> supervisor_image, issuer_image;
    HeldInstallation exact_target;
    FirstInstallSubject original;
    ChildIdentity supervisor;
    Digest challenge{}, original_binding{};
    EnrollmentCurrent current{};
    std::shared_ptr<void> held_original;
};
class RegisteredStockOriginal {
public:
    virtual ~RegisteredStockOriginal()=default;
    // Independently corroborate the protected original PSI1 and the same
    // immutable approved source, exact peer, challenge, record and cancellation.
    virtual bool matches_parked(HANDLE exact_issuer,HANDLE authority_job,const ChildIdentity&,
        const SupervisedStockFirstRequest&) noexcept=0;
    virtual bool still_held(const ChildIdentity&,const SupervisedStockFirstRequest&) noexcept=0;
    virtual bool publish_bootstrap_before_resume(HANDLE,HANDLE,const ChildIdentity&,
        const SupervisedStockFirstRequest&) noexcept { return false; }
};
class AwardedStockOriginController {
public:
    virtual ~AwardedStockOriginController()=default;
    // Confirms the already approved workflow/artifacts, local supervisor,
    // admin-owned original authority, cancellation and nonrenewable lease.
    virtual bool permits(const SupervisedStockFirstRequest&) noexcept=0;
    // A separately commissioned controller can supply the prepared local
    // client end of its original bundle channel. Transport is not authority.
    // No controller gets an ambient/stdin fallback by default.
    virtual std::optional<ApprovedStockBootstrapPeer> take_prepared_issuer_bootstrap_once(const SupervisedStockFirstRequest&) noexcept {
        return {};
    }
    // Publish solely through the independently commissioned protected store;
    // the medium interactive supervisor is never the PSI1 writer.
    virtual std::unique_ptr<RegisteredStockOriginal> publish_while_parked(
        HANDLE exact_issuer,HANDLE authority_job,const ChildIdentity&,
        const SupervisedStockFirstRequest&) noexcept=0;
};
struct RetiredSupervisedStockFirst final {
    SupervisedStockFirstRequest original;
    std::unique_ptr<RegisteredStockOriginal> protected_publication;
    ObservedFirstAcknowledgment observed;
};
// The caller supplies an independently commissioned genuine controller.
// No fallback if scope, registered original, custody or retirement is missing.
std::optional<RetiredSupervisedStockFirst> run_supervised_stock_first_once(
    SupervisedStockFirstRequest&&,AwardedStockOriginController&) noexcept;
}
