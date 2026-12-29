#include "update_desktop_owner_abi_windows.hpp"
#include "update_active_broker_windows.hpp"
#include <algorithm>
#include <atomic>
#include <new>
#include <string>

namespace pressense::bootstrap {
namespace {
struct Locked {
    SRWLOCK& value;
    ~Locked() { ReleaseSRWLockExclusive(&value); }
};
bool source_identity(HANDLE file, bool directory, FILE_ID_INFO& identity) noexcept {
    FILE_ATTRIBUTE_TAG_INFO info{};
    return file && file != INVALID_HANDLE_VALUE && GetFileType(file) == FILE_TYPE_DISK
        && GetFileInformationByHandleEx(file, FileAttributeTagInfo, &info, sizeof(info))
        && !(info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)
        && bool(info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY) == directory
        && GetFileInformationByHandleEx(file, FileIdInfo, &identity, sizeof(identity))
        && identity.VolumeSerialNumber
        && std::any_of(std::begin(identity.FileId.Identifier), std::end(identity.FileId.Identifier),
            [](auto byte) noexcept { return byte != 0; });
}

bool same_file(const FILE_ID_INFO& first, const FILE_ID_INFO& second) noexcept {
    return first.VolumeSerialNumber == second.VolumeSerialNumber
        && std::memcmp(first.FileId.Identifier, second.FileId.Identifier, sizeof(first.FileId.Identifier)) == 0;
}

bool read_duplicate(HANDLE source, bool directory, Handle& copy, FILE_ID_INFO& exact) noexcept {
    if (!source_identity(source, directory, exact)) return false;
    const auto self = GetCurrentProcess();
    // Duplicate in-process and narrow access. Inheritance, writing, deleting,
    // ownership/ACL change, and passing arbitrary process targets are absent.
    const DWORD rights = directory ? FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE : FILE_GENERIC_READ;
    if (!DuplicateHandle(self, source, self, &copy.value, rights, FALSE, 0)) return false;
    FILE_ID_INFO result{};
    return source_identity(copy.value, directory, result) && same_file(exact, result);
}

struct Owner final {
    DesktopContinuation holder;
    std::unique_ptr<DesktopOwnerCheckAuthority> check;
    std::unique_ptr<DesktopStageAuthority> stage;
    std::unique_ptr<DesktopActiveSessionAuthority> active;
    std::unique_ptr<NormalEnableReceiptPipe> committed_ack;
    SRWLOCK operations = SRWLOCK_INIT;
    // Only the final OS ACK and closing use this lock. No external
    // authority callback, holder destructor or operation lock runs here.
    SRWLOCK effect = SRWLOCK_INIT;
    std::atomic_bool live{true};
    std::wstring canonical_profile;
    bool enable_attempted{}, enable_consumed{}, companion_attempted{};
    bool companions_transferred{}, worker_taken{}, worker_transferred{};
    std::uint64_t active_epoch{};

    Owner(DesktopContinuation&& receipt, std::unique_ptr<DesktopOwnerCheckAuthority> input,
        std::unique_ptr<DesktopStageAuthority> reserved_stages,
        std::unique_ptr<DesktopActiveSessionAuthority> supervisor,std::unique_ptr<NormalEnableReceiptPipe> receipt_channel) noexcept :
        holder(std::move(receipt)), check(std::move(input)), stage(std::move(reserved_stages)),
        active(std::move(supervisor)),committed_ack(std::move(receipt_channel)) {}
    bool check_current() noexcept {
        return live.load() && check &&
            check->matches(holder.launcher_identity(), holder.desktop_identity(), view()) && live.load();
    }
    bool current() noexcept {
        // Neither a native Ready proof nor one of Check/Submit is enough.
        // Both owned factories must corroborate the same still-live holder.
        return stage && holder.current() && check_current() && holder.stage_current(*stage) && check_current();
    }
    bool active_pending() noexcept {
        return live.load() && active &&
            active->matches_pending(holder.launcher_identity(), holder.desktop_identity(), view()) && live.load();
    }
    std::optional<std::array<Handle, 6>> take_companions() noexcept {
        if (enable_attempted || std::exchange(companion_attempted, true)
            || !holder.ready_for_transfer() || !active_pending()) return {};
        auto source = active->held_companions(holder.launcher_identity(), holder.desktop_identity(), view());
        if (!source || !active_pending()) return {};
        const std::array handles{holder.held_desktop_image(), source->tools.value, source->staging.value,
            source->metadata_artifact_verifier[0].value, source->metadata_artifact_verifier[1].value,
            source->metadata_artifact_verifier[2].value};
        std::array<Handle, 6> result;
        std::array<FILE_ID_INFO, 6> identities{};
        for (std::size_t i = 0; i < handles.size(); ++i) {
            if (!read_duplicate(handles[i], i == 1 || i == 2, result[i], identities[i])
                || identities[i].VolumeSerialNumber != identities[0].VolumeSerialNumber) return {};
            for (std::size_t j = 0; j < i; ++j) {
                if (same_file(identities[i], identities[j])) return {};
            }
        }
        if (!holder.ready_for_transfer() || !active_pending() || !current()) return {};
        companions_transferred = true;
        return result;
    }
    bool read_active(NativeActiveSessionView& observed) noexcept {
        if (!live.load() || !enable_consumed || !active) return false;
        const auto exact = view();
        NativeActiveSessionView result{};
        if (!active->read_acknowledged_active(holder.launcher_identity(), holder.desktop_identity(), exact, result)
            || !live.load() || result.abi_size != sizeof(NativeActiveSessionView) || result.abi_version != 1
            || result.install != exact.ready.install || result.slot != exact.ready.slot
            || result.build != exact.ready.build || result.profile != exact.ready.profile
            || result.enrolled_generation != exact.enrollment_generation
            || !result.session_epoch || !result.enrolled_generation || !result.profile_revision || !result.focus_epoch
            || (active_epoch && result.session_epoch != active_epoch)) return false;
        active_epoch = result.session_epoch;
        observed = result;
        return true;
    }
    DesktopOwnerView view() const noexcept {
        return {holder.ready_scope(), holder.enrollment_generation(), holder.original_cutoff()};
    }
};
SRWLOCK slot_lock = SRWLOCK_INIT;
std::shared_ptr<Owner> slot;
enum class State { empty, checking, pending, acquired, closed };
State state = State::empty;

template<typename T, bool discard_after_drop = true, bool startup = true, typename F> T invoke(void* token, F operation) noexcept {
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
    if (!owned->live.load() || (startup && !owned->current())) return {};
    auto result = operation(*owned);
    if (!discard_after_drop || owned->live.load()) return result;
    return {};
}
}

std::uint32_t DesktopOwnerIngress::prepare_before_main() noexcept {
    static std::atomic_flag attempted;
    if (attempted.test_and_set()) return 2;
    const auto finish=[](CommittedDesktopStartup& offer,ProtectedPurpose purpose) noexcept {
        return attach_managed(std::move(offer.enable),std::move(offer.enrollment),purpose,
            std::move(offer.continuation),std::move(offer.check),std::move(offer.stage),
            std::move(offer.active),std::move(offer.committed_ack))?1u:2u;
    };
    bool first_claimed=false;
    auto first=acquire_first_desktop_startup_once(first_claimed);
    if(first)return first_claimed?finish(*first,ProtectedPurpose::first):2u;
    if(first_claimed)return 2;
    bool successor_claimed=false;
    auto successor=acquire_successor_desktop_startup_once(successor_claimed);
    if(successor)return successor_claimed?finish(*successor,ProtectedPurpose::successor):2u;
    if(successor_claimed)return 2;
    auto committed=acquire_committed_desktop_startup_once();
    return committed?finish(*committed,ProtectedPurpose::committed):0u;
}

bool DesktopOwnerIngress::attach_managed(EnabledDesktop&& enable, DesktopEnrollment&& enrollment,ProtectedPurpose purpose,
    std::unique_ptr<DesktopContinuationAuthority> continuation,
    std::unique_ptr<DesktopOwnerCheckAuthority> check, std::unique_ptr<DesktopStageAuthority> stage,
    std::unique_ptr<DesktopActiveSessionAuthority> active,std::unique_ptr<NormalEnableReceiptPipe> committed_ack) noexcept {
    {
        AcquireSRWLockExclusive(&slot_lock);
        Locked lock{slot_lock};
        if (state != State::empty) return false;
        state = State::checking;
    }
    auto joined = DesktopContinuation::join(std::move(enable), std::move(enrollment), std::move(continuation));
    if (!joined || !check || !stage || !active
        || (purpose==ProtectedPurpose::committed ? (!committed_ack||!joined->matches_normal_enable_receipt(*committed_ack))
            : bool(committed_ack)) ||
        !(purpose==ProtectedPurpose::successor ? joined->successor_distinct_held_slot()
          : (purpose==ProtectedPurpose::first ? joined->first_same_slot() : joined->committed_same_slot()))) {
        AcquireSRWLockExclusive(&slot_lock);
        Locked lock{slot_lock};
        if (state == State::checking) state = State::closed;
        return false;
    }
    return publish(std::move(*joined), std::move(check), std::move(stage), std::move(active),std::move(committed_ack));
}

bool DesktopOwnerIngress::publish(DesktopContinuation&& holder,
    std::unique_ptr<DesktopOwnerCheckAuthority> check, std::unique_ptr<DesktopStageAuthority> stage,
    std::unique_ptr<DesktopActiveSessionAuthority> active,std::unique_ptr<NormalEnableReceiptPipe> committed_ack) noexcept {
    try {
        auto proposed = std::make_shared<Owner>(std::move(holder), std::move(check), std::move(stage),
            std::move(active),std::move(committed_ack));
        const bool approved = proposed->holder.ready_for_transfer() && proposed->current()
            && proposed->holder.profile_path(proposed->canonical_profile)
            && !proposed->canonical_profile.empty() && proposed->canonical_profile.size() < 32768u
            && proposed->canonical_profile.find(L'\0') == std::wstring::npos
            && proposed->active_pending() && proposed->current();
        AcquireSRWLockExclusive(&slot_lock);
        Locked lock{slot_lock};
        if (state != State::checking) return false;
        if (!approved) { state = State::closed; return false; }
        slot = std::move(proposed);
        state = State::pending;
        return true;
    } catch (...) {
        AcquireSRWLockExclusive(&slot_lock);
        Locked lock{slot_lock};
        if (state == State::checking) state = State::closed;
        return false;
    }
}
}

using namespace pressense::bootstrap;
extern "C" std::uint32_t ps_update_desktop_start_committed_owner(void** out) noexcept {
    if (!out) return 2;
    *out = nullptr;
    const auto prepared = DesktopOwnerIngress::prepare_before_main();
    if (prepared != 1) return prepared;
    std::shared_ptr<Owner> acquired;
    {
        AcquireSRWLockExclusive(&slot_lock);
        Locked lock{slot_lock};
        if (state == State::acquired || state == State::closed) return 2;
        if (state != State::pending || !slot) { state = State::closed; return 2; }
        acquired = slot;
        state = State::acquired;
    }
    auto* const token = acquired.get();
    if (invoke<bool>(token, [](Owner&) noexcept { return true; })) {
        *out = token;
        return 1;
    }
    ps_update_desktop_release_owner(token);
    return 2;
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
extern "C" void* ps_update_desktop_owner_take_broker_worker(void* token) noexcept {
    auto worker=invoke<std::unique_ptr<std::shared_ptr<RuntimeBrokerWorker>>>(token,[](Owner& owner) noexcept {
        if(owner.enable_attempted||std::exchange(owner.worker_taken,true)||!owner.active_pending()
            ||!owner.holder.ready_for_transfer())return std::unique_ptr<std::shared_ptr<RuntimeBrokerWorker>>{};
        auto held=owner.active->take_worker(owner.holder.launcher_identity(),owner.holder.desktop_identity(),owner.view());
        if(!held||!owner.active_pending()||!owner.current())return std::unique_ptr<std::shared_ptr<RuntimeBrokerWorker>>{};
        std::unique_ptr<std::shared_ptr<RuntimeBrokerWorker>> result(
            new(std::nothrow) std::shared_ptr<RuntimeBrokerWorker>(std::move(held)));
        owner.worker_transferred=bool(result);
        return result;
    });
    return worker.release();
}
extern "C" bool ps_update_desktop_owner_take_companion_files(void* token,
    DesktopRuntimeCompanionFiles* output) noexcept {
    if (!output) return false;
    auto held = invoke<std::optional<std::array<Handle, 6>>>(token,
        [](Owner& owner) noexcept { return owner.take_companions(); });
    if (!held) return false;
    *output = {std::exchange((*held)[0].value, INVALID_HANDLE_VALUE),
        std::exchange((*held)[1].value, INVALID_HANDLE_VALUE), std::exchange((*held)[2].value, INVALID_HANDLE_VALUE),
        {std::exchange((*held)[3].value, INVALID_HANDLE_VALUE), std::exchange((*held)[4].value, INVALID_HANDLE_VALUE),
            std::exchange((*held)[5].value, INVALID_HANDLE_VALUE)}};
    return true;
}
extern "C" bool ps_update_desktop_owner_active_read(void* token, NativeActiveSessionView* output) noexcept {
    if (!output) return false;
    NativeActiveSessionView view{};
    if (!invoke<bool, true, false>(token, [&](Owner& owner) noexcept { return owner.read_active(view); }))
        return false;
    *output = view;
    return true;
}
extern "C" bool ps_update_desktop_owner_active_current(void* token, const NativeActiveSessionView* expected) noexcept {
    if (!expected) return false;
    const auto exact = *expected;
    if (exact.abi_size != sizeof(NativeActiveSessionView) || exact.abi_version != 1) return false;
    return invoke<bool, true, false>(token, [&](Owner& owner) noexcept {
        NativeActiveSessionView latest{};
        return owner.read_active(latest) && latest == exact;
    });
}
extern "C" bool ps_update_desktop_owner_current(void* token) noexcept {
    return invoke<bool>(token, [](Owner&) noexcept { return true; });
}
extern "C" bool ps_update_desktop_owner_enable(void* token, const ReadyScope* expected) noexcept {
    if (!expected) return false;
    const auto exact = *expected;
    return invoke<bool>(token, [&](Owner& owner) noexcept {
        if (std::exchange(owner.enable_attempted, true) || !owner.companions_transferred || !owner.worker_transferred
            || owner.view().ready != exact
            || !owner.active_pending() || !owner.current()
            || (owner.committed_ack&&!owner.holder.matches_normal_enable_receipt(*owner.committed_ack))
            || !owner.holder.consume_enable()) return false;
        // Sole producer: the native owner really consumed Enable. Unknown
        // delivery fails closed; never permit another local attempt.
        if((owner.committed_ack&&!owner.holder.send_consumed_normal_enable(*owner.committed_ack))
            ||!owner.current())return false;
        // Do not read the durable supervisor from inside Enable. Runtime
        // readback separately requires its exact independent acknowledgment.
        owner.enable_consumed = true;
        return true;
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
extern "C" std::uint32_t ps_update_desktop_owner_submit(void* token,
    const DesktopInstallFrame* frame, const BorrowedCandidateHandles* borrowed) noexcept {
    if (!token || !frame || !borrowed) return 0;
    const auto exact = *frame;
    const auto held = *borrowed;
    if (!ps_update_desktop_validate_frame(&exact)) return 0;
    // Work only from the already acquired one-use holder, whose reservation
    // source is native authority rather than the Rust request or any path.
    // Keep uncertain after a real send even if release races with its return.
    return invoke<std::uint32_t, false>(token, [&](Owner& owner) noexcept {
        return owner.holder.submit_owned_reservation(*owner.stage, exact, held, [](void* original) noexcept {
            return static_cast<Owner*>(original)->check_current();
        }, &owner);
    });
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
