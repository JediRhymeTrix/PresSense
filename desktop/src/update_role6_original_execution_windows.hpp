#pragma once
#include "update_role6_original_launcher_windows.hpp"
#include "update_disposable_issuer_reverted_windows.hpp"

namespace pressense::bootstrap {
struct Role6TerminalObservation final {
    ChildIdentity launcher{},candidate{};
    Digest challenge{},grant{};
    std::uint64_t original_cutoff{},effective_cutoff{};
    DWORD exit_code{};
    Handle launcher_process,launcher_job,candidate_process,candidate_job;
};
// Runs only in the measured issuer. Owns the original launcher and candidate
// until separate witness handoff or explicit retirement; never returns authority.
class OriginalRole6Execution final {
public:
    std::optional<Role6TerminalObservation> run_once(
        const VerifiedOriginalRole6Launch&,Role6IssuerRevertedObservation&,const HeldInstallation& previous,
        const HeldInstallation& staged,DisposableOwnerAuthority&,Role6WitnessRelay&,EnrollmentCurrent,std::shared_ptr<void>) noexcept;
private:
    bool attempted_{};
};
}
