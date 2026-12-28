#pragma once
#include "update_desktop_continuation_windows.hpp"

namespace pressense::bootstrap {
struct DesktopOwnerView {
    ReadyScope ready;
    std::uint64_t enrollment_generation, original_cutoff;
};
static_assert(sizeof(DesktopOwnerView) == 152);
static_assert(offsetof(DesktopOwnerView, enrollment_generation) == 136);

// Created by the independently commissioned companion provider, tied to this
// exact owner and original scope. Implementations must retain pinned Check
// inputs; a valid native Enable is not Check authority.
class DesktopOwnerCheckAuthority {
public:
    virtual ~DesktopOwnerCheckAuthority() = default;
    virtual bool matches(const ChildIdentity& launcher, const ChildIdentity& desktop,
        const DesktopOwnerView&) noexcept = 0;
};

class DesktopOwnerIngress final {
public:
    // Private C++ boundary, never callable through the C ABI. Only the
    // commissioned receiver can supply the authenticated move-only inputs.
    static bool publish(DesktopContinuation&&, std::unique_ptr<DesktopOwnerCheckAuthority>) noexcept;
#ifdef PRESSENSE_DESKTOP_OWNER_ABI_INERT_FIXTURE
    static void fixture_quit_effect_boundary(void*, bool before) noexcept;
#endif
};
}

extern "C" void* ps_update_desktop_acquire_owner() noexcept;
extern "C" void ps_update_desktop_release_owner(void*) noexcept;
extern "C" bool ps_update_desktop_owner_read(void*, pressense::bootstrap::DesktopOwnerView*) noexcept;
extern "C" bool ps_update_desktop_owner_current(void*) noexcept;
extern "C" bool ps_update_desktop_owner_enable(void*, const pressense::bootstrap::ReadyScope*) noexcept;
extern "C" std::uint32_t ps_update_desktop_owner_profile(void*, wchar_t*, std::uint32_t capacity) noexcept;
extern "C" bool ps_update_desktop_owner_check_current(void*) noexcept;
extern "C" bool ps_update_desktop_owner_quit_requested(void*) noexcept;
extern "C" bool ps_update_desktop_owner_ack_quit(void*) noexcept;
