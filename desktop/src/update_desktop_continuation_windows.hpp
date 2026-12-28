#pragma once
#include "update_desktop_bridge.hpp"
#include "update_owner_enable_windows.hpp"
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
    // Only commissioned native policy can attach durable staged evidence
    // to this owner. No command data, pointer or path can supply it.
    virtual std::optional<OwnerStageReservation> take_reserved_stage(
        const ChildIdentity&, const ChildIdentity&, const EnrollmentScope&,
        const ReadyScope&, std::uint64_t) noexcept { return {}; }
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
    bool ready_for_transfer() noexcept { return !active_ && !enable_.used_ && current(); }
    bool profile_path(std::wstring& path) noexcept {
        return current() && authority_->copy_held_profile_path(path) && current();
    }
    bool consume_enable() noexcept {
        if (active_ || !current()) return false;
        active_ = enable_.consume(enable_.expected_, current_callback, this);
        return active_;
    }
    std::uint32_t submit(const DesktopInstallFrame& frame, const HeldInstallation& staged,
        const Plan& plan, const InstallScope& reserved,
        const BorrowedCandidateHandles& borrowed) noexcept {
        if (!active_ || !current() || reserved.original_cutoff != enable_.cutoff_
            || reserved.consent != enable_.expected_.consent) return 0;
        return submit_desktop_reserved(frame, enrollment_, enable_.candidate_, staged, plan,
            enrollment_.scope_, reserved, enable_.cutoff_, current_callback, this, &borrowed, &enable_.launcher_slot_);
    }
    std::uint32_t submit_owned_reservation(const DesktopInstallFrame& submitted,
        const BorrowedCandidateHandles& borrowed) noexcept {
        const auto frame = submitted;
        const auto handles = borrowed;
        if (!active_ || std::exchange(reservation_attempted_, true) || !current()) return 0;
        auto reserved = authority_->take_reserved_stage(enable_.issuer_, enable_.owner_,
            enrollment_.scope_, enable_.expected_, enable_.cutoff_);
        if (!reserved || !current() || !reserved->staged.unchanged() || !current()) return 0;
        return submit(frame, reserved->staged, reserved->plan, reserved->exact, handles);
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
