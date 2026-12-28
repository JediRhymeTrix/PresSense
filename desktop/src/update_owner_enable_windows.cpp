#include "update_owner_enable_windows.hpp"
#include <utility>
#include <cstring>

namespace pressense::bootstrap {
namespace {
constexpr std::uint64_t max_wait_ms = 5000;
bool current(const std::uint64_t cutoff, ReadyCurrent check, void* context) noexcept {
    const auto now = GetTickCount64();
    return check && now < cutoff && cutoff - now <= max_wait_ms &&
        check(context) && GetTickCount64() < cutoff;
}
Handle duplicate(HANDLE raw, DWORD access) noexcept {
    Handle out;
    const auto self = GetCurrentProcess();
    if (raw == nullptr || raw == INVALID_HANDLE_VALUE ||
        !DuplicateHandle(self, raw, self, &out.value, access, FALSE, 0)) return {};
    return out;
}
Handle process_handle() noexcept {
    Handle own;
    const auto self = GetCurrentProcess();
    if (!DuplicateHandle(self, self, self, &own.value,
        PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE, 0)) return {};
    return own;
}
}
EnabledDesktop::EnabledDesktop(Handle&& launcher, Handle&& gate, HeldInstallation&& launcher_slot,
    HeldInstallation&& candidate,
    ChildIdentity issuer, ChildIdentity owner, ReadyScope scope, std::uint64_t cutoff) noexcept
    : launcher_(std::move(launcher)), gate_(std::move(gate)), launcher_slot_(std::move(launcher_slot)), candidate_(std::move(candidate)),
      issuer_(issuer), owner_(owner), expected_(scope), cutoff_(cutoff) {}

bool EnabledDesktop::consume(const ReadyScope& scope, ReadyCurrent check, void* context) noexcept {
    if (std::exchange(used_, true) || scope != expected_ || !current(cutoff_, check, context)
        || !launcher_ || !gate_) return false;
    const auto self = process_handle();
    return self && launcher_slot_.corroborate_inherited(launcher_.value, Role::launcher, issuer_.session) == issuer_
        && candidate_.corroborate_inherited(self.value, Role::desktop, owner_.session) == owner_
        && WaitForSingleObject(gate_.value, 0) == WAIT_OBJECT_0 && current(cutoff_, check, context);
}

std::optional<EnabledDesktop> OwnerEnable::acquire(HeldInstallation&& launcher_input,
    HeldInstallation&& candidate_input, HANDLE actual_launcher,
    HANDLE actual_enable, const ReadyScope& requested, std::uint64_t cutoff,
    ReadyCurrent check, void* context) noexcept {
    if (std::exchange(attempted_, true)) return {};
    // Freeze the protected expected scope before invoking external policy.
    const auto scope = requested;
    auto launcher_slot = std::move(launcher_input);
    auto candidate = std::move(candidate_input);
    const auto self = process_handle();
    Handle launcher = duplicate(actual_launcher, PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE);
    Handle event = duplicate(actual_enable, SYNCHRONIZE);
    DWORD session{};
    if (!self || !launcher || !event || actual_launcher == actual_enable
        || !ProcessIdToSessionId(GetCurrentProcessId(), &session) || !session
        || !current(cutoff, check, context)) return {};
    const auto issuer = launcher_slot.corroborate_inherited(launcher.value, Role::launcher, session);
    const auto owner = candidate.corroborate_inherited(self.value, Role::desktop, session);
    if (!issuer || !owner || issuer->pid == owner->pid || issuer->creation > owner->creation ||
        !current(cutoff, check, context) ||
        !trusted_.matches(launcher.value, actual_enable, launcher_slot, candidate, scope, cutoff)
        || !current(cutoff, check, context)) return {};
    HANDLE waiters[] {launcher.value, event.value}; // issuer death wins simultaneous signal.
    while (current(cutoff, check, context)) {
        switch (WaitForMultipleObjects(2, waiters, FALSE, 5)) {
        case WAIT_TIMEOUT: break;
        case WAIT_OBJECT_0 + 1:
            if (launcher_slot.corroborate_inherited(launcher.value, Role::launcher, session) != issuer ||
                candidate.corroborate_inherited(self.value, Role::desktop, session) != owner ||
                !trusted_.matches(launcher.value, actual_enable, launcher_slot, candidate, scope, cutoff)
                || !current(cutoff, check, context)) return {};
            return EnabledDesktop{std::move(launcher), std::move(event), std::move(launcher_slot), std::move(candidate),
                *issuer, *owner, scope, cutoff};
        default: return {};
        }
    }
    return {};
}
}

extern "C" bool ps_update_desktop_consume_enable(pressense::bootstrap::EnabledDesktop* proof,
    const pressense::bootstrap::ReadyScope* exact, pressense::bootstrap::ReadyCurrent current,
    void* context) noexcept {
    return proof && exact && current && proof->consume(*exact, current, context);
}
