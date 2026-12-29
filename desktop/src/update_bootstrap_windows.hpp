#pragma once
#include <windows.h>
#include <array>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace pressense::bootstrap {
using Digest = std::array<unsigned char, 32>;
enum class Role : unsigned { launcher, desktop, cli, helper, count };
using Inventory = std::array<Digest, static_cast<unsigned>(Role::count)>;
struct Handle {
    HANDLE value = INVALID_HANDLE_VALUE;
    Handle() = default;
    explicit Handle(HANDLE v) noexcept : value(v) {}
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    Handle(Handle&&) noexcept;
    Handle& operator=(Handle&&) noexcept;
    ~Handle();
    explicit operator bool() const noexcept { return value && value != INVALID_HANDLE_VALUE; }
};
struct ChildIdentity {
    DWORD pid, session;
    std::uint64_t creation;
    bool operator==(const ChildIdentity&) const noexcept = default;
};
// A capability only within the trusted bootstrap process. Never serialize or
// elevate it, and never create it from a registry bit, marker or arbitrary ZIP.
// Approved inventory digests must already be authenticated by the caller.
class HeldInstallation {
public:
    static std::optional<HeldInstallation> pin(const std::wstring& enrolled_root, const Inventory& expected) noexcept;
    bool directory_unchanged() const noexcept;
    bool unchanged() const noexcept;
    HANDLE image(Role role) const noexcept;
    static std::optional<Digest> digest_small_profile(HANDLE) noexcept;
    static std::optional<Digest> digest_held_regular(HANDLE) noexcept;
    HANDLE held_directory() const noexcept { return ancestry_.empty() ? INVALID_HANDLE_VALUE : ancestry_.back().value; }
    const std::wstring& bound_directory() const noexcept { return root_; }
    const Inventory& pinned_inventory() const noexcept { return inventory_; }
    // Call only on the actual PROCESS_INFORMATION handle returned by this
    // bootstrap's parked create; never open an owner PID advertised over IPC.
    // This corroborates loader identity; the caller still owns the atomic job,
    // suspended-state proof, one-use launch receipt and subsequent Ready.
    std::optional<ChildIdentity> corroborate_parked(HANDLE actual_child, Role role, DWORD local_session) const noexcept;
    // Only identity corroboration for inherited live endpoints, never a parked-launch receipt.
    std::optional<ChildIdentity> corroborate_inherited(HANDLE actual, Role role, DWORD local_session) const noexcept;
private:
    friend class FirstInstallerHost;
    friend bool corroborate_approved_cross_token_process(HANDLE,const HeldInstallation&,const ChildIdentity&,bool) noexcept;
    friend class MeasuredRuntimeProjection;
    friend class SuccessorDesktopImageHold;
    // Copies ownership of an already measured, continuously read-held local
    // installation. No caller path, hashing result or new timestamp.
    std::optional<HeldInstallation> retain_verified_readonly() const noexcept;
    std::wstring root_;
    Inventory inventory_{};
    std::vector<Handle> ancestry_;
    std::array<Handle, static_cast<unsigned>(Role::count)> images_;
    std::array<std::wstring, static_cast<unsigned>(Role::count)> native_;
    std::uint64_t pinned_after_{};
};

// No destructive file action lives here. The coordinator holds the exact
// enrolled owner/profile writer lease throughout application of the decision.
enum class JournalPhase { none, awaiting_ready, committed, malformed };
enum class Recovery { no_change, restore_previous_pointer, keep_candidate, quarantine };
struct RecoveryProof {
    JournalPhase phase;
    bool exact_enrollment, exact_previous_pair, exact_candidate_pair, exact_profile;
    bool old_owner_retired, candidate_retired, matching_persisted_ready_attestation;
};
constexpr Recovery recover(const RecoveryProof p) noexcept {
    if (!p.exact_enrollment || p.phase == JournalPhase::malformed) return Recovery::quarantine;
    if (p.phase == JournalPhase::none) return Recovery::no_change;
    if (!p.exact_previous_pair || !p.exact_candidate_pair || !p.exact_profile ||
        !p.old_owner_retired || !p.candidate_retired) return Recovery::quarantine;
    if (p.phase == JournalPhase::awaiting_ready)
        return p.matching_persisted_ready_attestation ? Recovery::quarantine : Recovery::restore_previous_pointer;
    return p.matching_persisted_ready_attestation ? Recovery::keep_candidate : Recovery::quarantine;
}
}
