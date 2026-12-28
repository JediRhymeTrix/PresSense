#pragma once
#include "update_disposable_issuer_reverted_windows.hpp"

namespace pressense::bootstrap {

// Private independent issuer offer/ACK. No generic candidate opener or PID
// lookup. The caller supplies its originally commissioned preconnected pipe.
class Role6CandidateObserverClient final {
public:
    static std::shared_ptr<Role6CandidateObserverClient> bind(
        Handle exact_duplex,Handle exact_issuer,ChildIdentity issuer,
        std::shared_ptr<const HeldInstallation> issuer_tools,Handle exact_verifier,
        const ApprovedDisposableCapsule&,EnrollmentCurrent,std::shared_ptr<void>) noexcept;
    bool offer_parked_once(const HeldInstallation&,const PROCESS_INFORMATION&,HANDLE exact_job,
        std::uint64_t latest_startup_tick,EnrollmentCurrent,void*) noexcept;
private:
    Handle pipe_,issuer_,verifier_;
    ChildIdentity issuer_birth_{};
    std::shared_ptr<const HeldInstallation> tools_;
    disposable_ingress::Scope original_{};
    Digest grant_{};
    std::uint64_t effective_{};
    EnrollmentCurrent current_{};
    std::shared_ptr<void> protection_;
    bool used_{};
};

// Private observed-role6 channel. The issuer creates its server before
// Launcher Resume; only the actual measured Launcher opens the client
// after independently verifying the same signed capsule.
Handle create_role6_candidate_observer_server(const ApprovedDisposableCapsule&) noexcept;
std::shared_ptr<Role6CandidateObserverClient> connect_bound_role6_candidate_observer(
    std::shared_ptr<const HeldInstallation> issuer_tools,HANDLE exact_issuer,ChildIdentity issuer,
    HANDLE exact_verifier,const ApprovedDisposableCapsule&,EnrollmentCurrent,std::shared_ptr<void>) noexcept;
bool observe_exact_role6_candidate_once(Handle server,HANDLE owned_launcher,HANDLE exact_launcher_job,
    const HeldInstallation& previous,const ApprovedDisposableCapsule&,Role6IssuerRevertedObservation&,
    EnrollmentCurrent,std::shared_ptr<void>) noexcept;

// Exact issuer-side pre-Resume reader. Uses only its retained actual launch
// process HANDLE with DUP_HANDLE rights, and duplicates only query/sync
// aliases offered by that same measured peer. ACK follows independent native
// corroboration and retained TerminalRetirement, never a received flag.
bool accept_role6_parked_candidate_once(Handle exact_duplex,HANDLE owned_launcher,
    const HeldInstallation& previous,const ApprovedDisposableCapsule&,
    Role6IssuerRevertedObservation&,EnrollmentCurrent,std::shared_ptr<void>) noexcept;
}
