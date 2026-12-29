#pragma once
#include "update_desktop_bridge.hpp"
#include "update_owner_enable_windows.hpp"
#include "update_normal_enable_receipt_windows.hpp"
#include <algorithm>
#include <iterator>
#include <memory>
#include <utility>
#include <string>

namespace pressense::bootstrap {
// Implemented only by the commissioned protected continuation. The object
// retains its authenticated profile directory/writer lease, original consent
// and authenticated launch operation. No production default provider exists.
struct OwnerStageReservation final {
    HeldInstallation staged;
    Plan plan;
    InstallScope exact;
};

class DesktopContinuationAuthority {
public:
    virtual ~DesktopContinuationAuthority() = default;
    virtual bool current(const ChildIdentity& issuer, const ChildIdentity& desktop,
        const EnrollmentScope&, const ReadyScope&, std::uint64_t original_cutoff) noexcept = 0;
    // The commissioned implementation exports only its held canonical
    // profile path, never a request-selected path or an unowned lexical alias.
    virtual bool copy_held_profile_path(std::wstring&) noexcept { return false; }
};

// Separate from a profile-only continuation. The commissioned provider
// owns its reservation source and binds it to the same actual peer,
// native original scope and cutoff before this owner can reach Enable.
class DesktopStageAuthority {
public:
    virtual ~DesktopStageAuthority() = default;
    virtual bool matches(const ChildIdentity& launcher, const ChildIdentity& desktop,
        const EnrollmentScope&, const ReadyScope&, std::uint64_t original_cutoff) noexcept = 0;
    virtual std::optional<OwnerStageReservation> take_reserved_stage(
        const ChildIdentity&, const ChildIdentity&, const EnrollmentScope&,
        const ReadyScope&, std::uint64_t) noexcept = 0;
};

// Off-wire native compositor. Both receipts must already have been obtained
// by existing protected transports. Neither is reconstructed from a path,
// claimed PID, event, or ordinary app launch. The same instance owns Submit
// enrollment, the one-use Enable receipt and the native Quit endpoint.
class DesktopContinuation final {
public:
    DesktopContinuation(DesktopContinuation&&) noexcept = default;
    DesktopContinuation(const DesktopContinuation&) = delete;
    static std::optional<DesktopContinuation> join(EnabledDesktop&& enable,
        DesktopEnrollment&& enrollment,
        std::unique_ptr<DesktopContinuationAuthority> authority) noexcept {
        // Consume all input capabilities even on a rejected join.
        DesktopContinuation held(std::move(enable), std::move(enrollment), std::move(authority));
        if (!held.enrollment_.prior_quit_ || !held.current()) return {};
        return held;
    }
    // Normal managed restart is the already-committed same physical slot.
    // It must not consume a candidate between distinct slots.
    bool committed_same_slot() noexcept {
        return !enrollment_.is_authenticated_first() && !enrollment_.is_authenticated_successor() && ready_same_held_slot();
    }
    bool first_same_slot() noexcept {
        return enrollment_.is_authenticated_first() && ready_same_held_slot();
    }
    bool successor_distinct_held_slot() noexcept {
        if(!enrollment_.is_authenticated_successor()||enrollment_.is_authenticated_first()||!ready_for_transfer()
            ||!enable_.launcher_slot_.unchanged()||!enable_.candidate_.unchanged())return false;
        FILE_ID_INFO a{},b{};
        return GetFileInformationByHandleEx(enable_.launcher_slot_.held_directory(),FileIdInfo,&a,sizeof(a))
            && GetFileInformationByHandleEx(enable_.candidate_.held_directory(),FileIdInfo,&b,sizeof(b))
            && a.VolumeSerialNumber && b.VolumeSerialNumber
            && std::any_of(std::begin(a.FileId.Identifier),std::end(a.FileId.Identifier),[](auto v){return v!=0;})
            && std::any_of(std::begin(b.FileId.Identifier),std::end(b.FileId.Identifier),[](auto v){return v!=0;})
            && (a.VolumeSerialNumber!=b.VolumeSerialNumber
                || std::memcmp(a.FileId.Identifier,b.FileId.Identifier,sizeof(a.FileId.Identifier))!=0)
            && ready_for_transfer();
    }
    bool ready_same_held_slot() noexcept {
        const auto same_file = [](HANDLE left, HANDLE right) noexcept {
            FILE_ID_INFO a{}, b{};
            return GetFileInformationByHandleEx(left, FileIdInfo, &a, sizeof(a))
                && GetFileInformationByHandleEx(right, FileIdInfo, &b, sizeof(b))
                && a.VolumeSerialNumber != 0 && a.VolumeSerialNumber == b.VolumeSerialNumber
                && std::any_of(std::begin(a.FileId.Identifier), std::end(a.FileId.Identifier),
                    [](auto value) noexcept { return value != 0; })
                && std::memcmp(a.FileId.Identifier, b.FileId.Identifier, sizeof(a.FileId.Identifier)) == 0;
        };
        if (!ready_for_transfer()
            || !enable_.launcher_slot_.unchanged() || !enable_.candidate_.unchanged()
            || !same_file(enable_.launcher_slot_.held_directory(), enable_.candidate_.held_directory()))
            return false;
        for (unsigned index = 0; index < static_cast<unsigned>(Role::count); ++index) {
            const auto role = static_cast<Role>(index);
            if (!same_file(enable_.launcher_slot_.image(role), enable_.candidate_.image(role)))
                return false;
        }
        return ready_for_transfer();
    }
    bool current() noexcept {
        const auto& ready = enable_.expected_;
        const auto& enrolled = enrollment_.scope_;
        const auto cutoff = enable_.cutoff_;
        if (std::exchange(checking_, true)) return false;
        const auto valid = authority_ && enable_.launcher_ && enable_.gate_ && enrollment_.launcher_handle_
            && GetTickCount64() < cutoff && cutoff == enrollment_.startup_cutoff_
            && enable_.issuer_ == enrollment_.launcher_ && enable_.owner_ == enrollment_.desktop_
            && same_enable_object(enable_.launcher_.value, enrollment_.launcher_handle_.value)
            && enrolled.install == ready.install && enrolled.slot == ready.slot
            && enrolled.build == ready.build && enrolled.profile == ready.profile
            && authority_->current(enable_.issuer_, enable_.owner_, enrolled, ready, cutoff)
            && GetTickCount64() < cutoff;
        checking_ = false;
        return valid;
    }
    const ReadyScope& ready_scope() const noexcept { return enable_.expected_; }
    std::uint64_t enrollment_generation() const noexcept { return enrollment_.scope_.generation; }
    std::uint64_t original_cutoff() const noexcept { return enable_.cutoff_; }
    const ChildIdentity& launcher_identity() const noexcept { return enable_.issuer_; }
    const ChildIdentity& desktop_identity() const noexcept { return enable_.owner_; }
    HANDLE held_desktop_image() const noexcept { return enable_.candidate_.image(Role::desktop); }
    bool ready_for_transfer() noexcept { return !active_ && !enable_.used_ && current(); }
    bool profile_path(std::wstring& path) noexcept {
        return current() && authority_->copy_held_profile_path(path) && current();
    }
    bool matches_normal_enable_receipt(NormalEnableReceiptPipe& receipt) noexcept {
        return current()&&receipt.matches_desktop(enable_.issuer_,enable_.owner_,enrollment_.scope_,
            enable_.expected_,enrollment_.nonce_,enable_.gate_.value,enable_.cutoff_)&&current();
    }
    bool send_consumed_normal_enable(NormalEnableReceiptPipe& receipt) noexcept {
        return active_&&enable_.used_&&matches_normal_enable_receipt(receipt)&&receipt.send_consumed_once()&&current();
    }
    bool consume_enable() noexcept {
        if (active_ || !current()) return false;
        active_ = enable_.consume(enable_.expected_, current_callback, this);
        return active_;
    }
    bool stage_current(DesktopStageAuthority& stage) noexcept {
        return current()
            && stage.matches(enable_.issuer_, enable_.owner_, enrollment_.scope_, enable_.expected_, enable_.cutoff_)
            && current();
    }
    std::uint32_t submit_owned_reservation(DesktopStageAuthority& stage, const DesktopInstallFrame& submitted,
        const BorrowedCandidateHandles& borrowed, EnrollmentCurrent still_retained, void* retained_context) noexcept {
        // Capture both request values before invoking a live authority. All
        // pre-send checks also retain the calling owner's revocable lease.
        const auto frame = submitted;
        const auto handles = borrowed;
        struct Scope {
            DesktopContinuation& holder;
            DesktopStageAuthority& stage;
            EnrollmentCurrent retained;
            void* context;
            static bool current(void* raw) noexcept {
                auto& scope = *static_cast<Scope*>(raw);
                return scope.retained && scope.retained(scope.context)
                    && scope.holder.stage_current(scope.stage) && scope.retained(scope.context);
            }
        } scope{*this, stage, still_retained, retained_context};
        if (!active_ || std::exchange(reservation_attempted_, true) || !Scope::current(&scope)) return 0;
        auto reserved = stage.take_reserved_stage(enable_.issuer_, enable_.owner_,
            enrollment_.scope_, enable_.expected_, enable_.cutoff_);
        if (!reserved || reserved->exact.original_cutoff != enable_.cutoff_
            || reserved->exact.consent != enable_.expected_.consent
            || !Scope::current(&scope) || !reserved->staged.unchanged() || !Scope::current(&scope)) return 0;
        return submit_desktop_reserved(frame, enrollment_, enable_.candidate_, reserved->staged, reserved->plan,
            enrollment_.scope_, reserved->exact, enable_.cutoff_, Scope::current, &scope, &handles, &enable_.launcher_slot_);
    }
    bool quit_requested() noexcept {
        return active_ && current() && enrollment_.prior_quit_->requested(
            enable_.cutoff_, current_callback, this);
    }
    std::optional<PriorQuitAck> prepare_quit_ack() noexcept {
        if (!active_ || !current()) return {};
        return enrollment_.prior_quit_->prepare_ack(enable_.cutoff_, current_callback, this);
    }private:
    DesktopContinuation(EnabledDesktop&& enable, DesktopEnrollment&& enrollment,
        std::unique_ptr<DesktopContinuationAuthority> authority) noexcept :
        authority_(std::move(authority)), enable_(std::move(enable)), enrollment_(std::move(enrollment)) {}
    static bool current_callback(void* self) noexcept {
        return static_cast<DesktopContinuation*>(self)->current();
    }
    std::unique_ptr<DesktopContinuationAuthority> authority_;
    EnabledDesktop enable_;
    DesktopEnrollment enrollment_;
    bool active_{}, checking_{}, reservation_attempted_{};
};
}
