#pragma once
#include "update_disposable_material_windows.hpp"

namespace pressense::bootstrap {
// This local endpoint carries no approval. The nonce comes from the already
// held startup scope and is never a path accepted from input.
class DisposableReceiptServer final {
public:
    static std::optional<DisposableReceiptServer> create(const Digest& challenge) noexcept;
    static std::optional<DisposableReceiptServer> create_grant_channel(const Digest& challenge) noexcept;
    DisposableReceiptServer(DisposableReceiptServer&&) noexcept = default;
    DisposableReceiptServer(const DisposableReceiptServer&)=delete;
    bool accept_once(const HeldInstallation& launcher_image,HANDLE actual_child,HANDLE exact_job,
        ChildIdentity expected,std::uint64_t original_cutoff) noexcept;
    // Signed material only; closing this role produces its exact EOF.
    bool send_grant_once(const ApprovedDisposableCapsule&,
        std::span<const unsigned char> grant,std::span<const unsigned char> bundle,
        EnrollmentCurrent,std::shared_ptr<void>) noexcept;
private:
    static std::optional<DisposableReceiptServer> create_role(const Digest&,bool grant) noexcept;
    explicit DisposableReceiptServer(Handle pipe,Digest challenge,bool grant) noexcept :
        pipe_(std::move(pipe)),challenge_(challenge),grant_(grant) {}
    Handle pipe_;
    Handle child_,job_;
    ChildIdentity peer_{};
    Digest challenge_{};
    std::uint64_t cutoff_{};
    bool grant_{},attempted_{};
};
Handle open_disposable_receipt_client(const Digest& challenge,
    const HeldInstallation& issuer_image,HANDLE exact_issuer,ChildIdentity issuer,
    std::uint64_t original_cutoff) noexcept;


}
