#include "update_disposable_candidate_windows.hpp"
#include <algorithm>

namespace pressense::bootstrap {
std::shared_ptr<DisposableCandidateActivation> DisposableCandidateActivation::prepare(
    std::shared_ptr<EnrollmentStartupAuthority> authority,std::uint64_t generation,
    std::shared_ptr<Role6CandidateObserverClient> observer) noexcept {
    try {
        if (!authority || !generation) return {};
        return std::shared_ptr<DisposableCandidateActivation>(
            new DisposableCandidateActivation(std::move(authority),generation,std::move(observer)));
    } catch (...) { return {}; }
}

bool DisposableCandidateActivation::attach_commissioned_observer_once(
    std::shared_ptr<Role6CandidateObserverClient> observer) noexcept {
#if !defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
    (void)observer;return false;
#else
    if(!observer||observer_||spent_||launch_attempted_||rollback_attempted_) return false;
    observer_=std::move(observer);
    return true;
#endif
}
Activation DisposableCandidateActivation::promote_once(const ApprovedDisposableCapsule& signed_scope,
    const HeldInstallation& previous,const HeldInstallation& candidate,
    OwnerAuthority& prior,EnrollmentCurrent check,void* context) noexcept {
    if (std::exchange(spent_,true) || !authority_ || !observer_ || !generation_ || !check || !context
        || !signed_scope.still_current() || !check(context) || !signed_scope.still_current()) return Activation::refused;
    original_grant_=signed_scope.signed_material_digests()[0];
    const auto cutoff=signed_scope.original_cutoff();
    const auto plan=signed_scope.binding().plan;
    const EnrollmentScope enrolled{plan.installation,plan.next_slot,plan.approved_release,plan.previous_profile,generation_};
    const ReadyScope expected{plan.installation,plan.next_slot,plan.approved_release,plan.previous_profile,plan.consent_generation};
    job_=Handle{CreateJobObjectW(nullptr,nullptr)};
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    limits.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit=1;
    auto gate=ManagedEnableGate::create();
    auto ready=ReadyPipe::create();
    if (!job_ || !SetInformationJobObject(job_.value,JobObjectExtendedLimitInformation,&limits,sizeof(limits))
        || !gate || !ready) return Activation::refused;
    gate_.emplace(std::move(*gate));
    struct Trial final : OwnerAuthority {
        DisposableCandidateActivation& run;
        const ApprovedDisposableCapsule& approved;
        const HeldInstallation& previous;
        const HeldInstallation& candidate;
        OwnerAuthority& prior;
        const Plan& plan;
        const EnrollmentScope& enrolled;
        const ReadyScope& ready_scope;
        ReadyPipe& pipes;
        std::uint64_t cutoff;
        EnrollmentCurrent check;
        void* context;
        Trial(DisposableCandidateActivation& r,const ApprovedDisposableCapsule& a,const HeldInstallation& p,
            const HeldInstallation& c,OwnerAuthority& owner,const Plan& transaction,const EnrollmentScope& e,
            const ReadyScope& expected,ReadyPipe& pipe,std::uint64_t end,EnrollmentCurrent guard,void* ctx) noexcept :
            run(r),approved(a),previous(p),candidate(c),prior(owner),plan(transaction),enrolled(e),
            ready_scope(expected),pipes(pipe),cutoff(end),check(guard),context(ctx) {}
        static bool current(void* pointer) noexcept {
            const auto& t=*static_cast<Trial*>(pointer);
            return t.approved.still_current() && t.check(t.context) && t.approved.still_current();
        }
        bool exact_current_scope(const Plan& p) noexcept override {
            return p==plan && current(this) && prior.exact_current_scope(p) && current(this);
        }
        bool old_owner_effects_and_writer_quiesced(const Plan& p) noexcept override {
            return p==plan && current(this) && prior.old_owner_effects_and_writer_quiesced(p) && current(this);
        }
        bool same_profile_revision(const Plan& p) noexcept override {
            return p==plan && current(this) && prior.same_profile_revision(p) && current(this);
        }
        bool start_and_observe_exact_candidate_ready(const Plan& p) noexcept override {
            if (p!=plan || std::exchange(run.launch_attempted_,true) || !old_owner_effects_and_writer_quiesced(p)
                || !same_profile_revision(p)) return false;
            const auto native_startup=(std::min)(cutoff,GetTickCount64()+5000);
            auto launched=EnrollmentChannel::launch_disposable_paired_authorized(approved,previous,candidate,run.job_.value,enrolled,
                native_startup,current,this,*run.authority_,pipes,*run.gate_,ready_scope,run.ready_,run.retired_,*run.observer_);
            if (!launched || !run.ready_) return false;
            run.channel_.emplace(std::move(*launched));
            return current(this) && run.ready_->same_live_child(run.channel_->desktop_process(),ready_scope);
        }
        bool candidate_retired(const Plan& p) noexcept override {
            return p==plan && current(this) && prior.candidate_retired(p) && current(this);
        }
        bool corroborate_durable_ready(const Plan& p) noexcept override {
            return p==plan && current(this) && run.channel_ && run.ready_
                && run.ready_->same_live_child(run.channel_->desktop_process(),ready_scope) && current(this);
        }
        bool prior_pair_and_profile_safe(const Plan& p) noexcept override {
            return p==plan && current(this) && prior.prior_pair_and_profile_safe(p) && current(this);
        }
    } trial(*this,signed_scope,previous,candidate,prior,plan,enrolled,expected,*ready,cutoff,check,context);
    // Real held adoption mapping, durable Commit and the exact native
    // Enable event are evaluated by the same guard. No unguarded fallback.
    result_=gate_->promote_and_enable(previous,candidate,trial,plan,ready_,Trial::current,&trial);
    return *result_;
}
bool DisposableCandidateActivation::corroborate_held_ready(const ApprovedDisposableCapsule& signed_scope) const noexcept {
    if (original_grant_==Digest{} || original_grant_!=signed_scope.signed_material_digests()[0]
        || !signed_scope.still_current() || !ready_ || !channel_) return false;
    const auto& p=signed_scope.binding().plan;
    const ReadyScope scope{p.installation,p.next_slot,p.approved_release,p.previous_profile,p.consent_generation};
    return ready_->same_live_child(channel_->desktop_process(),scope) && signed_scope.still_current();
}
bool DisposableCandidateActivation::recover_precommit_once(const ApprovedDisposableCapsule& approved,
    const HeldInstallation& previous,const HeldInstallation& staged,OwnerAuthority& owner,
    HANDLE scratch,HANDLE profile,HANDLE excluded_root,HANDLE excluded_profile,
    EnrollmentCurrent owner_current,void* original) noexcept {
    if (std::exchange(rollback_attempted_,true) || result_!=Activation::fenced || !launch_attempted_
        || ready_ || channel_ || !retired_ || !job_ || !owner_current || !original
        || !approved.still_current() || !owner_current(original) || !approved.still_current()) return false;
    // Snapshot only the authenticated scope. The retained TerminalRetirement
    // must corroborate the launched candidate's actual birth and exact empty
    // singleton Job, not an external owner's retirement flag.
    class RecoveryOwner final : public OwnerAuthority {
    public:
        RecoveryOwner(const ApprovedDisposableCapsule& c,const HeldInstallation& next,OwnerAuthority& owner,
            const TerminalRetirement& retired,EnrollmentCurrent current,void* token) noexcept :
            approved(c),candidate(next),prior(owner),terminal(retired),check(current),original(token) {}
        static bool current(void* raw) noexcept {
            const auto& self=*static_cast<const RecoveryOwner*>(raw);
            return self.approved.still_current() && self.check(self.original) && self.approved.still_current();
        }
        bool exact_current_scope(const Plan& p) noexcept override {
            return p==approved.binding().plan && current(this) && prior.exact_current_scope(p) && current(this);
        }
        bool old_owner_effects_and_writer_quiesced(const Plan& p) noexcept override {
            return exact_current_scope(p) && prior.old_owner_effects_and_writer_quiesced(p) && current(this);
        }
        bool same_profile_revision(const Plan& p) noexcept override {
            return exact_current_scope(p) && prior.same_profile_revision(p) && current(this);
        }
        bool start_and_observe_exact_candidate_ready(const Plan&) noexcept override {return false;}
        bool candidate_retired(const Plan& p) noexcept override {
            return exact_current_scope(p)
                && terminal.retired_disposable_candidate(candidate,terminal.identity(),approved.original_cutoff()).has_value()
                && current(this);
        }
        bool corroborate_durable_ready(const Plan& p) noexcept override {
            // Preserve a positive/uncertain prior Ready result as a fence.
            return !exact_current_scope(p) || prior.corroborate_durable_ready(p) || !current(this);
        }
        bool prior_pair_and_profile_safe(const Plan& p) noexcept override {
            return exact_current_scope(p) && prior.prior_pair_and_profile_safe(p) && current(this);
        }
    private:
        const ApprovedDisposableCapsule& approved;
        const HeldInstallation& candidate;
        OwnerAuthority& prior;
        const TerminalRetirement& terminal;
        EnrollmentCurrent check;
        void* original;
    } guarded(approved,staged,owner,*retired_,owner_current,original);
    const auto plan=approved.binding().plan;
    if (!guarded.candidate_retired(plan) || !guarded.prior_pair_and_profile_safe(plan)
        || recover_local(previous,staged,guarded,plan)!=Outcome::rolled_back) return false;
    // Independently reread the exact durable Reverted record with the original
    // pair/profile, installed exclusions and candidate retirement still held.
    auto observed=observe_disposable_reverted(approved,previous,staged,scratch,profile,excluded_root,excluded_profile,
        guarded,*retired_,retired_->identity(),RecoveryOwner::current,&guarded);
    if (!observed || !RecoveryOwner::current(&guarded)) return false;
    reverted_.emplace(std::move(*observed));
    return true;
}

std::optional<DisposableRevertedObservation> DisposableCandidateActivation::take_observed_reverted_once(
    const disposable_ingress::Scope& scope,EnrollmentCurrent current,void* context) noexcept {
    if (std::exchange(rollback_taken_,true) || !reverted_ || !current || !context
        || !reverted_->matches_original(scope) || !current(context) || !reverted_->matches_original(scope)) return {};
    auto observed=std::move(reverted_);
    reverted_.reset();
    return observed;
}
}
