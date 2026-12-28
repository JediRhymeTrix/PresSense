#include "update_desktop_owner_abi_windows.hpp"
#include <algorithm>
#include <atomic>
#include <string>

namespace pressense::bootstrap {
namespace {
struct Locked {
    SRWLOCK& value;
    ~Locked() { ReleaseSRWLockExclusive(&value); }
};
struct Owner final {
    DesktopContinuation holder;
    std::unique_ptr<DesktopOwnerCheckAuthority> check;
    SRWLOCK operations = SRWLOCK_INIT;
    // Only the final OS ACK and closing use this lock. No external
    // authority callback, holder destructor or operation lock runs here.
    SRWLOCK effect = SRWLOCK_INIT;
    std::atomic_bool live{true};
    std::wstring canonical_profile;
    bool enable_attempted{};

    Owner(DesktopContinuation&& receipt, std::unique_ptr<DesktopOwnerCheckAuthority> input) noexcept :
        holder(std::move(receipt)), check(std::move(input)) {}
    bool current() noexcept {
        return live.load() && check && holder.current() &&
            check->matches(holder.launcher_identity(), holder.desktop_identity(), view()) &&
            holder.current() && live.load();
    }
    DesktopOwnerView view() const noexcept {
        return {holder.ready_scope(), holder.enrollment_generation(), holder.original_cutoff()};
    }
};
SRWLOCK slot_lock = SRWLOCK_INIT;
std::shared_ptr<Owner> slot;
enum class State { empty, checking, pending, acquired, closed };
State state = State::empty;

template<typename T, bool discard_after_drop = true, typename F> T invoke(void* token, F operation) noexcept {
    if (!token) return {};
    std::shared_ptr<Owner> owned;
    {
        AcquireSRWLockExclusive(&slot_lock);
        Locked lock{slot_lock};
        if (state != State::acquired || !slot || slot.get() != token) return {};
        owned = slot;
    }
    if (!TryAcquireSRWLockExclusive(&owned->operations)) return {};
    Locked lock{owned->operations};
    if (!owned->current()) return {};
    const auto result = operation(*owned);
    return !discard_after_drop || owned->live.load() ? result : T{};
}
}

bool DesktopOwnerIngress::publish(DesktopContinuation&& holder,
    std::unique_ptr<DesktopOwnerCheckAuthority> check) noexcept {
    try {
        auto proposed = std::make_shared<Owner>(std::move(holder), std::move(check));
        {
            AcquireSRWLockExclusive(&slot_lock);
            Locked lock{slot_lock};
            if (state != State::empty) return false;
            state = State::checking;
        }
        const bool approved = proposed->holder.ready_for_transfer() && proposed->current()
            && proposed->holder.profile_path(proposed->canonical_profile)
            && !proposed->canonical_profile.empty() && proposed->canonical_profile.size() < 32768u
            && proposed->canonical_profile.find(L'\0') == std::wstring::npos && proposed->current();
        AcquireSRWLockExclusive(&slot_lock);
        Locked lock{slot_lock};
        if (state != State::checking) return false;
        if (!approved) { state = State::closed; return false; }
        slot = std::move(proposed);
        state = State::pending;
        return true;
    } catch (...) { return false; }
}
}

using namespace pressense::bootstrap;
extern "C" void* ps_update_desktop_acquire_owner() noexcept {
    std::shared_ptr<Owner> acquired;
    {
        AcquireSRWLockExclusive(&slot_lock);
        Locked lock{slot_lock};
        if (state == State::acquired || state == State::closed) return nullptr;
        if (state != State::pending || !slot) { state = State::closed; return nullptr; }
        acquired = slot;
        state = State::acquired;
    }
    auto* const token = acquired.get();
    if (invoke<bool>(token, [](Owner&) noexcept { return true; })) return token;
    ps_update_desktop_release_owner(token);
    return nullptr;
}

extern "C" void ps_update_desktop_release_owner(void* token) noexcept {
    if (!token) return;
    std::shared_ptr<Owner> release;
    {
        AcquireSRWLockExclusive(&slot_lock);
        Locked lock{slot_lock};
        if (state != State::acquired || !slot || slot.get() != token) return;
        AcquireSRWLockExclusive(&slot->effect);
        {
            Locked barrier{slot->effect};
            slot->live.store(false);
        }
        state = State::closed;
        release = std::move(slot);
    }
}

extern "C" bool ps_update_desktop_owner_read(void* token, DesktopOwnerView* view) noexcept {
    if (!view) return false;
    DesktopOwnerView exact{};
    if (!invoke<bool>(token, [&](Owner& owner) noexcept { exact = owner.view(); return true; })) return false;
    *view = exact;
    return true;
}
extern "C" bool ps_update_desktop_owner_current(void* token) noexcept {
    return invoke<bool>(token, [](Owner&) noexcept { return true; });
}
extern "C" bool ps_update_desktop_owner_enable(void* token, const ReadyScope* expected) noexcept {
    if (!expected) return false;
    const auto exact = *expected;
    return invoke<bool>(token, [&](Owner& owner) noexcept {
        return !std::exchange(owner.enable_attempted, true) && owner.view().ready == exact
            && owner.holder.consume_enable() && owner.current();
    });
}
extern "C" std::uint32_t ps_update_desktop_owner_profile(void* token, wchar_t* out,
    std::uint32_t capacity) noexcept {
    if (!out || !capacity || capacity > 32768u) return 0;
    std::wstring path;
    const auto size = invoke<std::uint32_t>(token, [&](Owner& owner) noexcept -> std::uint32_t {
        if (!owner.holder.profile_path(path) || path != owner.canonical_profile || path.size() >= capacity
            || path.find(L'\0') != std::wstring::npos || !owner.current()) return 0;
        return static_cast<std::uint32_t>(path.size());
    });
    if (size) { std::copy_n(path.data(), size, out); out[size] = L'\0'; }
    return size;
}
extern "C" bool ps_update_desktop_owner_check_current(void* token) noexcept {
    return invoke<bool>(token, [](Owner&) noexcept { return true; });
}
extern "C" bool ps_update_desktop_owner_quit_requested(void* token) noexcept {
    return invoke<bool>(token, [](Owner& owner) noexcept { return owner.holder.quit_requested(); });
}
extern "C" bool ps_update_desktop_owner_ack_quit(void* token) noexcept {
    return invoke<bool, false>(token, [token](Owner& owner) noexcept {
        auto ack = owner.holder.prepare_quit_ack();
        if (!ack || !owner.current()) return false;
#ifdef PRESSENSE_DESKTOP_OWNER_ABI_INERT_FIXTURE
        DesktopOwnerIngress::fixture_quit_effect_boundary(token, true);
#endif
        bool result{};
        {
            AcquireSRWLockExclusive(&owner.effect);
            Locked barrier{owner.effect};
            // The only kernel effect here is non-callback and bounded.
            result = owner.live.load() && ack->signal();
        }
#ifdef PRESSENSE_DESKTOP_OWNER_ABI_INERT_FIXTURE
        DesktopOwnerIngress::fixture_quit_effect_boundary(token, false);
#endif
        // Once the kernel really signaled, subsequent closure does not
        // rewrite that result as a misleading failure.
        return result;
    });
}
