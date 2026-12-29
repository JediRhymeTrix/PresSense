#include "update_pinned_initial_issuer_windows.hpp"
#include <algorithm>
#include <utility>
namespace pressense::bootstrap {
namespace {
template <typename T> bool populated(const T& a) noexcept {
    return std::any_of(a.begin(), a.end(), [](auto b){ return b != 0; });
}
std::int64_t unix_now() noexcept {
    FILETIME ft{};
    GetSystemTimePreciseAsFileTime(&ft);
    const auto ticks=(static_cast<std::uint64_t>(ft.dwHighDateTime)<<32)|ft.dwLowDateTime;
    constexpr std::uint64_t epoch=116444736000000000ULL;
    return ticks<epoch ? 0 : static_cast<std::int64_t>((ticks-epoch)/10000000ULL);
}
}
PinnedInitialIssuerProvider::PinnedInitialIssuerProvider(HeldInstallation&& tools,
    Handle&& held_verifier, const ChildIdentity& issuer, const ChildIdentity& launcher,
    const std::array<unsigned char,20>& workflow, const Digest& nonce, SupervisedAlphaRole& verifier) noexcept :
    tools_(std::move(tools)), verifier_image_(std::move(held_verifier)), issuer_(issuer), launcher_(launcher), workflow_(workflow), nonce_(nonce), verifier_(verifier) {}

std::int64_t PinnedInitialIssuerProvider::authenticate(HANDLE actual, const HeldInstallation& target,
    const FirstInstallSubject& subject, std::uint64_t cutoff) noexcept {
    if (std::exchange(attempted_,true) || !cutoff || cutoff!=subject.release.original_cutoff ||
        GetTickCount64()>=cutoff || !populated(workflow_) || !populated(nonce_) ||
        !verifier_image_ || !issuer_.session || issuer_.session!=launcher_.session || !tools_.unchanged() ||
        !target.unchanged() || target.pinned_inventory()!=subject.inventory ||
        tools_.pinned_inventory()==target.pinned_inventory()) return 0;
    Handle self{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,FALSE,GetCurrentProcessId())};
    if (!self) return 0;
    auto exact=[&] {
        return tools_.corroborate_inherited(actual,Role::launcher,issuer_.session)==issuer_ &&
           target.corroborate_inherited(self.value,Role::launcher,launcher_.session)==launcher_;
    };
    if (!exact() || GetTickCount64()>=cutoff) return 0;
    const auto proof=verifier_.verify(actual,verifier_image_.value,nonce_,cutoff);
    const auto now=unix_now();
    if (!proof || proof->subject!=subject || proof->issuer_workflow!=workflow_ ||
        proof->consent_nonce!=nonce_ || !populated(proof->statement_digest) ||
        proof->core_inventory_digest!=subject.release.catalog ||
        proof->signed_at<=0 || proof->signed_at>now || proof->expires_at<=now ||
        GetTickCount64()>=cutoff || !tools_.unchanged() || !target.unchanged() || !exact()) return 0;
    const auto final_now=unix_now();
    return final_now>=now && final_now<proof->expires_at && GetTickCount64()<cutoff ? proof->expires_at : 0;
}
}
