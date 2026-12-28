#pragma once
#include "update_measured_first_ingress_windows.hpp"
#include "update_disposable_ingress_scope.hpp"
#include <memory>
#include <utility>

namespace pressense::bootstrap {
class DisposableRevertedObservation;

// One exact authenticated disposable transport peer, not issuer authority.
// The protected bootstrap owns the distinct, separately approved receipt,
// local consent, profile writer and Job. This consumes no receipt and grants
// no production capability or disposable transaction outcome.
class ProtectedDisposableReceipt final {
public:
    ProtectedDisposableReceipt(ProtectedDisposableReceipt&& other) noexcept :
        retired_(other.retired_), challenge_(other.challenge_), scope_(other.scope_),
        cutoff_(std::exchange(other.cutoff_,0)) {}
    ProtectedDisposableReceipt(const ProtectedDisposableReceipt&) = delete;
    bool matches(ChildIdentity child, const Digest& challenge, const Digest& scope,
        std::uint64_t cutoff) const noexcept {
        return cutoff_ && retired_ == child && challenge_ == challenge && scope_ == scope && cutoff_ == cutoff;
    }
private:
    friend class ProtectedDisposablePeer;
    ProtectedDisposableReceipt(ChildIdentity retired, const Digest& challenge,
        const Digest& scope, std::uint64_t cutoff) noexcept :
        retired_(retired), challenge_(challenge), scope_(scope), cutoff_(cutoff) {}
    ChildIdentity retired_{};
    Digest challenge_{}, scope_{};
    std::uint64_t cutoff_{};
};

class ProtectedDisposablePeer final {
public:
    static std::optional<ProtectedDisposablePeer> capture(HeldInstallation&& disposable_tools,
        Handle&& held_verifier_image, Handle&& exact_issuer, Handle&& connected_client,
        ChildIdentity expected_issuer, const Digest& challenge,
        std::uint64_t original_cutoff, EnrollmentCurrent current, std::shared_ptr<void> context) noexcept;

    ProtectedDisposablePeer(ProtectedDisposablePeer&&) noexcept = default;
    ProtectedDisposablePeer(const ProtectedDisposablePeer&) = delete;
    ProtectedDisposablePeer& operator=(ProtectedDisposablePeer&&) = delete;

    bool identifies(ChildIdentity issuer,const Digest& challenge,std::uint64_t cutoff) const noexcept {
        return expected_==issuer && challenge_==challenge && cutoff_==cutoff;
    }

    // Inherited launcher-side peer must be distinct from witness retirement
    // peer; a failed read spends this endpoint too. Pure validation, no effect.
    // Snapshot scope by value and take exclusive ownership of the exact record
    // handle before any callback; its digest is not profile-writer authority.
    bool verify_inherited_ingress_once(disposable_ingress::Scope independently_held,
        Handle held_profile, std::uint64_t wrapper_cap) noexcept;

    // One attempt on the commissioning thread; failure spends it too. The
    // caller retains the measured launcher and exact Job throughout. The receipt
    // proves a matching one-shot record, EOF and OS-observed retirement only.
    // It is not approval or verdict on profile rollback/no-production effects.
    std::optional<ProtectedDisposableReceipt> read_retirement_once(const Digest& challenge,
        std::uint64_t original_cutoff, const Digest& protected_scope,
        HANDLE launcher_process, HANDLE exact_job, ChildIdentity expected_launcher) noexcept;
    // Code 43 alone is not a witness. Require the independently produced
    // same-scope native Reverted observation before consuming WPR1.
    std::optional<ProtectedDisposableReceipt> read_precommit_reverted_retirement_once(
        const disposable_ingress::Scope&,const DisposableRevertedObservation&,
        HANDLE launcher_process,HANDLE exact_job,ChildIdentity expected_launcher) noexcept;
private:
    std::optional<ProtectedDisposableReceipt> read_retirement_impl(const Digest& challenge,std::uint64_t original_cutoff,
        const Digest& protected_scope,HANDLE launcher_process,HANDLE exact_job,ChildIdentity,DWORD expected_exit) noexcept;
    ProtectedDisposablePeer(HeldInstallation&&, Handle&&, Handle&&, Handle&&,
        ChildIdentity, const Digest&, std::uint64_t, EnrollmentCurrent, std::shared_ptr<void>) noexcept;
    bool live() const noexcept;

    HeldInstallation tools_;
    Handle verifier_image_, issuer_, client_;
    ChildIdentity expected_{};
    Digest challenge_{};
    std::uint64_t cutoff_{};
    EnrollmentCurrent current_{};
    std::shared_ptr<void> context_;
    bool attempted_{};
};

}
