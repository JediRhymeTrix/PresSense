#pragma once
#include "update_runtime_broker_wake_windows.hpp"

namespace pressense::bootstrap {

// The independently linked holder constructs exactly one orientation.
// This adapter never sources a grant or creates a new deadline itself.
class MeasuredRuntimeProjection final : public EnrollmentRuntimeProjection {
public:
    static std::shared_ptr<MeasuredRuntimeProjection> issuer(
        std::shared_ptr<RuntimeBrokerParkedOriginal>) noexcept;
    static std::shared_ptr<MeasuredRuntimeProjection> desktop(
        std::shared_ptr<RuntimeBrokerOriginal>) noexcept;
    std::optional<std::uint64_t> prepare(const ParkedRegularRuntime&) noexcept override;
    std::shared_ptr<RuntimeBrokerWorker> admit(Handle&&,HANDLE,
        const HeldInstallation&,const HeldInstallation&,const ChildIdentity&,const ChildIdentity&,
        const EnrollmentScope&,const Digest&,std::uint64_t) noexcept override;
private:
    explicit MeasuredRuntimeProjection(std::shared_ptr<RuntimeBrokerParkedOriginal> host,
        std::shared_ptr<RuntimeBrokerOriginal> client) noexcept : host_policy_(std::move(host)),client_policy_(std::move(client)) {}
    std::shared_ptr<RuntimeBrokerParkedOriginal> host_policy_;
    std::shared_ptr<RuntimeBrokerOriginal> client_policy_;
    std::unique_ptr<RuntimeBrokerHost> host_;
    bool spent_{};
};
}