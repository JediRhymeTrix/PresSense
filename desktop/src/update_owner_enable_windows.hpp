#pragma once
#include "update_bootstrap_windows.hpp"
#include "update_ready_windows.hpp"
#include <cstring>

namespace pressense::bootstrap {
// This provider is established independently of the inherited enable event.
// It must corroborate the actual launcher/child, matched profile and verified
// native helper, Ready, exact writer transfer and original fixed cutoff.
class OwnerEnableAuthority {
public:
    virtual ~OwnerEnableAuthority() = default;
    virtual bool matches(HANDLE launcher, HANDLE inherited_enable, const HeldInstallation& launcher_slot,
        const HeldInstallation& candidate,
        const ReadyScope&, std::uint64_t cutoff) noexcept = 0;
};

class EnabledDesktop final {
public:
    EnabledDesktop(EnabledDesktop&&) noexcept = default;
    EnabledDesktop(const EnabledDesktop&) = delete;
    EnabledDesktop& operator=(EnabledDesktop&&) = delete;
    bool consume(const ReadyScope&, ReadyCurrent, void*) noexcept;
private:
    friend class OwnerEnable;
    friend class DesktopContinuation;
    EnabledDesktop(Handle&& launcher, Handle&& gate, HeldInstallation&& launcher_slot,
        HeldInstallation&& candidate, ChildIdentity issuer,
        ChildIdentity owner, ReadyScope scope, std::uint64_t cutoff) noexcept;
    Handle launcher_, gate_;
    HeldInstallation launcher_slot_, candidate_;
    ChildIdentity issuer_{}, owner_{};
    ReadyScope expected_{};
    std::uint64_t cutoff_{};
    bool used_{};
};

inline bool same_enable_object(HANDLE first, HANDLE second) noexcept {
    // The loader's system KernelBase is already present. Do not load a DLL
    // or accept a missing comparison capability on an unsupported host.
    const auto module = GetModuleHandleW(L"kernelbase.dll");
    if (!module) return false;
    using Compare = BOOL (WINAPI *)(HANDLE, HANDLE);
    const auto symbol = GetProcAddress(module, "CompareObjectHandles");
    Compare exact{};
    static_assert(sizeof(exact) == sizeof(symbol));
    std::memcpy(&exact, &symbol, sizeof(exact));
    return exact && exact(first, second);
}

class OwnerEnable final {
public:
    explicit OwnerEnable(OwnerEnableAuthority& trusted) noexcept : trusted_(trusted) {}
    OwnerEnable(const OwnerEnable&) = delete;
    OwnerEnable& operator=(const OwnerEnable&) = delete;
    std::optional<EnabledDesktop> acquire(HeldInstallation&& launcher_slot,
        HeldInstallation&& candidate, HANDLE launcher,
        HANDLE inherited_enable, const ReadyScope&, std::uint64_t cutoff, ReadyCurrent, void*) noexcept;
private:
    OwnerEnableAuthority& trusted_;
    bool attempted_{};
};
}

// Local typed FFI into the product Desktop. The exact capability from
// OwnerEnable is used and invalidated; plain bytes or bools are not accepted.
static_assert(sizeof(pressense::bootstrap::ReadyScope) == 136);
extern "C" bool ps_update_desktop_consume_enable(pressense::bootstrap::EnabledDesktop*,
    const pressense::bootstrap::ReadyScope*, pressense::bootstrap::ReadyCurrent, void*) noexcept;
