#pragma once
#include "update_role6_original_launcher_windows.hpp"
#include "update_role6_v2_commitment_windows.hpp"

namespace pressense::bootstrap {
struct Role6ObservedOriginalEvidence final {
    ObservedDisposableApproval observed;
    ReceivedDisposableMaterial material;
};

// Local measured collector channel. No expected run or file identity is
// derived from the response, and it cannot grant authority.
class Role6OriginalObserverChannel final {
public:
    bool bind_once(Handle duplex_client,Handle measured_collector,Handle held_collector_image,
        ChildIdentity exact_collector,const Digest& independently_pinned_collector,
        std::uint64_t original_cutoff,EnrollmentCurrent,std::shared_ptr<void>) noexcept;
    std::optional<Role6ObservedOriginalEvidence> exchange_once(std::string_view original_native_request,
        const ObservedDisposableApproval& independent_expected,
        std::int64_t original_utc_expiry) noexcept;
    bool bind_v2_once(Handle duplex_client,Handle measured_collector,Handle held_collector_image,
        ChildIdentity exact_collector,const Digest& independently_pinned_collector,
        std::uint64_t original_cutoff,EnrollmentCurrent,std::shared_ptr<void>) noexcept;
    std::optional<Role6V2ObservedMaterial> exchange_v2_once(const Role6V2BlindedCommitment&,
        const Role6V2OriginalPins&,const Role6V2VerifierExpectation& independently_observed) noexcept;
private:
    bool bind_measured(Handle,Handle,Handle,ChildIdentity,const Digest&,std::uint64_t,
        EnrollmentCurrent,std::shared_ptr<void>,bool v2) noexcept;
    bool current(bool peer=true) const noexcept;
    Handle io_,collector_,image_;
    ChildIdentity birth_{};
    EnrollmentCurrent guard_{};
    std::uint64_t cutoff_{};
    std::shared_ptr<void> original_;
    bool attempted_{},spent_{},v2_{};
};
}
