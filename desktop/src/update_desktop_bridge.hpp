#pragma once
#include "update_enrollment_windows.hpp"
#include "update_transaction_windows.hpp"
#include <array>
#include <cstddef>
#include <cstdint>

namespace pressense::bootstrap {
// Local C ABI only, translated to the independently authenticated enrollment
// protocol. No handles, arbitrary paths, renderer strings or pointers travel
// in this frame. A valid shape is not authority to send or install.
struct DesktopGrant {
    std::array<unsigned char, 32> install;
    std::uint64_t generation, profile_revision, consent_generation, focus_epoch, expires_tick;
};
struct DesktopInstallFrame {
    std::uint32_t abi_size, protocol;
    DesktopGrant authorization;
    std::uint64_t repository_id, release_id, artifact_size;
    std::array<unsigned char, 32> catalog_sha256, artifact_sha256;
    std::array<unsigned char, 20> source_commit;
    std::array<char, 64> tag;
    unsigned char track, flavor;
    std::array<unsigned char, 6> reserved;
};
static_assert(sizeof(DesktopInstallFrame) == 264);
static_assert(offsetof(DesktopInstallFrame, authorization) == 8);
static_assert(offsetof(DesktopInstallFrame, catalog_sha256) == 104);
static_assert(offsetof(DesktopInstallFrame, tag) == 188);

// Caller supplies independently held enrollment identity and exact local
// signed stage; matching the C ABI never acts as enrollment or policy proof.
std::optional<InstallScope> translate_desktop_install(const DesktopInstallFrame&,
    const EnrollmentScope& enrollment, const InstallScope& reserved) noexcept;

// The preferred endpoint receives an exact already-held candidate, not a
// renderer-selected path. 0 proves this request was not sent, 2 means
// protected recovery owns an uncertain result. There is deliberately no
// success/acceptance code until a distinct authenticated terminal ACK exists.
std::uint32_t submit_desktop_reserved(const DesktopInstallFrame&, DesktopEnrollment&,
    const HeldInstallation& previous, const HeldInstallation& candidate,
    const Plan&, const EnrollmentScope&, const InstallScope& independently_reserved,
    std::uint64_t cutoff, EnrollmentCurrent, void*, const BorrowedCandidateHandles* borrowed = nullptr, const HeldInstallation* launcher_slot = nullptr) noexcept;

// Process-local scope provided by the protected native Desktop endpoint.
// The caller retains this scope and all referenced capabilities throughout
// the single synchronous callback. This is never itself a startup receipt.
struct DesktopHeldSubmit {
    DesktopEnrollment& desktop;
    const HeldInstallation& previous;
    const HeldInstallation& candidate;
    const Plan& plan;
    const EnrollmentScope& enrollment;
    const InstallScope& ticket;
    std::uint64_t cutoff;
    EnrollmentCurrent current;
    void* current_context;
};
}

extern "C" std::uint32_t ps_update_desktop_submit_held(void* protected_scope,
    const pressense::bootstrap::DesktopInstallFrame*,
    const pressense::bootstrap::BorrowedCandidateHandles*) noexcept;

extern "C" bool ps_update_desktop_validate_frame(const pressense::bootstrap::DesktopInstallFrame*) noexcept;
