#include "update_desktop_bridge.hpp"

namespace pressense::bootstrap {
std::uint32_t submit_desktop_reserved(const DesktopInstallFrame& frame, DesktopEnrollment& desktop,
    const HeldInstallation& previous, const HeldInstallation& candidate, const Plan& requested,
    const EnrollmentScope& enrollment, const InstallScope& independently_reserved,
    std::uint64_t cutoff, EnrollmentCurrent current, void* context,
    const BorrowedCandidateHandles* borrowed, const HeldInstallation* launcher_slot) noexcept {
    // Capture the original scope before any potentially reentrant authority.
    const auto exact_enrollment = enrollment;
    const auto plan = requested;
    const auto reserved = independently_reserved;
    const auto proof = translate_desktop_install(frame, exact_enrollment, reserved);
    if (!proof || cutoff > proof->original_cutoff || cutoff <= GetTickCount64()) return 0;
    const auto result = send_reserved_managed(desktop, previous, candidate, plan, exact_enrollment,
        *proof, cutoff, current, context, borrowed, launcher_slot);
    return result == PresendDisposition::uncertain ? 2u : 0u;
}
}

extern "C" std::uint32_t ps_update_desktop_submit_held(void* protected_scope,
    const pressense::bootstrap::DesktopInstallFrame* frame,
    const pressense::bootstrap::BorrowedCandidateHandles* borrowed) noexcept {
    if (!protected_scope || !frame || !borrowed) return 0;
    using namespace pressense::bootstrap;
    const auto& scope = *static_cast<const DesktopHeldSubmit*>(protected_scope);
    return submit_desktop_reserved(*frame, scope.desktop, scope.previous, scope.candidate,
        scope.plan, scope.enrollment, scope.ticket, scope.cutoff,
        scope.current, scope.current_context, borrowed);
}
