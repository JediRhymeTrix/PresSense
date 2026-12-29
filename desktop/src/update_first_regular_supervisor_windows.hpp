#pragma once
#include "update_committed_launcher_bootstrap_windows.hpp"
#include "update_supervised_stock_first_windows.hpp"

namespace pressense::bootstrap {

struct IndependentFirstRegularGrant final {
    EnrollmentScope enrolled{};
    std::uint64_t fresh_cutoff{};
    Digest challenge{};
};

class RegisteredRegularFirst {
public:
    RegisteredRegularFirst(const RegisteredRegularFirst&)=delete;
    virtual ~RegisteredRegularFirst()=default;
    // Exact new launcher AND its independently retained authority Job must
    // stay fenced if this supervisor temporarily loses delivery or custody.
    virtual bool same_parked_original(HANDLE process,HANDLE job,const ChildIdentity&,
        const IndependentFirstRegularGrant&) noexcept=0;
    // Check real regular Desktop's post-Enable acknowledgment, not merely
    // successful launcher creation or a caller's "started" marker.
    virtual bool read_exact_actual_takeover(HANDLE launcher,HANDLE job,const ChildIdentity&,
        const IndependentFirstRegularGrant&) noexcept=0;
protected:
    RegisteredRegularFirst()=default;
};
class OriginalFirstRegularController {
public:
    virtual ~OriginalFirstRegularController()=default;
    // The originating authority validates the original FIRST receipt and
    // separately issues exactly one fresh regular bootstrap lease.
    virtual bool permits_before_park(const ObservedFirstAcknowledgment&,const IndependentFirstRegularGrant&) noexcept=0;
    virtual std::unique_ptr<RegisteredRegularFirst> register_while_parked(
        HANDLE exact_launcher,HANDLE exact_job,const ChildIdentity&,
        const ObservedFirstAcknowledgment&,const IndependentFirstRegularGrant&) noexcept=0;
};
enum class FirstRegularEffect { fenced, confirmed };
struct FirstRegularExecution final {
    ObservedFirstAcknowledgment retired_first;
    std::unique_ptr<RegisteredRegularFirst> independent;
    Handle new_launcher, exact_authority_job;
    ChildIdentity launcher_identity{};
    IndependentFirstRegularGrant grant{};
    FirstRegularEffect effect{FirstRegularEffect::fenced};
};
// Invoked only by the outside protected supervisor after natural FIRST
// retirement. Creates no new policy. Once resumed, even uncertainty returns
// exact custody and never authorizes a fallback or retry.
std::optional<FirstRegularExecution> launch_regular_first_under_supervision(
    ObservedFirstAcknowledgment&&,const IndependentFirstRegularGrant&,OriginalFirstRegularController&) noexcept;
class AwardedRegularFirstHandoff : public OriginalFirstRegularController {
public:
    // Independent authority approves a short new regular bootstrap from the
    // actual retired original. Never silently exchange/reuse its old cutoff.
    virtual std::optional<IndependentFirstRegularGrant> approve_actual_retirement(
        const RetiredSupervisedStockFirst&) noexcept=0;
};
struct FirstEnrollmentRuntimeResult final {
    SupervisedStockFirstRequest independently_retained_first;
    std::unique_ptr<RegisteredStockOriginal> protected_first_record;
    FirstRegularExecution regular;
};
std::optional<FirstEnrollmentRuntimeResult> run_protected_first_to_regular_once(
    SupervisedStockFirstRequest&&,AwardedStockOriginController&,AwardedRegularFirstHandoff&) noexcept;
}