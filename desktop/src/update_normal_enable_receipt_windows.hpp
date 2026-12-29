#pragma once
#include "update_transaction_windows.hpp"
namespace pressense::bootstrap {
struct NormalEnableReceiptScope final {
    ChildIdentity supervisor,issuer,desktop;
    Digest challenge;
    ReadyScope ready;
    EnrollmentScope enrolled;
    Plan plan;
    std::uint64_t cutoff;
};
class OriginalNormalEnableReceipt {
public:
    virtual ~OriginalNormalEnableReceipt()=default;
    // Outer independently retained authorization, including exact local
    // Job/Event object identity, not values chosen from the arriving bytes.
    virtual bool current(const NormalEnableReceiptScope&,HANDLE job,HANDLE enable) noexcept=0;
};
class NormalEnableReceiptPipe final {
public:
    static std::unique_ptr<NormalEnableReceiptPipe> capture(Handle exact_pipe,Handle peer,
        Handle exact_job,Handle exact_enable,HeldInstallation self,HeldInstallation peer_image,
        NormalEnableReceiptScope,bool supervisor,std::shared_ptr<OriginalNormalEnableReceipt>) noexcept;
    NormalEnableReceiptPipe(const NormalEnableReceiptPipe&)=delete;
    // This is called in the independent supervisor ONLY. It proves receipt
    // from the measured Desktop; it cannot grant Enable or alter the journal.
    bool receive_consumed_once() noexcept;
    bool receive_ready() const noexcept { return supervisor_&&!attempted_&&current(); }
    bool matches_supervisor(const ChildIdentity& supervisor,const ChildIdentity& launcher,
        const ChildIdentity& desktop,const EnrollmentScope&,const ReadyScope&,const Plan&,
        HANDLE exact_job,std::uint64_t original_cutoff) noexcept;
    bool matches_desktop(const ChildIdentity& launcher,const ChildIdentity& desktop,
        const EnrollmentScope&,const ReadyScope&,const Digest& challenge,HANDLE exact_enable,
        std::uint64_t cutoff) noexcept;
private:
    friend class DesktopContinuation;
    // Only the actual enrolled continuation, after local consume succeeds.
    bool send_consumed_once() noexcept;
    NormalEnableReceiptPipe(Handle,Handle,Handle,Handle,HeldInstallation,HeldInstallation,
        NormalEnableReceiptScope,bool,std::shared_ptr<OriginalNormalEnableReceipt>) noexcept;
    bool current() const noexcept;
    Handle pipe_,peer_,job_,enable_;
    HeldInstallation self_,peer_image_;
    NormalEnableReceiptScope scope_;
    bool supervisor_,attempted_{};
    std::shared_ptr<OriginalNormalEnableReceipt> original_;
};
}
