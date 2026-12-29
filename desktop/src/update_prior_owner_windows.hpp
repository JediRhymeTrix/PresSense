#pragma once
#include "update_bootstrap_windows.hpp"
namespace pressense::bootstrap {
using PriorQuitCurrent=bool (*)(void*) noexcept;
class PriorQuitAck final {
public:
    PriorQuitAck(PriorQuitAck&&) noexcept = default;
    PriorQuitAck(const PriorQuitAck&) = delete;
    // Last irreversible step: immediately recheck fixed cutoff and
    // live launcher; never invoke caller code under an effect lock.
    bool signal() noexcept;
private:
    friend class PriorQuitEndpoint;
    PriorQuitAck(Handle&& event, Handle&& launcher, std::uint64_t cutoff) noexcept
        : event_(std::move(event)), launcher_(std::move(launcher)), cutoff_(cutoff) {}
    Handle event_, launcher_;
    std::uint64_t cutoff_{};
};
// Child-only inherited rights. The owner supplies the exact locally reviewed
// install capability's original deadline and scope, not values from renderer.
class PriorQuitEndpoint {
public:
    PriorQuitEndpoint(PriorQuitEndpoint&&) noexcept=default;
    PriorQuitEndpoint& operator=(PriorQuitEndpoint&&) noexcept=default;
    PriorQuitEndpoint(const PriorQuitEndpoint&)=delete;
    bool requested(std::uint64_t original_cutoff, PriorQuitCurrent, void*) noexcept;
    bool acknowledge(std::uint64_t original_cutoff, PriorQuitCurrent, void*) noexcept;
    std::optional<PriorQuitAck> prepare_ack(std::uint64_t original_cutoff, PriorQuitCurrent, void*) noexcept;
private:
    friend class DesktopEnrollment;
    friend class PredecessorLease;
    PriorQuitEndpoint()=default;
    static std::optional<PriorQuitEndpoint> claim(HANDLE request,HANDLE ack,HANDLE launcher) noexcept;
    Handle request_, ack_, launcher_;
    std::uint64_t observed_{};
    bool sent_{};
};

// Launcher-only channel. Inherit each restricted child handle only into the
// exact bootstrapped owner. Owner must fence new effects before acknowledging
// and then gracefully quit, restore and retire its previous native helper.
class PriorQuitChannel {
public:
    static std::optional<PriorQuitChannel> create() noexcept;
    HANDLE child_request() const noexcept { return request_child_.value; }
    HANDLE child_quiesced() const noexcept { return ack_child_.value; }
    void seal_inheritance() noexcept;
#ifdef PRESSENSE_DESKTOP_OWNER_ABI_INERT_FIXTURE
    bool fixture_trigger() noexcept { return SetEvent(request_.value)!=FALSE; }
    bool fixture_acknowledged() const noexcept { return WaitForSingleObject(ack_.value,0)==WAIT_OBJECT_0; }
#endif
    // Profile and ancestors are separately pinned by the enrolled launcher.
    // On success returns the actual exclusive prior profile-writer lease.
    // A decline/timeout never force-stops old processes or gives a lease.
    std::optional<Handle> retire_and_lock(const HeldInstallation& prior, HANDLE owner, HANDLE helper,
        HANDLE job, DWORD local_session, HANDLE held_profile_directory, const std::wstring& profile,
        std::uint64_t cutoff_tick, bool (*still_authorized)(void*) noexcept, void* context) noexcept;
private:
    Handle request_, request_child_, ack_, ack_child_;
    bool sealed_{}, used_{};
};
}
