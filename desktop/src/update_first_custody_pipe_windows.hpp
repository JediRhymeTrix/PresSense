#pragma once
#include "update_first_host_windows.hpp"

namespace pressense::bootstrap {

// Exact independently commissioned original scope. No invocation parameter,
// listener name or serialized policy selects a role.
struct FirstCustodyPipe final {
    Handle endpoint, peer_process;
    std::shared_ptr<const HeldInstallation> local_image, peer_image;
    ChildIdentity local{}, peer{};
    Digest challenge{}, original_binding{};
    FirstInstallSubject original{};
    EnrollmentCurrent current{};
    std::shared_ptr<void> held_original;
};

// Only the independent supervisor creates the local server; the measured
// issuer connects from its own process after original scope authentication.
class PreparedFirstCustodyListener final {
public:
    static std::optional<PreparedFirstCustodyListener> bind_once(const FirstCustodyPipe&) noexcept;
    PreparedFirstCustodyListener(PreparedFirstCustodyListener&&) noexcept=default;
    PreparedFirstCustodyListener(const PreparedFirstCustodyListener&)=delete;
private:
    friend class MeasuredFirstCustodyReceiver;
    PreparedFirstCustodyListener(Handle&& endpoint,Digest challenge,Digest binding,ChildIdentity local) noexcept
        : endpoint_(std::move(endpoint)),challenge_(challenge),binding_(binding),local_(local) {}
    Handle endpoint_;
    Digest challenge_{},binding_{};
    ChildIdentity local_{};
};

class MeasuredFirstCustodySender final : public FirstAcknowledgmentCustodian {
public:
    static std::unique_ptr<MeasuredFirstCustodySender> connect_measured(FirstCustodyPipe&&) noexcept;
    bool retain_parked_first(ParkedFirstAcknowledgment&&) noexcept override;
    bool retain_observed_first(ObservedFirstAcknowledgment&&) noexcept override;
private:
    explicit MeasuredFirstCustodySender(FirstCustodyPipe&& origin) noexcept : origin_(std::move(origin)) {}
    FirstCustodyPipe origin_;
    std::optional<ParkedFirstAcknowledgment> parked_;
    std::array<unsigned char,626> request_{};
    bool parked_attempted_{}, observed_attempted_{}, parked_confirmed_{};
};

class MeasuredFirstCustodyReceiver final {
public:
    static std::unique_ptr<MeasuredFirstCustodyReceiver> accept_measured(
        PreparedFirstCustodyListener&&,FirstCustodyPipe&&,HeldInstallation&& exact_target) noexcept;
    // Each phase is one-shot. Exact physical custody survives a failed reply.
    bool retain_exact_parked_once() noexcept;
    bool retain_exact_acknowledgment_once() noexcept;
    // Checked after natural retirement of both original processes.
    std::optional<ObservedFirstAcknowledgment> take_exact_retired_once() noexcept;
private:
    MeasuredFirstCustodyReceiver(FirstCustodyPipe&& origin,HeldInstallation&& target) noexcept
        : origin_(std::move(origin)),target_(std::move(target)) {}
    FirstCustodyPipe origin_;
    HeldInstallation target_;
    std::array<unsigned char,626> parked_record_{};
    Handle launcher_,job_,ack_;
    ChildIdentity launcher_identity_{};
    bool pre_attempted_{},post_attempted_{},proof_attempted_{},pre_confirmed_{},post_confirmed_{};
};
}