#pragma once
#include "update_supervised_stock_first_windows.hpp"
#if defined(PRESSENSE_PRIVATE_STOCK_ADMIN_RECORD_WORKER)
#include "update_stock_psi1_writer_windows.hpp"
#endif

namespace pressense::bootstrap {
struct ApprovedStockPsi1Channel final {
    Handle endpoint,peer,original_cancel;
    std::shared_ptr<const HeldInstallation> local_image,peer_image;
    ChildIdentity local,remote;
    FirstInstallSubject subject;
    Digest challenge,binding;
    EnrollmentCurrent current{};
    std::shared_ptr<void> lease;
};
// No generic handle mapper: commissioned source must supply both original
// pipe ends from one freshly held message instance and the same cancel object.
class PreparedStockBootstrapSend final {
public:
    // The independently approved actor supplies the already-held local
    // expectation and original cancellation, never a pipe name or endpoint.
    static std::optional<PreparedStockBootstrapSend> bind_once(ApprovedStockBootstrapPeer&&,
        Handle&& original_cancel,const SupervisedStockFirstRequest&) noexcept;
    PreparedStockBootstrapSend(PreparedStockBootstrapSend&&) noexcept=default;
    PreparedStockBootstrapSend(const PreparedStockBootstrapSend&)=delete;
private:
    friend class RemoteAwardedStockOriginController;
    PreparedStockBootstrapSend(ApprovedStockBootstrapPeer&& c,Handle&& s,Handle&& x) noexcept
        :client(std::move(c)),server(std::move(s)),cancel(std::move(x)) {}
    ApprovedStockBootstrapPeer client;
    Handle server,cancel;
};
class RemoteAwardedStockOriginController final : public AwardedStockOriginController {
public:
    explicit RemoteAwardedStockOriginController(ApprovedStockPsi1Channel&& src) noexcept : src_(std::move(src)) {}
    RemoteAwardedStockOriginController(ApprovedStockPsi1Channel&& src,PreparedStockBootstrapSend&& bootstrap) noexcept
        : src_(std::move(src)),bootstrap_(std::move(bootstrap)) {}
    bool permits(const SupervisedStockFirstRequest&) noexcept override;
    std::optional<ApprovedStockBootstrapPeer> take_prepared_issuer_bootstrap_once(
        const SupervisedStockFirstRequest&) noexcept override;
    std::unique_ptr<RegisteredStockOriginal> publish_while_parked(HANDLE,HANDLE,const ChildIdentity&,
        const SupervisedStockFirstRequest&) noexcept override;
private:
    ApprovedStockPsi1Channel src_;
    std::optional<PreparedStockBootstrapSend> bootstrap_;
    bool used_{},bootstrap_taken_{};
};
#if defined(PRESSENSE_PRIVATE_STOCK_ADMIN_RECORD_WORKER)
class AwardedStockIssuerRecordProvisioner : public ReviewedStockRecordAward {
public:
    // Already independently approved, exact prepared issuer-side supplier.
    // Must retain the same read-only PSI1 record, not a process/path selector.
    virtual bool publish_readonly_to_prepared_issuer(const PublishedStockPsi1&,const ChildIdentity&,
        const FirstInstallSubject&,const Digest& challenge,const Digest& binding,
        HANDLE original_wait_only_cancel) noexcept=0;
};
bool run_awarded_stock_psi1_admin_worker_once(ApprovedStockPsi1Channel&&,ProtectedStockOriginInput&&,
    Handle&& exact_issuer,Handle&& exact_job,AwardedStockIssuerRecordProvisioner&) noexcept;
#endif
}
