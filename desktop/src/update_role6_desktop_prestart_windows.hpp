#pragma once
#include "update_role6_original_launcher_windows.hpp"
#include "update_role6_issuer_desktop_spawn_windows.hpp"
#include "update_role6_issuer_pipe_windows.hpp"

namespace pressense::bootstrap {
// A one-shot issuer-side publication. Neither outgoing frame is an object
// capability; the recipient must authenticate this issuer and its native
// objects, then construct its own purpose-specific Desktop admission.
class Role6DesktopPrestart final {
public:
    // Performs the measured park, both EOF publications, and the private
    // short locator prefix. Success leaves the exact Desktop suspended.
    bool park_and_publish_once(const VerifiedOriginalRole6Launch&,const DisposableEnrollmentOrigin&,
        const HeldInstallation& logical,HANDLE exact_logical,HANDLE exact_logical_job,
        const HeldInstallation& desktop,IssuerParkedRole6Desktop&,disposable_desktop::Purpose,
        Role6IssuerEnrollmentPipes&,const PriorQuitChannel&,const EnrollmentScope&,std::uint64_t startup_cutoff,

        Handle& writer,EnrollmentCurrent,void*,ReadyPipe* = nullptr,ManagedEnableGate* = nullptr) noexcept;
    bool publish_once(const VerifiedOriginalRole6Launch&,const DisposableEnrollmentOrigin&,
        const HeldInstallation& logical,const HeldInstallation& desktop,HANDLE exact_logical,
        const IssuerParkedRole6Desktop&,disposable_desktop::Purpose,const EnrollmentScope&,
        std::uint64_t startup_cutoff,Handle completion_pipe,Handle writer_pipe,Handle& writer,
        EnrollmentCurrent,void*) noexcept;
private:
    bool park_attempted_{},attempted_{};
};
}
