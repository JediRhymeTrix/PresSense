#pragma once
#include "update_measured_first_ingress_windows.hpp"
#include <vector>

namespace pressense::bootstrap {
// Only the separately commissioned in-process stock provider may supply the
// reviewed original and its held objects. No argv, env or startup wire grants it.
struct StockFirstParentOriginal {
    HeldInstallation issuer_tools, target;
    VerifiedIssuerProfile expected;
    std::string reviewed_response_prefix;
    std::vector<unsigned char> bounded_verifier_request;
    EnrollmentCurrent current{};
    std::shared_ptr<void> original;
};
class StockFirstParent final {
public:
    static std::unique_ptr<StockFirstParent> launch_once(StockFirstParentOriginal&&,
        std::shared_ptr<FirstAcknowledgmentCustodian> = {}) noexcept;
    bool current() noexcept { return current_&&original_&&current_(original_.get()); }
    bool retire() noexcept { return host_.retire(); }
private:
    explicit StockFirstParent(std::shared_ptr<void> original,EnrollmentCurrent current,
        HeldInstallation&& issuer,Handle&& verifier,
        std::shared_ptr<FirstAcknowledgmentCustodian> custodian) noexcept
        :original_(std::move(original)),current_(current),issuer_(std::move(issuer)),verifier_(std::move(verifier)),
         acknowledgment_(std::move(custodian)){}
    std::shared_ptr<void> original_;
    EnrollmentCurrent current_{};
    HeldInstallation issuer_;
    Handle verifier_;
    std::shared_ptr<FirstAcknowledgmentCustodian> acknowledgment_;
    FirstInstallerHost host_;
};
}
