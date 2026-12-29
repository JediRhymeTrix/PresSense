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

struct NativeActiveSessionView final {
    std::uint32_t abi_size, abi_version;
    Digest install, slot, build, profile;
    std::uint64_t session_epoch, enrolled_generation, profile_revision, focus_epoch;
    std::uint64_t current_action_consent_generation; // zero when no action authorized
    bool operator==(const NativeActiveSessionView&) const noexcept = default;
};
static_assert(sizeof(NativeActiveSessionView) == 176);
static_assert(offsetof(NativeActiveSessionView, install) == 8);
static_assert(offsetof(NativeActiveSessionView, session_epoch) == 136);
static_assert(offsetof(NativeActiveSessionView, current_action_consent_generation) == 168);

struct DesktopRuntimeCompanionSources final {
    Handle tools, staging;
    // Exact source-pinned order matches the Rust managed Check policy.
    std::array<Handle, 3> metadata_artifact_verifier;
};

// Same-process ABI result: ownership of all six handles transfers only on
// success. These descriptors identify files, not authority to start or update.
struct DesktopRuntimeCompanionFiles final {
    HANDLE owner_image, tools, staging;
    std::array<HANDLE, 3> metadata_artifact_verifier;
};
static_assert(sizeof(DesktopRuntimeCompanionFiles) == sizeof(HANDLE) * 6);

class RuntimeBrokerWorker;
class DesktopActiveSessionAuthority {
public:
    virtual ~DesktopActiveSessionAuthority() = default;
    // This is a held client route, not a second journal acquisition. Pending
    // matching must not reenter the writer or supervisor's activation callbacks.
    virtual bool matches_pending(const ChildIdentity& issuer, const ChildIdentity& desktop,
        const DesktopOwnerView&) noexcept = 0;
    // The separately measured supervisor supplies an independently acknowledged
    // exact process/Job/slot session. Never derive this from the short Ready.
    // The reviewer/commissioned supplier retains the original protected
    // external tool custody. These are never opened from a Desktop path.
    virtual std::optional<DesktopRuntimeCompanionSources> held_companions(
        const ChildIdentity&, const ChildIdentity&, const DesktopOwnerView&) noexcept { return {}; }
    virtual std::shared_ptr<RuntimeBrokerWorker> take_worker(
        const ChildIdentity&,const ChildIdentity&,const DesktopOwnerView&) noexcept { return {}; }
    virtual bool read_acknowledged_active(const ChildIdentity& issuer, const ChildIdentity& desktop,
        const DesktopOwnerView&, NativeActiveSessionView&) noexcept = 0;
};

struct CommittedDesktopStartup final {
    EnabledDesktop enable;
    DesktopEnrollment enrollment;
    std::unique_ptr<DesktopContinuationAuthority> continuation;
    std::unique_ptr<DesktopOwnerCheckAuthority> check;
    std::unique_ptr<DesktopStageAuthority> stage;
    std::unique_ptr<DesktopActiveSessionAuthority> active;
    std::unique_ptr<NormalEnableReceiptPipe> committed_ack;
};

// Link-time native supplier. It resolves its own independently authenticated
// supervisor and never accepts arguments, profile paths or raw input handles.
std::optional<CommittedDesktopStartup> acquire_committed_desktop_startup_once() noexcept;
std::optional<CommittedDesktopStartup> acquire_first_desktop_startup_once(bool& claimed) noexcept;
std::optional<CommittedDesktopStartup> acquire_successor_desktop_startup_once(bool& claimed) noexcept;

class DesktopOwnerIngress final {
public:
    // Dispatch only from the exact managed-owner startup marker. The marker
    // itself grants nothing. 0 absent, 1 attached, 2 recognized/refused.
    static std::uint32_t prepare_before_main() noexcept;
private:
    // Private C++ boundary for the normal, independently commissioned
    // receiver. All inputs are owned native capabilities; neither inherited
    // handles nor either service alone are accepted as a startup.
    enum class ProtectedPurpose { committed, first, successor };
    static bool attach_managed(EnabledDesktop&&, DesktopEnrollment&&, ProtectedPurpose,
        std::unique_ptr<DesktopContinuationAuthority>,
        std::unique_ptr<DesktopOwnerCheckAuthority>, std::unique_ptr<DesktopStageAuthority>,
        std::unique_ptr<DesktopActiveSessionAuthority>,std::unique_ptr<NormalEnableReceiptPipe>) noexcept;
#ifdef PRESSENSE_DESKTOP_OWNER_ABI_INERT_FIXTURE
public:
    static void fixture_quit_effect_boundary(void*, bool before) noexcept;
#endif
private:
    static bool publish(DesktopContinuation&&, std::unique_ptr<DesktopOwnerCheckAuthority>,
        std::unique_ptr<DesktopStageAuthority>, std::unique_ptr<DesktopActiveSessionAuthority>,
        std::unique_ptr<NormalEnableReceiptPipe>) noexcept;
};
}

// 0 absent, 1 acquired, 2 recognized/refused. Only 1 supplies a token.
extern "C" std::uint32_t ps_update_desktop_start_committed_owner(void**) noexcept;
extern "C" void ps_update_desktop_release_owner(void*) noexcept;
extern "C" bool ps_update_desktop_owner_read(void*, pressense::bootstrap::DesktopOwnerView*) noexcept;
extern "C" void* ps_update_desktop_owner_take_broker_worker(void*) noexcept;
extern "C" bool ps_update_desktop_owner_take_companion_files(void*,
    pressense::bootstrap::DesktopRuntimeCompanionFiles*) noexcept;
extern "C" bool ps_update_desktop_owner_active_read(void*, pressense::bootstrap::NativeActiveSessionView*) noexcept;
extern "C" bool ps_update_desktop_owner_active_current(void*, const pressense::bootstrap::NativeActiveSessionView*) noexcept;
extern "C" bool ps_update_desktop_owner_current(void*) noexcept;
extern "C" bool ps_update_desktop_owner_enable(void*, const pressense::bootstrap::ReadyScope*) noexcept;
extern "C" std::uint32_t ps_update_desktop_owner_profile(void*, wchar_t*, std::uint32_t capacity) noexcept;
extern "C" bool ps_update_desktop_owner_check_current(void*) noexcept;
extern "C" std::uint32_t ps_update_desktop_owner_submit(void*,
    const pressense::bootstrap::DesktopInstallFrame*,
    const pressense::bootstrap::BorrowedCandidateHandles*) noexcept;
extern "C" bool ps_update_desktop_owner_quit_requested(void*) noexcept;
extern "C" bool ps_update_desktop_owner_ack_quit(void*) noexcept;
