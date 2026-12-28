#include "update_initial_issuer_windows.hpp"
#include <utility>

namespace pressense::bootstrap {
namespace {
std::optional<ChildIdentity> live(HANDLE h) noexcept {
    ChildIdentity id{};
    if (WaitForSingleObject(h, 0) != WAIT_TIMEOUT) return {};
    id.pid = GetProcessId(h);
    FILETIME born{}, dead{}, kernel{}, user{};
    if (!id.pid || !ProcessIdToSessionId(id.pid, &id.session) || !id.session ||
        !GetProcessTimes(h, &born, &dead, &kernel, &user)) return {};
    id.creation = (static_cast<std::uint64_t>(born.dwHighDateTime) << 32) | born.dwLowDateTime;
    return id;
}
std::int64_t initial_issuer_now() noexcept {
    FILETIME ft{}; GetSystemTimePreciseAsFileTime(&ft);
    const auto ticks=(static_cast<std::uint64_t>(ft.dwHighDateTime)<<32)|ft.dwLowDateTime;
    constexpr std::uint64_t epoch=116444736000000000ULL;
    return ticks<epoch ? 0 : static_cast<std::int64_t>((ticks-epoch)/10000000ULL);
}
bool fresh(std::int64_t expiry) noexcept {
    const auto now=initial_issuer_now();
    return now>0 && now<expiry;
}
bool current(const FirstInstallSubject& s, EnrollmentCurrent check, void* context) noexcept {
    const auto cutoff = s.release.original_cutoff;
    return cutoff && check && GetTickCount64() < cutoff && check(context) && GetTickCount64() < cutoff;
}
}
InitialIssuerAdmission::InitialIssuerAdmission(Handle&& issuer, HeldInstallation&& target,
    ChildIdentity id, const FirstInstallSubject& subject, std::int64_t expiry) noexcept :
    issuer_(std::move(issuer)), target_(std::move(target)), identity_(id), subject_(subject), expiry_(expiry) {}

bool InitialIssuerAdmission::consume(const FirstInstallSubject& expected, EnrollmentCurrent check,
    void* context) noexcept {
    return !std::exchange(spent_,true) && still_current(expected,check,context);
}
bool InitialIssuerAdmission::still_current(const FirstInstallSubject& expected,EnrollmentCurrent check,
    void* context) const noexcept {
    if (!issuer_ || expected != subject_ || !fresh(expiry_) ||
        !current(subject_, check, context) || !target_.unchanged()) return false;
    return live(issuer_.value) == identity_ && current(subject_, check, context) && fresh(expiry_);
}
bool InitialIssuerAdmission::matches_issuer(HANDLE actual) const noexcept {
    return issuer_ && live(issuer_.value) == identity_ && live(actual) == identity_;
}
std::optional<InitialIssuerAdmission> InitialIssuerFactory::authorize_once(HANDLE actual,
    HeldInstallation&& target, const FirstInstallSubject& subject,
    EnrollmentCurrent check, void* context) noexcept {
    if (std::exchange(attempted_, true) || subject.release.channel != 2 ||
        !managed_install_scope_shape(subject.release) ||
        subject.inventory != target.pinned_inventory() ||
        !current(subject, check, context) || !target.unchanged()) return {};
    const auto self = GetCurrentProcess();
    HANDLE duplicate{};
    if (!DuplicateHandle(self, actual, self, &duplicate,
        PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE, 0)) return {};
    Handle held{duplicate};
    const auto before = live(held.value);
    DWORD local_session{};
    if (!before || !ProcessIdToSessionId(GetCurrentProcessId(), &local_session) ||
        before->session != local_session) return {};
    const auto expiry=provider_.authenticate(held.value,target,subject,subject.release.original_cutoff);
    if (!fresh(expiry) ||
        !current(subject, check, context) || !target.unchanged() ||
        live(held.value) != before || !current(subject, check, context) || !fresh(expiry)) return {};
    return InitialIssuerAdmission{std::move(held), std::move(target), *before, subject, expiry};
}
}
