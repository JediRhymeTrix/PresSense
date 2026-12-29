#pragma once
#include "update_enrollment_windows.hpp"
#include <utility>

namespace pressense::bootstrap {
// A terminal response is not a Ready or activation receipt. The native caller
// must establish durable disposition independently before it permits sending.
enum class TerminalResult : unsigned char { uncertain, accepted, rejected };
struct TerminalScope {
    EnrollmentScope enrollment;
    InstallScope install;
    Digest request_nonce;
    ChildIdentity previous_requester{};
    bool operator==(const TerminalScope&) const noexcept = default;
};
using TerminalProof = bool (*)(void*, const TerminalScope&, TerminalResult) noexcept;

class TerminalRetirement {
    friend class OriginalRole6Execution;
public:
    static std::optional<TerminalRetirement> hold(const HeldInstallation&, Role,
        const PROCESS_INFORMATION&, HANDLE job, DWORD session) noexcept;
    bool retired(std::uint64_t cutoff) const noexcept;
    const ChildIdentity& identity() const noexcept { return child_; }
    std::optional<ChildIdentity> retired_disposable_candidate(
        const HeldInstallation&,ChildIdentity exact,std::uint64_t cutoff) const noexcept;
private:
    Handle process_, job_;
    FILE_ID_INFO slot_{};
    ChildIdentity child_{};
    Role role_{};
};

class TerminalAck {
public:
    TerminalAck(TerminalAck&& other) noexcept
        : scope_(other.scope_), outcome_(other.outcome_), peer_(other.peer_),
          deadline_(std::exchange(other.deadline_, 0)) {}
    TerminalAck(const TerminalAck&) = delete;
    TerminalAck& operator=(TerminalAck&&) = delete;
    const TerminalScope& scope() const noexcept { return scope_; }
    const ChildIdentity& peer() const noexcept { return peer_; }
    TerminalResult result() const noexcept { return outcome_; }
    std::uint64_t cutoff() const noexcept { return deadline_; }
private:
    friend class TerminalPipe;
    TerminalAck(TerminalScope s, TerminalResult r, ChildIdentity peer, std::uint64_t deadline) noexcept
        : scope_(s), outcome_(r), peer_(peer), deadline_(deadline) {}
    TerminalScope scope_{};
    TerminalResult outcome_{};
    ChildIdentity peer_{};
    std::uint64_t deadline_{};
};

class TerminalPipe {
public:
    static std::optional<TerminalPipe> create() noexcept;
    // Pass only in the explicit startup HANDLE_LIST of the authenticated next
    // owner, never to ordinary launches, renderer, or helpers.
    HANDLE child_input() const noexcept { return read_.value; }
    HANDLE child_launcher() const noexcept { return launcher_child_.value; }
    HANDLE child_ack() const noexcept { return ack_child_.value; }
#ifndef PRESSENSE_TERMINAL_INERT_FIXTURE
private:
#endif
    friend class DurableTerminalWriter;
    // Return value reports only transport observation; false is not proof
    // that an outbound write was never attempted. No replay or cleanup.
    bool settle(const HeldInstallation&, const PROCESS_INFORMATION&, HANDLE job,
        const TerminalScope&, TerminalResult, std::uint64_t cutoff,
        EnrollmentCurrent, TerminalProof, void*,
        const TerminalRetirement* old = nullptr, const TerminalRetirement* candidate = nullptr) noexcept;
    std::optional<TerminalAck> settle_ack(const HeldInstallation&, const PROCESS_INFORMATION&, HANDLE job,
        const TerminalScope&, TerminalResult, std::uint64_t cutoff,
        EnrollmentCurrent, TerminalProof, void*,
        const TerminalRetirement* old, const TerminalRetirement* candidate) noexcept;
private:
    bool send(const HeldInstallation&, const PROCESS_INFORMATION&, HANDLE, const TerminalScope&,
        TerminalResult, std::uint64_t, EnrollmentCurrent, TerminalProof, void*,
        const TerminalRetirement*, const TerminalRetirement*, const Digest&) noexcept;
    Handle read_, write_, launcher_child_, launcher_, ack_, ack_child_;
    bool used_{};
};

class TerminalReader {
public:
    // This runs only after the caller independently held the enrollment and
    // exact peer context. Kernel pipe creator + pinned parent and own images
    // are revalidated, not inferred from a frame, CLI, or environment.
    static std::optional<TerminalReader> claim(const HeldInstallation&, HANDLE input,
        HANDLE inherited_launcher, HANDLE ack = INVALID_HANDLE_VALUE) noexcept;
    TerminalResult receive(const HeldInstallation&, const TerminalScope&,
        std::uint64_t cutoff, EnrollmentCurrent, void*) noexcept;
    TerminalResult receive_ack(const HeldInstallation&, const TerminalScope&,
        std::uint64_t cutoff, EnrollmentCurrent, void*) noexcept;
private:
    TerminalResult consume(const HeldInstallation&, const TerminalScope&, std::uint64_t,
        EnrollmentCurrent, void*, bool) noexcept;
    Handle input_, launcher_, own_, ack_;
    ChildIdentity parent_{}, child_{};
    bool used_{};
};
}
