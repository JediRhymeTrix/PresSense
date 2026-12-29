#pragma once
#include "update_bootstrap_windows.hpp"

namespace pressense::bootstrap {
using CandidateCurrent = bool (*)(void*) noexcept;
// Borrowed in-process only. Directory, launcher, Desktop, CLI, helper.
// This is not a set of paths and conveys no update authorization.
using BorrowedCandidateHandles = std::array<HANDLE, 5>;
using CandidateHandleWire = std::array<std::uint64_t, 5>;

class HeldCandidatePins {
public:
    static std::optional<HeldCandidatePins> borrow_local(const HeldInstallation& exact,
        const BorrowedCandidateHandles&, std::uint64_t cutoff, CandidateCurrent, void*) noexcept;
    static std::optional<HeldCandidatePins> from_pinned(const HeldInstallation& exact,
        std::uint64_t cutoff, CandidateCurrent, void*) noexcept;
    bool matches(const HeldInstallation& exact, std::uint64_t cutoff, CandidateCurrent, void*) const noexcept;
    CandidateHandleWire owner_values() const noexcept;
private:
    friend class EnrollmentChannel;
    static std::optional<HeldCandidatePins> pull(const HeldInstallation& previous,
        const HeldInstallation& exact, HANDLE actual_owner, HANDLE actual_job, const ChildIdentity&,
        const CandidateHandleWire&, std::uint64_t cutoff, CandidateCurrent, void*) noexcept;
    std::array<Handle, 5> files_;
};
}
