#include "update_committed_session_custody_windows.hpp"
#include "update_owner_enable_windows.hpp"

#include <utility>

namespace pressense::bootstrap {
namespace {
Handle read_alias(HANDLE raw, DWORD access) noexcept {
    Handle out;
    const auto self = GetCurrentProcess();
    if (!raw || !DuplicateHandle(self, raw, self, &out.value, access, FALSE, 0)) return {};
    return out;
}
bool owns_recovery_child(HANDLE job, HANDLE child, DWORD expected, bool parked) noexcept {
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    BOOL belongs{};
    constexpr auto escapes = JOB_OBJECT_LIMIT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
    if (!job || !child || !expected || WaitForSingleObject(child, 0) != WAIT_TIMEOUT
        || !QueryInformationJobObject(job, JobObjectExtendedLimitInformation, &limits, sizeof(limits), nullptr)
        || !(limits.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
        || (limits.BasicLimitInformation.LimitFlags & escapes)
        || ((limits.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_ACTIVE_PROCESS)
            && limits.BasicLimitInformation.ActiveProcessLimit <= 1)
        || GetProcessId(child) != expected || !IsProcessInJob(child, job, &belongs) || !belongs) return false;
    // The parked normal Desktop is the only process before Enable. After
    // Enable its independent owner must corroborate the same Job, but the
    // ordinary monitoring and checked helper paths may have real descendants.
    if (!parked) return true;
    JOBOBJECT_BASIC_PROCESS_ID_LIST members{};
    return QueryInformationJobObject(job, JobObjectBasicProcessIdList, &members, sizeof(members), nullptr)
        && members.NumberOfAssignedProcesses == 1 && members.NumberOfProcessIdsInList == 1
        && members.ProcessIdList[0] == expected;
}
bool fresh_bootstrap(std::uint64_t cutoff) noexcept {
    const auto now = GetTickCount64();
    return now < cutoff && cutoff - now <= 5000;
}
}

CommittedSessionCustody::CommittedSessionCustody(std::shared_ptr<OriginalCommittedSession> original,
    HeldInstallation&& supervisor_image, HeldInstallation&& launcher_image, HeldInstallation&& historical,
    HeldInstallation&& active, Handle&& self, Handle&& launcher, Handle&& desktop, Handle&& job,
    ChildIdentity supervisor_id, ChildIdentity launcher_id, ChildIdentity desktop_id,
    EnrollmentScope enrolled, Plan plan, std::uint64_t cutoff) noexcept
    : original_(std::move(original)), supervisor_image_(std::move(supervisor_image)),
      launcher_image_(std::move(launcher_image)), historical_(std::move(historical)), active_(std::move(active)),
      self_(std::move(self)), launcher_(std::move(launcher)), desktop_(std::move(desktop)), job_(std::move(job)),
      supervisor_id_(supervisor_id), launcher_id_(launcher_id), desktop_id_(desktop_id),
      enrolled_(enrolled), plan_(plan), startup_cutoff_(cutoff) {}

std::unique_ptr<CommittedSessionCustody> CommittedSessionCustody::hold_before_enable(
    std::shared_ptr<OriginalCommittedSession> original, HeldInstallation&& supervisor_image,
    HeldInstallation&& launcher_image, HeldInstallation&& historical, HeldInstallation&& active,
    HANDLE launcher, HANDLE desktop, HANDLE job, const ReadyObservation& observed, const ReadyScope& requested,
    const EnrollmentScope& provided, const Plan& incoming, std::uint64_t cutoff,
    std::unique_ptr<NormalEnableReceiptPipe> consumed_ack) noexcept {
    try {
        // Freeze the request before querying live custody. The real launcher has
        // already proved the exact Ready reply; retain only this physical pair.
        const auto exact = requested;
        const auto enrolled = provided;
        const auto plan = incoming;
        if (!original || !consumed_ack || !fresh_bootstrap(cutoff) || !enrolled.generation || !exact.consent
            || exact.install != enrolled.install || exact.slot != enrolled.slot
            || exact.build != enrolled.build || exact.profile != enrolled.profile
            || plan.installation != enrolled.install || plan.next_slot != enrolled.slot
            || plan.previous_profile != enrolled.profile || plan.approved_release != enrolled.build
            || plan.consent_generation != exact.consent || !observed.same_live_child(desktop, exact)) return {};
        DWORD session{};
        auto self = read_alias(GetCurrentProcess(), PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE);
        auto held_launcher = read_alias(launcher, PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE);
        auto held_desktop = read_alias(desktop, PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE);
        auto held_job = read_alias(job, JOB_OBJECT_QUERY);
        if (!self || !held_launcher || !held_desktop || !held_job
            || !ProcessIdToSessionId(GetCurrentProcessId(), &session) || !session
            || !same_enable_object(held_launcher.value, launcher) || !same_enable_object(held_desktop.value, desktop)
            || !same_enable_object(held_job.value, job)) return {};
        const auto supervisor = supervisor_image.corroborate_inherited(self.value, Role::launcher, session);
        const auto issuer = launcher_image.corroborate_inherited(held_launcher.value, Role::launcher, session);
        const auto owner = active.corroborate_inherited(held_desktop.value, Role::desktop, session);
        if (!supervisor || !issuer || !owner || supervisor->pid != GetCurrentProcessId()
            || supervisor->pid == issuer->pid || supervisor->pid == owner->pid || issuer->pid == owner->pid
            || !owns_recovery_child(held_job.value, held_desktop.value, owner->pid, true)
            || !fresh_bootstrap(cutoff)) return {};
        auto state = std::unique_ptr<CommittedSessionCustody>(new CommittedSessionCustody(std::move(original),
            std::move(supervisor_image), std::move(launcher_image), std::move(historical), std::move(active),
            std::move(self), std::move(held_launcher), std::move(held_desktop), std::move(held_job),
            *supervisor, *issuer, *owner, enrolled, plan, cutoff));
        if(!consumed_ack->receive_ready()
            ||!consumed_ack->matches_supervisor(*supervisor,*issuer,*owner,enrolled,exact,plan,job,cutoff))return {};
        state->consumed_ack_=std::move(consumed_ack);
        const auto live = state->sample();
        if (!live || !fresh_bootstrap(cutoff) || !observed.same_live_child(desktop, exact)) return {};
        state->runtime_epoch_ = live->session_epoch;
        state->initial_ready_ = exact;
        // Before the original launcher acquires its final Enable transaction
        // lock, corroborate the actual held Commit/adoption once here.
        if (!state->read_committed() || !fresh_bootstrap(cutoff)) return {};
        return state;
    } catch (...) {
        return {};
    }
}

std::optional<CommittedSessionEpoch> CommittedSessionCustody::sample() noexcept {
    if (!original_ || fenced_ || !self_ || !launcher_ || !desktop_ || !job_
        || supervisor_id_.pid != GetCurrentProcessId()
        || supervisor_image_.corroborate_inherited(self_.value, Role::launcher, supervisor_id_.session) != supervisor_id_
        || launcher_image_.corroborate_inherited(launcher_.value, Role::launcher, launcher_id_.session) != launcher_id_
        || active_.corroborate_inherited(desktop_.value, Role::desktop, desktop_id_.session) != desktop_id_
        || !owns_recovery_child(job_.value, desktop_.value, desktop_id_.pid, !enabled_)) return {};
    auto live = original_->sample_exact(supervisor_id_, launcher_id_, desktop_id_, enrolled_, plan_);
    if (!live || !live->session_epoch || !live->profile_revision || !live->focus_epoch
        || (runtime_epoch_ && live->session_epoch != runtime_epoch_)) return {};
    return live;
}

bool CommittedSessionCustody::during_read(void* authority) noexcept {
    return authority && static_cast<CommittedSessionCustody*>(authority)->sample().has_value();
}

bool CommittedSessionCustody::launch_custody_current(HANDLE desktop, HANDLE job,
    const EnrollmentScope& enrolled, std::uint64_t cutoff) noexcept {
    if (enrolled != enrolled_ || cutoff != startup_cutoff_ || !fresh_bootstrap(cutoff)
        || !same_enable_object(desktop, desktop_.value) || !same_enable_object(job, job_.value)) return false;
    // Native Enable independently revalidates the same journal with its
    // final transaction lock held. Do not reopen that exclusive lock from
    // its synchronous retained-child callback.
    return sample().has_value()&&fresh_bootstrap(cutoff);
}

bool CommittedSessionCustody::consumed_ack_endpoint_current(HANDLE desktop,HANDLE job,const ReadyScope& exact,
    const EnrollmentScope& enrolled,const Plan& plan,std::uint64_t cutoff) noexcept {
    return exact==initial_ready_&&plan==plan_&&launch_custody_current(desktop,job,enrolled,cutoff)
        &&consumed_ack_&&consumed_ack_->matches_supervisor(supervisor_id_,launcher_id_,desktop_id_,
            enrolled_,initial_ready_,plan_,job,cutoff)
        &&consumed_ack_->receive_ready()&&fresh_bootstrap(cutoff);
}

bool CommittedSessionCustody::complete_enable_once() noexcept {
    if (std::exchange(enable_attempted_, true) || fenced_ || !fresh_bootstrap(startup_cutoff_)
        ||!consumed_ack_||!consumed_ack_->receive_consumed_once()||!fresh_bootstrap(startup_cutoff_)
        || !original_->corroborate_consumed_enable(desktop_id_, initial_ready_, startup_cutoff_)
        || !fresh_bootstrap(startup_cutoff_) || !read_committed()) return false;
    enabled_ = true;
    return true;
}

std::optional<CommittedRuntimeAcknowledgement> CommittedSessionCustody::acknowledge_committed_for_launcher(
    HANDLE desktop,HANDLE job,const ReadyScope& exact,const EnrollmentScope& enrolled,
    const Plan& plan,std::uint64_t cutoff) noexcept {
    if(exact!=initial_ready_||plan!=plan_||!launch_custody_current(desktop,job,enrolled,cutoff)
        ||!complete_enable_once())return {};
    auto runtime=read_active();
    if(!runtime||!fresh_bootstrap(cutoff))return {};
    return CommittedRuntimeAcknowledgement{desktop_id_,enrolled_,initial_ready_,startup_cutoff_,
        runtime->session_epoch,runtime->profile_revision,runtime->focus_epoch};
}

std::optional<CommittedSessionEpoch> CommittedSessionCustody::read_active() noexcept {
    return enabled_ ? read_committed() : std::nullopt;
}

std::optional<CommittedSessionEpoch> CommittedSessionCustody::read_committed() noexcept {
    if (fenced_ || std::exchange(checking_, true)) return {};
    struct Reset final { bool& checking; ~Reset() { checking = false; } } reset{checking_};
    const auto first = sample();
    // Read actual immutable committed/adopted pointer through the same existing
    // local transaction oracle. This cannot grant a new installation lease.
    if (!first || !read_held_committed_session_facts(historical_, active_, plan_, during_read, this)) {
        fenced_ = true;
        return {};
    }
    const auto last = sample();
    if (!last) {
        fenced_ = true;
        return {};
    }
    // Focus/edits may legitimately change while reading. Such a sample is
    // stale for an action, not proof that the running owner was replaced.
    return *first == *last ? last : std::nullopt;
}
}
