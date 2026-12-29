#include "update_disposable_candidate_windows.hpp"
#include "update_launcher_ingress_windows.hpp"
#include "update_initial_issuer_windows.hpp"
#include "update_owner_enable_windows.hpp"
#include "update_disposable_broker_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#include "update_disposable_startup_transport_windows.hpp"
#include <utility>
#include <algorithm>
#include <atomic>

namespace pressense::bootstrap {
namespace {
bool same_directory_file(const HeldInstallation& a,const HeldInstallation& b) noexcept {
    FILE_ID_INFO first{},second{};
    return GetFileInformationByHandleEx(a.held_directory(),FileIdInfo,&first,sizeof(first))
        && GetFileInformationByHandleEx(b.held_directory(),FileIdInfo,&second,sizeof(second))
        && first.VolumeSerialNumber && first.VolumeSerialNumber==second.VolumeSerialNumber
        && std::any_of(std::begin(first.FileId.Identifier),std::end(first.FileId.Identifier),[](auto v){return v!=0;})
        && std::equal(std::begin(first.FileId.Identifier),std::end(first.FileId.Identifier),
            std::begin(second.FileId.Identifier));
}
class InheritedFirstEnrollment final : public LauncherIngress {
public:
    InheritedFirstEnrollment(InitialIssuerAdmission&& issuer, FirstInstallSubject subject,
        EnrollmentCurrent current, FirstEnrollmentContinue next, std::shared_ptr<void> context) noexcept
        : issuer_(std::move(issuer)), subject_(subject), current_(current), next_(next), context_(std::move(context)) {}
    LauncherRole role() const noexcept override { return LauncherRole::first_enrollment; }
    std::uint64_t original_cutoff() const noexcept override { return subject_.release.original_cutoff; }
    bool current() const noexcept override {
        return current_ && GetTickCount64() < original_cutoff()
            && current_(context_.get()) && GetTickCount64() < original_cutoff();
    }
    LauncherExit first_enrollment() noexcept override {
        if (!current() || !consume_authenticated_first_installer(issuer_, subject_, current_, context_.get())
            || !next_ || !issuer_.still_current(subject_, current_, context_.get())) return LauncherExit::denied;
        const auto still_authorized = [](void* opaque) noexcept {
            auto& exact = *static_cast<InheritedFirstEnrollment*>(opaque);
            return exact.issuer_.still_current(exact.subject_, exact.current_, exact.context_.get());
        };
        const auto result = next_(context_.get(), still_authorized, this);
        return still_authorized(this) ? result : LauncherExit::fenced;
    }
    LauncherExit active_slot() noexcept override { return LauncherExit::denied; }
    LauncherExit recovery() noexcept override { return LauncherExit::denied; }
private:
    InitialIssuerAdmission issuer_;
    FirstInstallSubject subject_;
    EnrollmentCurrent current_{};
    FirstEnrollmentContinue next_{};
    std::shared_ptr<void> context_;
};
class InheritedActiveOwner final : public LauncherIngress {
public:
    InheritedActiveOwner(ProtectedActiveOwner&& owner,HeldInstallation&& prior,Plan plan,
        std::shared_ptr<CommittedActiveAuthority> durable,ActiveOwnerContinue next,
        std::shared_ptr<void> context) noexcept
        : owner_(std::move(owner)), previous_(std::move(prior)), plan_(plan),
          durable_(std::move(durable)), next_(next), context_(std::move(context)) {}
    LauncherRole role() const noexcept override { return LauncherRole::active_slot; }
    std::uint64_t original_cutoff() const noexcept override { return owner_.cutoff(); }
    bool current() const noexcept override {
        return durable_ && owner_.committed_context_current(previous_,plan_,*durable_);
    }
    LauncherExit first_enrollment() noexcept override { return LauncherExit::denied; }
    LauncherExit active_slot() noexcept override {
        if (!next_ || !context_ || !durable_) return LauncherExit::denied;
        auto launched = owner_.launch_once(previous_,plan_,*durable_);
        if (!launched) return owner_.active_fenced() ? LauncherExit::fenced : LauncherExit::denied;
        struct ActiveLease {
            InheritedActiveOwner& owner;
            HANDLE exact_process;
            static bool current(void* raw) noexcept {
                auto& lease=*static_cast<ActiveLease*>(raw);
                return lease.owner.current() && lease.owner.owner_.active_recovery_current(lease.exact_process);
            }
        } active{*this,launched->desktop_process()};
        if(!ActiveLease::current(&active))return LauncherExit::fenced;
        const auto result=next_(*launched,owner_.job(),owner_.installation(),context_.get(),
            ActiveLease::current,&active);
        return ActiveLease::current(&active)?result:LauncherExit::fenced;
    }
    LauncherExit recovery() noexcept override { return LauncherExit::denied; }
private:
    ProtectedActiveOwner owner_;
    HeldInstallation previous_;
    Plan plan_;
    std::shared_ptr<CommittedActiveAuthority> durable_;
    ActiveOwnerContinue next_{};
    std::shared_ptr<void> context_;
};
LauncherExit finish_retained_runtime_action(ProtectedActiveOwner& owner,EnrollmentChannel& channel,
    CommittedRuntimeDecision decision,LauncherRuntimeCustodian& runtime) noexcept {
    if(decision.status==CommittedRuntimeWait::naturally_retired && !decision.install){
        DWORD exit{};
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting{};
        const auto desktop=channel.desktop_process();
        return desktop && WaitForSingleObject(desktop,0)==WAIT_OBJECT_0 && GetExitCodeProcess(desktop,&exit) && !exit
            && QueryInformationJobObject(owner.job(),JobObjectBasicAccountingInformation,
                &accounting,sizeof(accounting),nullptr) && accounting.ActiveProcesses==0
            ? LauncherExit::completed:LauncherExit::fenced;
    }
    if(decision.status!=CommittedRuntimeWait::exact_action || !decision.install || !decision.install->original)
        return LauncherExit::fenced;
    auto& work=*decision.install;
    const auto ticket=work.original_install;
    auto attempt=owner.run_committed_update_once(channel,work.destination,std::move(work.new_job),
        *work.original,ticket,work.plan,work.successor,work.previous_helper.value,work.profile_pin.value,
        work.canonical_profile);
    const auto enabled=attempt && attempt->outcome()==Activation::enabled;
    const auto confirmed=runtime.retain_and_confirm(std::move(attempt),ticket);
    return enabled && confirmed ? LauncherExit::completed : LauncherExit::fenced;
}

class InheritedFirstRuntime final : public LauncherIngress {
public:
    InheritedFirstRuntime(ProtectedActiveOwner&& owner,const FirstInstallSubject& subject,
        std::shared_ptr<FirstActiveAuthority> original,std::shared_ptr<FirstLauncherRuntime> runtime) noexcept
        : owner_(std::move(owner)),subject_(subject),original_(std::move(original)),runtime_(std::move(runtime)) {}
    LauncherRole role() const noexcept override {return LauncherRole::active_slot;}
    std::uint64_t original_cutoff() const noexcept override {return owner_.cutoff();}
    bool current() const noexcept override {
        return original_ && runtime_ && owner_.current()
            && original_->matches_retired_first(subject_,owner_.installation(),owner_.cutoff()) && owner_.current();
    }
    LauncherExit first_enrollment() noexcept override {return LauncherExit::denied;}
    LauncherExit recovery() noexcept override {return LauncherExit::denied;}
    LauncherExit active_slot() noexcept override {
        if(!current())return LauncherExit::denied;
        auto channel=owner_.launch_first_once(subject_,*original_);
        if(!channel)return owner_.active_fenced()?LauncherExit::fenced:LauncherExit::denied;
        const auto desktop=channel->desktop_process();
        if(!desktop || !owner_.active_recovery_current(desktop))return LauncherExit::fenced;
        return finish_retained_runtime_action(owner_,*channel,
            runtime_->wait_first_once(owner_.installation(),desktop,owner_.job(),subject_),*runtime_);
    }
private:
    ProtectedActiveOwner owner_;
    FirstInstallSubject subject_;
    std::shared_ptr<FirstActiveAuthority> original_;
    std::shared_ptr<FirstLauncherRuntime> runtime_;
};

class InheritedCommittedRuntime final : public LauncherIngress {
public:
    InheritedCommittedRuntime(ProtectedActiveOwner&& owner,HeldInstallation&& historical,const Plan& plan,
        std::shared_ptr<CommittedActiveAuthority> original,std::shared_ptr<CommittedLauncherRuntime> runtime) noexcept
        : owner_(std::move(owner)), historical_(std::move(historical)), boot_(plan),
          original_(std::move(original)), runtime_(std::move(runtime)) {}
    LauncherRole role() const noexcept override { return LauncherRole::active_slot; }
    std::uint64_t original_cutoff() const noexcept override { return owner_.cutoff(); }
    bool current() const noexcept override {
        return original_ && runtime_ && owner_.committed_context_current(historical_,boot_,*original_);
    }
    LauncherExit first_enrollment() noexcept override {return LauncherExit::denied;}
    LauncherExit recovery() noexcept override {return LauncherExit::denied;}
    LauncherExit active_slot() noexcept override {
        if(!current())return LauncherExit::denied;
        auto launched=owner_.launch_once(historical_,boot_,*original_);
        if(!launched)return owner_.active_fenced()?LauncherExit::fenced:LauncherExit::denied;
        const auto desktop=launched->desktop_process();
        if(!desktop || !owner_.active_recovery_current(desktop))return LauncherExit::fenced;
        // The one-shot startup is complete. Only a separately measured
        // supervisor's own held runtime/action evidence can continue.
        return finish_retained_runtime_action(owner_,*launched,
            runtime_->wait_once(owner_.installation(),desktop,owner_.job(),boot_),*runtime_);
    }
private:
    ProtectedActiveOwner owner_;
    HeldInstallation historical_;
    Plan boot_;
    std::shared_ptr<CommittedActiveAuthority> original_;
    std::shared_ptr<CommittedLauncherRuntime> runtime_;
};

class InheritedDisposable final : public LauncherIngress {
public:
    struct Lifetime final {
        std::shared_ptr<void> lease;
        std::shared_ptr<const HeldInstallation> tools, launcher;
        Handle issuer, self, job;
        ChildIdentity issuer_id{}, self_id{};
        std::uint64_t cutoff{};
        EnrollmentCurrent original{};

        static bool current(void* ptr) noexcept {
            const auto& x=*static_cast<Lifetime*>(ptr);
            if (!x.kernel_current() || !x.original(x.lease.get())) return false;
            return x.kernel_current();
        }

        bool kernel_current() const noexcept {
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION counts{};
            BOOL in_job=FALSE, issuer_in_job=TRUE;
            constexpr DWORD flags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            return lease && original && tools && launcher && issuer && self && job
                && self_id.pid==GetCurrentProcessId() && issuer_id.pid!=self_id.pid
                && issuer_id.session==self_id.session && cutoff && GetTickCount64()<cutoff
                && QueryInformationJobObject(job.value,JobObjectExtendedLimitInformation,&policy,sizeof(policy),nullptr)
                && policy.BasicLimitInformation.LimitFlags==flags
                && policy.BasicLimitInformation.ActiveProcessLimit==1
                && IsProcessInJob(self.value,job.value,&in_job) && in_job
                && IsProcessInJob(issuer.value,job.value,&issuer_in_job) && !issuer_in_job
                && QueryInformationJobObject(job.value,JobObjectBasicAccountingInformation,&counts,sizeof(counts),nullptr)
                && counts.TotalProcesses==1 && counts.ActiveProcesses==1
                && launcher->corroborate_inherited(self.value,Role::launcher,self_id.session)==self_id
                && tools->corroborate_inherited(issuer.value,Role::launcher,issuer_id.session)==issuer_id
                && GetTickCount64()<cutoff;
        }
    };

    InheritedDisposable(DisposableBrokerInputs in,std::shared_ptr<Lifetime> held) noexcept :
        inputs_(std::move(in)), held_(std::move(held)) {}

    LauncherRole role() const noexcept override { return LauncherRole::disposable; }
    std::uint64_t original_cutoff() const noexcept override { return inputs_.observations.scope.original_cutoff; }
    bool current() const noexcept override { return held_ && Lifetime::current(held_.get()); }
    std::optional<LauncherExit> disposable() noexcept override {
        if (!current()) return LauncherExit::denied;
        const auto original=inputs_.observations.scope;
        auto activation=inputs_.activation;
        const auto outcome=broker_.run_received_once(std::move(inputs_));
        if (outcome==DisposableLaunchExit::private_transaction_completed && current())
            return LauncherExit::completed;
        if (outcome==DisposableLaunchExit::private_precommit_reverted && activation && current()) {
            auto exact=activation->take_observed_reverted_once(original,Lifetime::current,held_.get());
            if (exact && exact->matches_original(original) && current() && exact->matches_original(original))
                return LauncherExit::disposable_precommit_reverted;
            return LauncherExit::fenced;
        }
        return outcome==DisposableLaunchExit::denied ? LauncherExit::denied : LauncherExit::fenced;
    }
    LauncherExit first_enrollment() noexcept override { return LauncherExit::denied; }
    LauncherExit active_slot() noexcept override { return LauncherExit::denied; }
    LauncherExit recovery() noexcept override { return LauncherExit::denied; }
private:
    DisposableBrokerInputs inputs_;
    std::shared_ptr<Lifetime> held_;
    DisposableBroker broker_;
};
// Protected startup is private to a process. A deny at entry closes the
// reservation just like a consumed positive, so it cannot be revived.
SRWLOCK slot_lock = SRWLOCK_INIT;
std::unique_ptr<LauncherIngress> pending;
bool closed{};
std::atomic_flag disposable_publish_attempted;
}

ProtectedActiveOwner::ProtectedActiveOwner(HeldInstallation&& installation, Handle&& job,
    EnrollmentScope scope, std::uint64_t cutoff, std::shared_ptr<EnrollmentStartupAuthority> authority,
    EnrollmentCurrent current, std::shared_ptr<void> context) noexcept
    : installation_(std::move(installation)), job_(std::move(job)), scope_(scope), cutoff_(cutoff),
      authority_(std::move(authority)), current_(current), context_(std::move(context)) {}

bool ProtectedActiveOwner::current() const noexcept {
    return job_ && authority_ && context_ && current_ && GetTickCount64() < cutoff_
        && current_(context_.get()) && GetTickCount64() < cutoff_;
}

std::optional<ProtectedActiveOwner> ProtectedActiveOwner::authorize(HeldInstallation&& installation,
    Handle&& job, const EnrollmentScope& proposed, std::uint64_t cutoff,
    std::shared_ptr<EnrollmentStartupAuthority> authority, EnrollmentCurrent check,
    std::shared_ptr<void> context) noexcept {
    const auto scope = proposed;
    ProtectedActiveOwner staged(std::move(installation), std::move(job), scope, cutoff,
        std::move(authority), check, std::move(context));
    if (!staged.current() || !staged.installation_.unchanged()) return {};
    const auto process = GetCurrentProcess();
    Handle self;
    if (!DuplicateHandle(process, process, process, &self.value,
            PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE, 0)
        || !staged.authority_->authenticate_launcher(self.value, staged.installation_, scope, cutoff)
        || !staged.current()) return {};
    return staged;
}

bool ProtectedActiveOwner::committed_context_current(const HeldInstallation& previous,
    const Plan& plan,CommittedActiveAuthority& durable) const noexcept {
    return current() && durable.matches_active(previous,installation_,plan,scope_,cutoff_) && current();
}

bool ProtectedActiveOwner::active_recovery_current(HANDLE exact_process) noexcept {
    return active_recovery_ && current() && active_recovery_->matches(exact_process,job_.value,scope_,cutoff_) && current();
}

std::optional<EnrollmentChannel> ProtectedActiveOwner::launch_once(const HeldInstallation& previous,
    const Plan& requested,CommittedActiveAuthority& durable) noexcept {
    const auto plan=requested;
    if(std::exchange(started_,true) || !current() || !scope_.generation || !plan.consent_generation
        || plan.installation!=scope_.install || plan.next_slot!=scope_.slot || plan.approved_release!=scope_.build
        || plan.previous_profile!=scope_.profile || same_directory_file(previous,installation_))return {};
    struct Lease {
        ProtectedActiveOwner& owner;
        const HeldInstallation& previous;
        const Plan& plan;
        CommittedActiveAuthority& durable;
        static bool live(void* raw) noexcept {
            auto& s=*static_cast<Lease*>(raw);
            return s.owner.committed_context_current(s.previous,s.plan,s.durable);
        }
    } lease{*this,previous,plan,durable};
    if(!Lease::live(&lease) || !managed_reservation_clear(installation_)
        || lookup_local(previous,installation_,durable,plan)!=Slot::candidate || !Lease::live(&lease))return {};
    // Verify this exact active image is the durable adoption, not an
    // ordinary clean slot, stale candidate, or replayed prior approval.
    const auto adopted=repin_adopted(previous,installation_.pinned_inventory(),plan);
    if(!adopted || !same_directory_file(*adopted,installation_) || !Lease::live(&lease))return {};
    auto gate=ManagedEnableGate::create();
    auto pipes=ReadyPipe::create();
    std::optional<ReadyObservation> ready;
    if(!gate || !pipes || !Lease::live(&lease))return {};
    const ReadyScope exact{scope_.install,scope_.slot,scope_.build,scope_.profile,plan.consent_generation};
    auto retirement=EnrollmentChannel::ActiveRetirement::none;
    auto child=EnrollmentChannel::launch_normal_same_slot_paired(installation_,job_.value,scope_,cutoff_,
        Lease::live,&lease,*authority_,*pipes,*gate,exact,ready,retirement);
    if(!child){
        active_fenced_=retirement==EnrollmentChannel::ActiveRetirement::pending;
        return {};
    }
    const auto actual=child->desktop_process();
    if(ready && ready->same_live_child(actual,exact) && Lease::live(&lease))
        active_recovery_=durable.retain_active_for_recovery(actual,job_.value,*ready,exact,scope_,cutoff_);
    struct EnableLease {
        Lease& lease;
        HANDLE process;
        const ReadyScope& exact;
        static bool live(void* raw) noexcept {
            auto& x=*static_cast<EnableLease*>(raw);
            auto& owner=x.lease.owner;
            return Lease::live(&x.lease)&&owner.active_recovery_current(x.process)
                &&owner.active_recovery_->consumed_ack_endpoint_current(x.process,owner.job_.value,
                    x.exact,owner.scope_,x.lease.plan,owner.cutoff_)
                &&owner.active_recovery_current(x.process);
        }
    } enable_lease{lease,actual,exact};
    // No effect without the independent original recovery supervisor
    // retaining exact child/Job across a possible launcher exit.
    bool effect_attempted{};
    if(!ready || !EnableLease::live(&enable_lease)
        || !gate->enable_committed(previous,installation_,durable,plan,*ready,EnableLease::live,&enable_lease,&effect_attempted)){
        // Retire only the exact supervised child before any signal attempt.
        // Post-effect ambiguity is not refusal and never authorizes a new
        // startup. Retain actual channel/Job for the fenced owner lifetime.
        if(!effect_attempted && child->retire_unenabled_active_pair())return {};
        active_fenced_=true;
        fenced_active_.emplace(std::move(*child));
        return {};
    }
    // The native Enable transaction and writer lock are finished. A
    // kernel signal is not proof the Desktop consumed it. The independent
    // recovery owner must corroborate the exact activated session before
    // exposing the normal runtime; no early/alternate success or reap.
    const auto retained=[&]() noexcept {return Lease::live(&lease)&&active_recovery_current(actual);};
    const auto activated=retained()
        ? active_recovery_->acknowledge_consumed_committed(actual,job_.value,exact,scope_,plan,cutoff_)
        : std::nullopt;
    const auto observed=activated&&retained()
        ? installation_.corroborate_inherited(actual,Role::desktop,activated->desktop.session) : std::nullopt;
    if(!activated||!observed||*observed!=activated->desktop||activated->enrolled!=scope_
        ||activated->ready!=exact||activated->original_cutoff!=cutoff_
        ||!activated->session_epoch||!activated->original_profile_revision||!activated->original_focus_epoch
        ||!ready->same_live_child(actual,exact)||!retained()){
        active_fenced_=true;
        fenced_active_.emplace(std::move(*child));
        return {};
    }
    return child;
}

std::optional<EnrollmentChannel> ProtectedActiveOwner::launch_first_once(const FirstInstallSubject& requested,
    FirstActiveAuthority& durable) noexcept {
    const auto exact=requested;
    if(std::exchange(started_,true) || !current() || exact.enrollment!=scope_
        || exact.release.channel!=2 || exact.release.flavor!=1 || !exact.release.consent
        || !managed_install_scope_shape(exact.release)
        || exact.inventory!=installation_.pinned_inventory())return {};
    struct Lease final {
        ProtectedActiveOwner& owner;
        const FirstInstallSubject& exact;
        FirstActiveAuthority& durable;
        static bool live(void* raw) noexcept {
            auto& x=*static_cast<Lease*>(raw);
            return x.owner.current() && x.owner.installation_.unchanged()
                && x.durable.matches_retired_first(x.exact,x.owner.installation_,x.owner.cutoff_)
                && x.owner.current();
        }
    } lease{*this,exact,durable};
    if(!Lease::live(&lease) || !managed_reservation_clear(installation_) || !Lease::live(&lease))return {};
    auto gate=ManagedEnableGate::create();
    auto pipes=ReadyPipe::create();
    std::optional<ReadyObservation> ready;
    if(!gate || !pipes || !Lease::live(&lease))return {};
    const ReadyScope want{scope_.install,scope_.slot,scope_.build,scope_.profile,exact.release.consent};
    auto retirement=EnrollmentChannel::ActiveRetirement::none;
    auto child=EnrollmentChannel::launch_normal_same_slot_paired(installation_,job_.value,scope_,cutoff_,
        Lease::live,&lease,*authority_,*pipes,*gate,want,ready,retirement);
    if(!child){
        active_fenced_=retirement==EnrollmentChannel::ActiveRetirement::pending;
        return {};
    }
    const auto observed=child->desktop_process();
    if(ready && ready->same_live_child(observed,want) && Lease::live(&lease))
        active_recovery_=durable.retain_first_active_recovery(exact,observed,job_.value,*ready,want,cutoff_);
    struct HeldEnable final {
        Lease& lease;
        HANDLE desktop;
        static bool live(void* raw) noexcept {
            auto& x=*static_cast<HeldEnable*>(raw);
            return Lease::live(&x.lease) && x.lease.owner.active_recovery_current(x.desktop);
        }
    } held{lease,observed};
    bool effect_attempted{};
    if(!ready || !HeldEnable::live(&held)
        || !gate->enable_authenticated_first(installation_,exact,durable,*ready,cutoff_,HeldEnable::live,&held,&effect_attempted)){
        if(!effect_attempted && child->retire_unenabled_active_pair())return {};
        active_fenced_=true;
        fenced_active_.emplace(std::move(*child));
        return {};
    }
    return child;
}

std::optional<ProtectedSuccessorAttempt> ProtectedActiveOwner::activate_successor(
    const HeldInstallation& destination, Handle&& candidate_job, AcceptedInstall& received,
    SuccessorJournalAuthority& durable, const Plan& proposed, const EnrollmentScope& successor) noexcept {
    if (!authority_ || !current() || received.cutoff()>cutoff_) return {};
    const auto current_startup=[](void* raw) noexcept {
        return static_cast<ProtectedActiveOwner*>(raw)->current();
    };
    return activate_scoped_successor(destination,std::move(candidate_job),received,durable,proposed,successor,
        *authority_,current_startup,this,nullptr);
}

std::optional<ProtectedSuccessorAttempt> ProtectedActiveOwner::run_committed_update_once(
    EnrollmentChannel& channel,const HeldInstallation& destination,Handle&& candidate_job,
    CommittedSuccessorAuthority& original,const InstallScope& request,const Plan& proposed,
    const EnrollmentScope& successor,HANDLE previous_helper,HANDLE profile_pin,const std::wstring& canonical_profile) noexcept {
    const auto ticket=request;
    const auto plan=proposed;
    const auto next=successor;
    if (!started_ || successor_attempted_ || !active_recovery_ || !candidate_job || !profile_pin || canonical_profile.empty()
        || !same_enable_object(channel.job_.value,job_.value) || channel.scope_!=scope_
        || channel.used_ || !managed_install_scope_shape(ticket) || !same_enable_object(candidate_job.value,candidate_job.value)
        || same_enable_object(candidate_job.value,job_.value) || plan.installation!=scope_.install
        || plan.previous_slot!=scope_.slot || plan.previous_profile!=scope_.profile
        || plan.consent_generation!=ticket.consent || next.install!=plan.installation || next.slot!=plan.next_slot
        || next.profile!=plan.previous_profile || next.build!=plan.approved_release || next.generation<=scope_.generation)
        return {};
    struct Action {
        ProtectedActiveOwner& owner;
        CommittedSuccessorAuthority& original;
        const InstallScope& ticket;
        const Plan& plan;
        AcceptedInstall* accepted{};
        static bool current(void* raw) noexcept {
            auto& a=*static_cast<Action*>(raw);
            const auto until=a.accepted?a.accepted->cutoff():a.ticket.original_cutoff;
            if (!until || until>a.ticket.original_cutoff || GetTickCount64()>=until
                || !a.owner.installation_.unchanged()) return false;
            const auto proven=a.accepted
                ? a.accepted->current() && a.accepted->held_prior_job_is(a.owner.job_.value)
                    && a.original.matches_original_action(a.owner.installation_,a.owner.job_.value,
                        a.owner.scope_,*a.accepted,a.plan,until)
                : a.original.matches_pending_action(a.owner.installation_,a.owner.job_.value,
                        a.owner.scope_,a.ticket,a.plan,until);
            return proven && GetTickCount64()<until;
        }
    } action{*this,original,ticket,plan};
    if(!Action::current(&action))return {};
    auto fence=[&](Handle&& writer) noexcept -> std::optional<ProtectedSuccessorAttempt> {
        successor_attempted_=true;
        active_fenced_=true;
        ProtectedSuccessorAttempt f(std::move(candidate_job));
        f.outcome_=Activation::fenced;
        f.fenced_writer_=std::move(writer);
        return f;
    };
    auto accepted=channel.receive_held_for_adoption(installation_,destination.pinned_inventory(),plan,ticket,
        ticket.original_cutoff,Action::current,&action);
    // A consumed endpoint could already have a durable reservation. Preserve
    // the owner and exact candidate scope rather than replay on ambiguity.
    if (!accepted || !accepted->candidate_pinned(destination))return fence(Handle{});
    action.accepted=&*accepted;
    if (!Action::current(&action))return fence(Handle{});
    auto writer=channel.retire_previous(*accepted,installation_,destination,previous_helper,profile_pin,
        canonical_profile,Action::current,&action);
    if (!writer)return fence(Handle{});
    if (!Action::current(&action) || !original.retain_retired_writer(*writer,*accepted,plan) || *writer)
        return fence(std::move(*writer));
    auto result=activate_committed_successor(destination,std::move(candidate_job),*accepted,original,plan,next);
    if(!result)return fence(Handle{});
    return result;
}

std::optional<ProtectedSuccessorAttempt> ProtectedActiveOwner::activate_committed_successor(
    const HeldInstallation& destination,Handle&& candidate_job,AcceptedInstall& received,
    CommittedSuccessorAuthority& durable,const Plan& proposed,const EnrollmentScope& successor) noexcept {
    if (!active_recovery_ || !job_ || !received.held_prior_job_is(job_.value)) return {};
    const auto plan=proposed;
    struct OriginalAction final {
        ProtectedActiveOwner& owner;
        AcceptedInstall& received;
        CommittedSuccessorAuthority& durable;
        const Plan& plan;
        const std::uint64_t cutoff;
        static bool current(void* raw) noexcept {
            auto& in=*static_cast<OriginalAction*>(raw);
            const auto before=GetTickCount64();
            return in.cutoff && before<in.cutoff && in.received.current()
                && in.received.cutoff()==in.cutoff && in.received.held_prior_job_is(in.owner.job_.value)
                && in.owner.installation_.unchanged()
                && in.durable.matches_original_action(in.owner.installation_,in.owner.job_.value,
                    in.owner.scope_,in.received,in.plan,in.cutoff)
                && in.received.current() && GetTickCount64()<in.cutoff;
        }
    } origin{*this,received,durable,plan,received.cutoff()};
    // The accepted action and original corroboration survive actual old
    // Desktop retirement. The startup Enable is not an action permit.
    return activate_scoped_successor(destination,std::move(candidate_job),received,durable,plan,successor,
        durable,OriginalAction::current,&origin,&durable);
}

std::optional<ProtectedSuccessorAttempt> ProtectedActiveOwner::activate_scoped_successor(
    const HeldInstallation& destination,Handle&& candidate_job,AcceptedInstall& received,
    SuccessorJournalAuthority& durable,const Plan& proposed,const EnrollmentScope& successor,
    EnrollmentStartupAuthority& target_authority,EnrollmentCurrent live_original,void* action_context,CommittedSuccessorAuthority* native_recovery) noexcept {
    const auto plan = proposed;
    const auto next = successor;
    const auto ticket = received.ticket();
    const auto until = received.cutoff();
    if (!started_ || std::exchange(successor_attempted_, true) || !candidate_job
        || !same_enable_object(candidate_job.value, candidate_job.value)
        || same_enable_object(candidate_job.value, job_.value)
        || received.enrollment() != scope_ || !received.candidate_pinned(destination)
        || !next.generation || next.generation <= scope_.generation
        || plan.installation != scope_.install || plan.previous_slot != scope_.slot
        || plan.previous_profile != scope_.profile || next.install != plan.installation
        || next.slot != plan.next_slot || next.build != plan.approved_release
        || next.profile != plan.previous_profile || plan.consent_generation != ticket.consent
        || !until || !received.current() || !live_original || !action_context || !live_original(action_context)) return {};
    ProtectedSuccessorAttempt result(std::move(candidate_job));
    auto gate = ManagedEnableGate::create();
    auto pipes = ReadyPipe::create();
    if (!gate || !pipes) return result;
    struct Transaction final : OwnerAuthority {
        ProtectedActiveOwner& owner;
        const HeldInstallation& destination;
        const Plan& plan;
        const EnrollmentScope& scope;
        std::uint64_t cutoff;
        SuccessorJournalAuthority& durable;
        EnrollmentStartupAuthority& enrolled_authority;
        EnrollmentCurrent action_current;
        void* action_context;
        CommittedSuccessorAuthority* native_recovery;
        ProtectedSuccessorAttempt& result;
        ReadyPipe& pipes;
        ManagedEnableGate& gate;
        std::optional<ReadyObservation> ready;
        Transaction(ProtectedActiveOwner& owner_in, const HeldInstallation& dest, const Plan& exact,
            const EnrollmentScope& enroll, std::uint64_t until, SuccessorJournalAuthority& backing,
            EnrollmentStartupAuthority& authority,EnrollmentCurrent still,void* context,CommittedSuccessorAuthority* recovery,
            ProtectedSuccessorAttempt& out, ReadyPipe& p, ManagedEnableGate& g) noexcept :
            owner(owner_in), destination(dest), plan(exact), scope(enroll), cutoff(until),
            durable(backing), enrolled_authority(authority), action_current(still), action_context(context), native_recovery(recovery),
            result(out), pipes(p), gate(g) {}
        static bool current(void* context) noexcept {
            auto& tx = *static_cast<Transaction*>(context);
            return GetTickCount64() < tx.cutoff && tx.action_current(tx.action_context)
                && tx.durable.exact_current_scope(tx.plan) && GetTickCount64() < tx.cutoff;
        }
        bool exact_current_scope(const Plan& exact) noexcept override {
            return plan == exact && current(this);
        }
        bool old_owner_effects_and_writer_quiesced(const Plan& exact) noexcept override {
            return exact == plan && durable.old_owner_effects_and_writer_quiesced(plan);
        }
        bool same_profile_revision(const Plan& exact) noexcept override {
            return exact == plan && durable.same_profile_revision(plan);
        }
        bool start_and_observe_exact_candidate_ready(const Plan& exact) noexcept override {
            if (exact != plan || result.channel_ || ready || !current(this)
                || !old_owner_effects_and_writer_quiesced(plan) || !same_profile_revision(plan)) return false;
            const ReadyScope expected{scope.install, scope.slot, scope.build, scope.profile, plan.consent_generation};
            auto child = EnrollmentChannel::launch_paired_authorized(owner.installation_, destination,
                result.job_.value,scope,cutoff,current,this,enrolled_authority,pipes,gate,expected,ready,
                native_recovery!=nullptr);
            if (!child || !ready) return false;
            result.channel_.emplace(std::move(*child));
            const auto desktop=result.channel_->desktop_process();
            return current(this) && ready->same_live_child(desktop,expected)
                && (!native_recovery || native_recovery->retains_exact_candidate(plan,*ready,desktop,result.job_.value,cutoff))
                && durable.retain_exact_ready(plan,*ready,desktop) && current(this);
        }
        bool candidate_retired(const Plan& exact) noexcept override {
            return exact == plan && !result.channel_ && reap_failed_enrollment_launch()
                && durable.candidate_retired(plan);
        }
        bool corroborate_durable_ready(const Plan& exact) noexcept override {
            const ReadyScope expected{scope.install, scope.slot, scope.build, scope.profile, plan.consent_generation};
            return exact == plan && result.channel_ && ready
                && ready->same_live_child(result.channel_->desktop_process(),expected)
                && (!native_recovery || native_recovery->retains_exact_candidate(plan,*ready,
                    result.channel_->desktop_process(),result.job_.value,cutoff))
                && durable.corroborate_durable_ready(plan);
        }
        bool prior_pair_and_profile_safe(const Plan& exact) noexcept override {
            return exact == plan && durable.prior_pair_and_profile_safe(plan);
        }
    } tx(*this,destination,plan,next,until,durable,target_authority,live_original,action_context,native_recovery,result,*pipes,*gate);
    result.outcome_ = gate->promote_received(installation_,destination,tx,plan,received,tx.ready,live_original,action_context);
    return result;
}

bool publish_protected_active_owner(ProtectedActiveOwner&& owner,HeldInstallation&& previous,
    const Plan& plan,std::shared_ptr<CommittedActiveAuthority> durable,ActiveOwnerContinue run,
    std::shared_ptr<void> context) noexcept {
    try {
        if (!run || !context || !durable || !owner.current() || !previous.unchanged()) return false;
        auto proposed=std::make_unique<InheritedActiveOwner>(std::move(owner),std::move(previous),plan,
            std::move(durable),run,std::move(context));
        AcquireSRWLockExclusive(&slot_lock);
        const bool installed = !closed && !pending;
        if (installed) pending = std::move(proposed);
        ReleaseSRWLockExclusive(&slot_lock);
        return installed;
    } catch (...) { return false; }
}

bool publish_protected_first_enrollment(InitialIssuerAdmission&& issuer, const FirstInstallSubject& requested,
    EnrollmentCurrent current, FirstEnrollmentContinue next, std::shared_ptr<void> context) noexcept {
    const auto exact = requested;
    if (!context) return false;
    try {
        auto proposed = std::make_unique<InheritedFirstEnrollment>(std::move(issuer), exact, current, next, std::move(context));
        if (!next || !proposed->current() || exact.release.channel != 2) return false;
        AcquireSRWLockExclusive(&slot_lock);
        const bool installed = !closed && !pending;
        if (installed) pending = std::move(proposed);
        ReleaseSRWLockExclusive(&slot_lock);
        return installed;
    } catch (...) { return false; }
}

bool publish_protected_disposable_startup(DisposableBrokerInputs inputs,
    std::shared_ptr<const HeldInstallation> launcher,Handle job,const ReceivedDisposableStartup& startup) noexcept {
    try {
        if (disposable_publish_attempted.test_and_set() || !standard_interactive_token() || !launcher || !job || !inputs.issuer_tools || !inputs.issuer || !inputs.ingress
            || !inputs.current || !inputs.protection) return false;
        auto held=std::make_shared<InheritedDisposable::Lifetime>();
        const auto self=GetCurrentProcess();
        if (!DuplicateHandle(self,self,self,&held->self.value,
                PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,0)
            || !DuplicateHandle(self,inputs.issuer.value,self,&held->issuer.value,
                PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,0)) return false;
        STARTUPINFOW inherited{};
        inherited.cb=sizeof(inherited);
        GetStartupInfoW(&inherited);
        DWORD flags{}, boot_flags{},job_flags{},issuer_flags{};
        ULONG server{};
        if (!(inherited.dwFlags&STARTF_USESTDHANDLES)
            || !GetHandleInformation(inherited.hStdInput,&boot_flags) || !(boot_flags&HANDLE_FLAG_INHERIT)
            || !GetHandleInformation(inherited.hStdOutput,&job_flags) || !(job_flags&HANDLE_FLAG_INHERIT)
            || !GetHandleInformation(inherited.hStdError,&issuer_flags) || !(issuer_flags&HANDLE_FLAG_INHERIT)
            || !GetHandleInformation(job.value,&flags) || (flags&HANDLE_FLAG_INHERIT)
            || !same_enable_object(inherited.hStdOutput,job.value)
            || !same_enable_object(inherited.hStdError,held->issuer.value)
            || !GetNamedPipeServerProcessId(inherited.hStdInput,&server) || server!=inputs.exact_issuer.pid)
            return false;
        const auto& scope=inputs.observations.scope;
        held->self_id={scope.pid,scope.session,scope.creation};
        held->issuer_id=inputs.exact_issuer;
        held->cutoff=(std::min)(scope.original_cutoff, inputs.wrapper_cap);
        held->original=inputs.current;
        held->lease=std::move(inputs.protection);
        held->job=std::move(job);
        held->tools=inputs.issuer_tools;
        held->launcher=std::move(launcher);
        if (!inputs.ingress->identifies(held->issuer_id,scope.challenge,scope.original_cutoff)
            || !measured_disposable_first_images(*held->tools,inputs.verifier.value)
            || !held->kernel_current()
            || HeldInstallation::digest_held_regular(held->launcher->image(Role::launcher))!=inputs.observations.launcher
            || !same_enable_object(held->launcher->image(Role::launcher),inputs.launcher_image.value)) return false;
        if (!inputs.previous || !inputs.candidate || !disposable_ingress::matches(
            startup.scope,scope,held->cutoff,GetTickCount64())
            || !matches_disposable_stage(startup.stage,{inputs.scratch_root.value,inputs.previous->held_directory(),
                inputs.candidate->held_directory(),inputs.profile.value,inputs.installed_root.value,
                inputs.installed_profile.value,inputs.launcher_image.value,inputs.catalog.value,inputs.verifier.value})
            || !InheritedDisposable::Lifetime::current(held.get())) return false;
        inputs.current=InheritedDisposable::Lifetime::current;
        inputs.protection=held;
        auto proposed=std::make_unique<InheritedDisposable>(std::move(inputs),std::move(held));
        AcquireSRWLockExclusive(&slot_lock);
        const bool installed=!closed && !pending;
        if (installed) pending=std::move(proposed);
        ReleaseSRWLockExclusive(&slot_lock);
        return installed;
    } catch (...) { return false; }
}
bool publish_first_launcher_runtime(ProtectedActiveOwner&& owner,const FirstInstallSubject& subject,
    std::shared_ptr<FirstActiveAuthority> original,std::shared_ptr<FirstLauncherRuntime> runtime) noexcept {
    try {
        if(!original || !runtime)return false;
        auto proposed=std::make_unique<InheritedFirstRuntime>(std::move(owner),subject,
            std::move(original),std::move(runtime));
        if(!proposed->current())return false;
        AcquireSRWLockExclusive(&slot_lock);
        const bool installed=!closed && !pending;
        if(installed)pending=std::move(proposed);
        ReleaseSRWLockExclusive(&slot_lock);
        return installed;
    }catch(...){return false;}
}

bool publish_committed_launcher_runtime(ProtectedActiveOwner&& owner,HeldInstallation&& historical,
    const Plan& plan,std::shared_ptr<CommittedActiveAuthority> original,
    std::shared_ptr<CommittedLauncherRuntime> runtime) noexcept {
    try {
        if(!original || !runtime || !owner.committed_context_current(historical,plan,*original)
            || !historical.unchanged())return false;
        auto proposed=std::make_unique<InheritedCommittedRuntime>(std::move(owner),std::move(historical),
            plan,std::move(original),std::move(runtime));
        if(!proposed->current())return false;
        AcquireSRWLockExclusive(&slot_lock);
        const bool installed=!closed && !pending;
        if(installed)pending=std::move(proposed);
        ReleaseSRWLockExclusive(&slot_lock);
        return installed;
    }catch(...){return false;}
}

std::unique_ptr<LauncherIngress> acquire_protected_launcher_ingress() noexcept {
    AcquireSRWLockExclusive(&slot_lock);
    closed = true;
    auto selected = std::move(pending);
    ReleaseSRWLockExclusive(&slot_lock);
    return selected;
}
}
