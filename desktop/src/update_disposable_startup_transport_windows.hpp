#pragma once
#include "update_disposable_launcher_entry_windows.hpp"

namespace pressense::bootstrap {
enum class DisposableStageRole : std::size_t {
    scratch,previous,candidate,profile,installed_root,installed_profile,launcher,catalog,verifier,count
};
struct DisposableStageHandles final {
    std::array<Handle,static_cast<std::size_t>(DisposableStageRole::count)> roles;
    HANDLE get(DisposableStageRole role) const noexcept { return roles[static_cast<std::size_t>(role)].value; }
};
struct ReceivedDisposableStartup final {
    std::array<unsigned char,disposable_ingress::size> scope;
    DisposableStageHandles stage;
};
// These records transfer only native read-only handles. Independently
// measured issuer and reviewed source/profile remain mandatory before use.
bool send_disposable_held_startup_once(Handle writer,HANDLE parked_recipient,
    const ApprovedDisposableCapsule&,const DisposableStageHandles&,HANDLE measured_verifier,EnrollmentCurrent,void*) noexcept;
std::optional<ReceivedDisposableStartup> receive_disposable_held_startup_once(
    Handle reader,HANDLE original_issuer,std::uint64_t cutoff) noexcept;
bool matches_disposable_stage(const DisposableStageHandles&,const std::array<HANDLE,
    static_cast<std::size_t>(DisposableStageRole::count)>& expected) noexcept;
// Sole parent writer, close for exact EOF even on denial. This carries only
// the frozen audience/scope record, never installation or writer authority.
bool send_disposable_startup_once(Handle writer,const disposable_ingress::Scope&,
    std::uint64_t cutoff,EnrollmentCurrent current,void* protected_scope) noexcept;

// Child reads its sole duplicated inherited endpoint. Only the already held
// issuer/scope/job/provider validates authority; bytes cannot produce them.
bool receive_disposable_startup_once(Handle reader,const disposable_ingress::Scope&,
    std::uint64_t cutoff,EnrollmentCurrent current,void* protected_scope) noexcept;
}
