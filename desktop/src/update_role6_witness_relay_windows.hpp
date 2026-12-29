#pragma once
#include "update_role6_original_execution_windows.hpp"

namespace pressense::bootstrap {
// Separate preconnected private byte channel; does not carry any permit.
class Role6WitnessRelay final {
public:
    bool bind_once(Handle server,Handle exact_witness,Handle held_witness_image,
        const Digest& independently_approved_witness,ChildIdentity witness,
        EnrollmentCurrent,std::shared_ptr<void>) noexcept;
    bool publish_live_once(const ApprovedDisposableCapsule&,ChildIdentity launcher,ChildIdentity candidate,
        HANDLE launcher_process,HANDLE launcher_job,HANDLE candidate_process,HANDLE candidate_job) noexcept;
private:
    friend class OriginalRole6Execution;
    friend class Role6IssuerTransaction;
    bool publish_checked_reverted_once(const ApprovedDisposableCapsule&,const DisposableRevertedObservation&) noexcept;
    bool current() const noexcept;
    Handle server_,witness_,held_image_;
    ChildIdentity child_{};
    bool acknowledged_{};
    EnrollmentCurrent check_{};
    std::shared_ptr<void> protection_;
    bool attempted_{},sent_{};
};
}
