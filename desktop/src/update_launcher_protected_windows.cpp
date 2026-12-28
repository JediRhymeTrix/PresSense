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
    InheritedActiveOwner(ProtectedActiveOwner&& owner, ActiveOwnerContinue next,
        std::shared_ptr<void> context) noexcept
        : owner_(std::move(owner)), next_(next), context_(std::move(context)) {}
    LauncherRole role() const noexcept override { return LauncherRole::active_slot; }
    std::uint64_t original_cutoff() const noexcept override { return owner_.cutoff(); }
    bool current() const noexcept override { return owner_.current(); }
    LauncherExit first_enrollment() noexcept override { return LauncherExit::denied; }
    LauncherExit active_slot() noexcept override {
        if (!next_ || !context_) return LauncherExit::denied;
        auto launched = owner_.launch_once();
        if (!launched) return LauncherExit::denied;
        const auto still_authorized = [](void* opaque) noexcept {
            return static_cast<ProtectedActiveOwner*>(opaque)->current();
        };
        // Check again after native launch, and let the continuation fence each
        // effect against this same retained owner, not a renewed timeout.
        if (!still_authorized(&owner_)) return LauncherExit::fenced;
        const auto result = next_(*launched, owner_.job(), owner_.installation(), context_.get(),
            still_authorized, &owner_);
        return still_authorized(&owner_) ? result : LauncherExit::fenced;
    }
    LauncherExit recovery() noexcept override { return LauncherExit::denied; }
private:
    ProtectedActiveOwner owner_;
    ActiveOwnerContinue next_{};
    std::shared_ptr<void> context_;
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

std::optional<EnrollmentChannel> ProtectedActiveOwner::launch_once() noexcept {
    if (std::exchange(started_, true) || !current()) return {};
    // A dangling/unsettled presend or terminal receipt never triggers normal
    // startup. Recovery must be authorized separately with the exact journal.
    if (!managed_reservation_clear(installation_) || !current()) return {};
    return EnrollmentChannel::launch_authorized(installation_, job_.value, scope_, cutoff_,
        current_, context_.get(), *authority_);
}

std::optional<ProtectedSuccessorAttempt> ProtectedActiveOwner::activate_successor(
    const HeldInstallation& destination, Handle&& candidate_job, AcceptedInstall& received,
    SuccessorJournalAuthority& durable, const Plan& proposed, const EnrollmentScope& successor) noexcept {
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
        || !until || until > cutoff_ || !received.current() || !current()) return {};
    ProtectedSuccessorAttempt result(std::move(candidate_job));
    auto gate = ManagedEnableGate::create();
    auto pipes = ReadyPipe::create();
    if (!gate || !pipes) return result;
    const auto still = [](void* context) noexcept {
        return static_cast<ProtectedActiveOwner*>(context)->current();
    };
    struct Transaction final : OwnerAuthority {
        ProtectedActiveOwner& owner;
        const HeldInstallation& destination;
        const Plan& plan;
        const EnrollmentScope& scope;
        std::uint64_t cutoff;
        SuccessorJournalAuthority& durable;
        ProtectedSuccessorAttempt& result;
        ReadyPipe& pipes;
        ManagedEnableGate& gate;
        std::optional<ReadyObservation> ready;
        Transaction(ProtectedActiveOwner& owner_in, const HeldInstallation& dest, const Plan& exact,
            const EnrollmentScope& enroll, std::uint64_t until, SuccessorJournalAuthority& backing,
            ProtectedSuccessorAttempt& out, ReadyPipe& p, ManagedEnableGate& g) noexcept :
            owner(owner_in), destination(dest), plan(exact), scope(enroll), cutoff(until),
            durable(backing), result(out), pipes(p), gate(g) {}
        static bool current(void* context) noexcept {
            auto& tx = *static_cast<Transaction*>(context);
            return GetTickCount64() < tx.cutoff && tx.owner.current()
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
                result.job_.value, scope, cutoff, current, this, *owner.authority_, pipes, gate, expected, ready);
            if (!child || !ready) return false;
            result.channel_.emplace(std::move(*child));
            return current(this) && ready->same_live_child(result.channel_->desktop_process(), expected)
                && durable.retain_exact_ready(plan, *ready, result.channel_->desktop_process()) && current(this);
        }
        bool candidate_retired(const Plan& exact) noexcept override {
            return exact == plan && !result.channel_ && reap_failed_enrollment_launch()
                && durable.candidate_retired(plan);
        }
        bool corroborate_durable_ready(const Plan& exact) noexcept override {
            const ReadyScope expected{scope.install, scope.slot, scope.build, scope.profile, plan.consent_generation};
            return exact == plan && result.channel_ && ready
                && ready->same_live_child(result.channel_->desktop_process(), expected)
                && durable.corroborate_durable_ready(plan);
        }
        bool prior_pair_and_profile_safe(const Plan& exact) noexcept override {
            return exact == plan && durable.prior_pair_and_profile_safe(plan);
        }
    } tx(*this, destination, plan, next, until, durable, result, *pipes, *gate);
    result.outcome_ = gate->promote_received(installation_, destination, tx, plan, received, tx.ready, still, this);
    return result;
}

bool publish_protected_active_owner(ProtectedActiveOwner&& owner, ActiveOwnerContinue run,
    std::shared_ptr<void> context) noexcept {
    try {
        if (!run || !context || !owner.current()) return false;
        auto proposed = std::make_unique<InheritedActiveOwner>(std::move(owner), run, std::move(context));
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
std::unique_ptr<LauncherIngress> acquire_protected_launcher_ingress() noexcept {
    AcquireSRWLockExclusive(&slot_lock);
    closed = true;
    auto selected = std::move(pending);
    ReleaseSRWLockExclusive(&slot_lock);
    return selected;
}
}
