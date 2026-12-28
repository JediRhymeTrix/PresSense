#include "update_disposable_native_owner_windows.hpp"
#include <algorithm>
#include "update_role6_issuer_desktop_spawn_windows.hpp"
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_ISSUER_CUSTODY)
#include "update_role6_v2_issuer_projection_windows.hpp"
#endif

namespace pressense::bootstrap {
namespace {
bool same(const FILE_ID_INFO& a,const FILE_ID_INFO& b) noexcept {
    return a.VolumeSerialNumber==b.VolumeSerialNumber
        && std::equal(std::begin(a.FileId.Identifier),std::end(a.FileId.Identifier),std::begin(b.FileId.Identifier));
}
bool file_id(HANDLE h,const FILE_ID_INFO& expected) noexcept {
    FILE_ID_INFO actual{};
    return GetFileInformationByHandleEx(h,FileIdInfo,&actual,sizeof(actual)) && same(actual,expected);
}
bool same_binding(const DisposableWriterBinding& a,const DisposableWriterBinding& b) noexcept {
    return a.plan==b.plan && same(a.scratch_root,b.scratch_root) && same(a.previous,b.previous)
        && same(a.candidate,b.candidate) && same(a.profile_record,b.profile_record)
        && same(a.installed_root,b.installed_root) && same(a.installed_profile_record,b.installed_profile_record);
}
bool solitary_job(HANDLE job,DWORD total,DWORD active) noexcept {
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION counts{};
    return QueryInformationJobObject(job,JobObjectExtendedLimitInformation,&policy,sizeof(policy),nullptr)
        && policy.BasicLimitInformation.LimitFlags==(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_ACTIVE_PROCESS)
        && policy.BasicLimitInformation.ActiveProcessLimit==1
        && QueryInformationJobObject(job,JobObjectBasicAccountingInformation,&counts,sizeof(counts),nullptr)
        && counts.TotalProcesses==total && counts.ActiveProcesses==active;
}
bool retired(HANDLE owner,HANDLE job,ChildIdentity expected) noexcept {
    DWORD code{};
    FILETIME birth{},end{},kernel{},user{};
    return GetProcessId(owner)==expected.pid && GetProcessTimes(owner,&birth,&end,&kernel,&user)
        && ((std::uint64_t{birth.dwHighDateTime}<<32)|birth.dwLowDateTime)==expected.creation
        && WaitForSingleObject(owner,0)==WAIT_OBJECT_0 && GetExitCodeProcess(owner,&code) && code==0
        && solitary_job(job,1,0);
}
std::wstring physical_path(HANDLE dir) {
    std::wstring path(32768,L'\0');
    const auto count=GetFinalPathNameByHandleW(dir,path.data(),static_cast<DWORD>(path.size()),
        FILE_NAME_NORMALIZED|VOLUME_NAME_DOS);
    if (count<8 || count>=path.size()) return {};
    path.resize(count);
    if (!path.starts_with(L"\\\\?\\") || path[4]<L'A' || path[4]>L'Z' || path[5]!=L':' || path[6]!=L'\\') return {};
    return path.substr(4);
}
bool duplicate(HANDLE src,Handle& dst,DWORD access) noexcept {
    const auto self=GetCurrentProcess();
    return DuplicateHandle(self,src,self,&dst.value,access,FALSE,0)!=FALSE;
}
}

bool QuiescedDisposablePrior::current(const ApprovedDisposableCapsule& approved,EnrollmentCurrent check,void* state) const noexcept {
    return writer_ && root_ && profile_ && owner_ && job_ && cutoff_ && check && state && GetTickCount64()<cutoff_
        && approved.still_current() && approved.original_cutoff()==cutoff_ && approved.signed_material_digests()[0]==grant_
        && same_binding(approved.binding(),binding_) && check(state) && approved.still_current()
        && retired(owner_.value,job_.value,identity_) && file_id(root_.value,binding_.scratch_root)
        && file_id(profile_.value,binding_.profile_record)
        && HeldInstallation::digest_small_profile(profile_.value)==binding_.plan.previous_profile
        && approved.still_current() && GetTickCount64()<cutoff_;
}

std::optional<Handle> QuiescedDisposablePrior::duplicate_candidate_offer(
    const ApprovedDisposableCapsule& approved,EnrollmentCurrent check,void* state) const noexcept {
    Handle result;
    if (!current(approved,check,state) || !duplicate(writer_.value,result,FILE_READ_ATTRIBUTES|SYNCHRONIZE)
        || !current(approved,check,state)) return {};
    return result;
}

std::optional<EnrollmentChannel> EnrollmentChannel::launch_disposable_prior_authorized(
    const ApprovedDisposableCapsule& capsule,const HeldInstallation& previous,const HeldInstallation& candidate,
    HANDLE job,const EnrollmentScope& expected,std::uint64_t startup_cutoff,HANDLE scratch,HANDLE profile,
    HANDLE installed_root,HANDLE installed_profile,EnrollmentCurrent current,void* context,
    EnrollmentStartupAuthority& authority) noexcept {
    const auto& binding=capsule.binding();
    const auto& plan=binding.plan;
    const auto& issuer=capsule.scope();
    const ChildIdentity identity{issuer.pid,issuer.session,issuer.creation};
    const auto listener=[](const ApprovedDisposableCapsule& permit,const HeldInstallation& held,
        ChildIdentity id) noexcept {
        Handle self;
        return duplicate(GetCurrentProcess(),self,PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE)
            && held.corroborate_inherited(self.value,Role::launcher,id.session)==id
            && HeldInstallation::digest_held_regular(held.image(Role::launcher))==permit.launcher_digest()
            && permit.still_current();
    };
    if (!current || !context || !job || !expected.generation || expected.build==Digest{}
        || expected.install!=plan.installation || expected.slot!=plan.previous_slot
        || expected.profile!=plan.previous_profile || plan.previous_slot==plan.next_slot
        || !startup_cutoff || startup_cutoff>capsule.original_cutoff() || GetTickCount64()>=startup_cutoff
        || !capsule.still_current() || !listener(capsule,previous,identity)) return {};
    const auto observed=observe_disposable_writer_binding(scratch,previous.held_directory(),candidate.held_directory(),
        profile,installed_root,installed_profile,plan);
    if (!observed || !same_binding(*observed,binding) || !current(context)
        || !listener(capsule,previous,identity) || GetTickCount64()>=startup_cutoff) return {};
    struct StartGuard {
        const ApprovedDisposableCapsule& capsule;
        EnrollmentCurrent current;
        void* context;
        static bool check(void* opaque) noexcept {
            auto& guard=*static_cast<StartGuard*>(opaque);
            return guard.capsule.still_current() && guard.current(guard.context) && guard.capsule.still_current();
        }
    } guarded{capsule,current,context};
    if (!solitary_job(job,0,0)) return {};
    auto channel=launch_impl(previous,job,expected,startup_cutoff,StartGuard::check,&guarded,&authority);
    if (channel) {
        channel->disposable_prior_grant_=capsule.signed_material_digests()[0];
        channel->disposable_prior_cutoff_=capsule.original_cutoff();
    }
    return channel;
}

DisposablePriorResult EnrollmentChannel::retire_disposable_prior_once(const ApprovedDisposableCapsule& approved,
    const HeldInstallation& previous,const HeldInstallation& candidate,HANDLE scratch,HANDLE profile,
    HANDLE installed_root,HANDLE installed_profile,EnrollmentCurrent check,void* state) noexcept {
    DisposablePriorResult result{};
    try {
        if (std::exchange(disposable_retire_attempted_,true) || !prior_quit_ || !child_ || !job_ || !check || !state
            || !disposable_prior_cutoff_ || disposable_prior_grant_!=approved.signed_material_digests()[0]
            || disposable_prior_cutoff_!=approved.original_cutoff()
            || !approved.still_current() || scope_.install!=approved.binding().plan.installation
            || scope_.slot!=approved.binding().plan.previous_slot || scope_.profile!=approved.binding().plan.previous_profile
            || desktop_.session!=approved.scope().session || !scope_.generation) return result;
        const auto observed=observe_disposable_writer_binding(scratch,previous.held_directory(),candidate.held_directory(),
            profile,installed_root,installed_profile,approved.binding().plan);
        if(!observed || !same_binding(*observed,approved.binding())) return result;

        Handle root_pin,profile_pin,owner_pin,job_pin;
        constexpr DWORD process_access=PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE;
        if(!duplicate(scratch,root_pin,FILE_LIST_DIRECTORY|FILE_READ_ATTRIBUTES|READ_CONTROL|SYNCHRONIZE)
            || !duplicate(profile,profile_pin,FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE)
            || !duplicate(child_.value,owner_pin,process_access) || !duplicate(job_.value,job_pin,JOB_OBJECT_QUERY)
            || !solitary_job(job_pin.value,1,1)) return result;
        const auto exact_path=physical_path(root_pin.value);
        struct Local {
            const ApprovedDisposableCapsule& token;
            EnrollmentCurrent check;
            void* state;
            static bool live(void* opaque) noexcept {
                auto& scope=*static_cast<Local*>(opaque);
                return scope.token.still_current() && scope.check(scope.state) && scope.token.still_current();
            }
        } guard{approved,check,state};
        if(exact_path.empty() || !Local::live(&guard)) return result;

        // An unsuccessful result after the real Quit call is uncertain. It
        // never yields a writer lease, allows retry or signals a candidate.
        result.disposition=DisposablePriorDisposition::fenced;
        const auto cap=(std::min)(approved.original_cutoff(),GetTickCount64()+9000);
        auto writer=prior_quit_->retire_and_lock(previous,owner_pin.value,nullptr,
            job_pin.value,desktop_.session,root_pin.value,exact_path,cap,Local::live,&guard);
        if(!writer || !Local::live(&guard)) return result;
        auto locked=QuiescedDisposablePrior(std::move(*writer),std::move(root_pin),std::move(profile_pin),
            std::move(job_pin),std::move(owner_pin),*observed,desktop_,approved.signed_material_digests()[0],approved.original_cutoff());
        if(!locked.current(approved,check,state)) return result;
        result.prior.emplace(std::move(locked));
        result.disposition=DisposablePriorDisposition::retired_with_writer;
    } catch(...) {}
    return result;
}

bool Role6V2QuiescedPrior::still_current() noexcept {
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_ISSUER_CUSTODY) && defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
    if(!original_||!writer_||!root_||!profile_||!owner_||!job_||!original_->still_current())return false;
    const auto& observed=original_->reserved_.observations();
    const auto actual=observe_disposable_writer_binding(root_.value,original_->previous_->held_directory(),
        original_->candidate_->held_directory(),profile_.value,observed.installed_root,observed.installed_profile,
        observed.writer.plan);
    return actual&&same_binding(*actual,observed.writer)&&retired(owner_.value,job_.value,prior_)
        &&original_->still_current();
#else
    return false;
#endif
}
std::optional<Role6V2QuiescedPrior> IssuerParkedRole6Desktop::retire_v2_prior_once(Role6V2PriorAdmission admission) noexcept {
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_ISSUER_CUSTODY) && defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
    try {
        if(std::exchange(v2_prior_retirement_attempted_,true)||!v2_prior_original_||!v2_prior_quit_||
            !admitted_||!process_||!job_||!v2_prior_original_->still_current()) return {};
        auto& exact=*v2_prior_original_;
        if(std::exchange(admission.original_,nullptr)!=&exact||admission.child_!=identity_
            ||!exact.commitment_||admission.commitment_!=exact.commitment_->opaque()
            ||!admission.cutoff_||admission.cutoff_>exact.clock_.effective_cutoff
            ||GetTickCount64()>=admission.cutoff_)return {};
        const auto& pins=exact.reserved_.observations();
        const auto binding_is_exact=[&]() noexcept {
            const auto current=observe_disposable_writer_binding(pins.root,exact.previous_->held_directory(),
                exact.candidate_->held_directory(),pins.profile,pins.installed_root,pins.installed_profile,pins.writer.plan);
            return current&&same_binding(*current,pins.writer);
        };
        Handle root_pin,profile_pin,owner_pin,job_pin;
        if(!binding_is_exact()
            ||!duplicate(pins.root,root_pin,FILE_LIST_DIRECTORY|FILE_READ_ATTRIBUTES|READ_CONTROL|SYNCHRONIZE)
            ||!duplicate(pins.profile,profile_pin,FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE)
            ||!duplicate(process_.value,owner_pin,PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE)
            ||!duplicate(job_.value,job_pin,JOB_OBJECT_QUERY)||!solitary_job(job_pin.value,1,1)
            ||exact.previous_->corroborate_inherited(owner_pin.value,Role::desktop,identity_.session)!=identity_)
            return {};
        const auto path=physical_path(root_pin.value);
        if(path.empty()||!exact.still_current())return {};
        const auto deadline=(std::min)(admission.cutoff_,GetTickCount64()+9000);
        const auto current=[](void* state) noexcept {
            return static_cast<Role6V2VerifiedIssuerLaunch*>(state)->still_current();
        };
        auto writer=v2_prior_quit_->retire_and_lock(*exact.previous_,owner_pin.value,nullptr,job_pin.value,
            identity_.session,root_pin.value,path,deadline,current,&exact);
        if(!writer||!retired(owner_pin.value,job_pin.value,identity_)
            ||!file_id(root_pin.value,pins.writer.scratch_root)||!file_id(profile_pin.value,pins.writer.profile_record)
            ||!binding_is_exact()||!exact.still_current()||GetTickCount64()>=deadline)return {};
        auto proof=Role6V2QuiescedPrior(std::move(v2_prior_original_),std::move(*writer),std::move(root_pin),
            std::move(profile_pin),std::move(owner_pin),std::move(job_pin),identity_);
        admitted_=false;
        return proof;
    }catch(...){return {};}
#else
    (void)admission;return {};
#endif
}

std::optional<DisposableRevertedObservation> observe_disposable_reverted(
    const ApprovedDisposableCapsule& approved,const HeldInstallation& previous,const HeldInstallation& staged,
    HANDLE scratch,HANDLE profile,HANDLE installed_root,HANDLE installed_profile,OwnerAuthority& owner,
    const TerminalRetirement& retirement,ChildIdentity candidate,EnrollmentCurrent check,void* state) noexcept {
    if(!check || !state || !approved.still_current() || candidate.session!=approved.scope().session
        || !candidate.pid || candidate.pid==approved.scope().pid || !candidate.creation) return {};
    Handle held_scratch,held_profile,held_excluded_root,held_excluded_profile;
    constexpr DWORD file=FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE;
    constexpr DWORD directory=FILE_LIST_DIRECTORY|FILE_READ_ATTRIBUTES|SYNCHRONIZE;
    if(!duplicate(scratch,held_scratch,directory) || !duplicate(profile,held_profile,file)
        || !duplicate(installed_root,held_excluded_root,directory) || !duplicate(installed_profile,held_excluded_profile,file))
        return {};
    const auto cap=(std::min)(approved.original_cutoff(),GetTickCount64()+5000);
    struct Local final {
        const ApprovedDisposableCapsule& grant;
        const TerminalRetirement& retirement;
        const HeldInstallation& candidate;
        ChildIdentity child;
        std::uint64_t cap;
        EnrollmentCurrent check;
        void* state;
        static bool current(void* opaque) noexcept {
            const auto& self=*static_cast<Local*>(opaque);
            return self.grant.still_current() && GetTickCount64()<self.cap
                && self.check(self.state) && self.grant.still_current()
                && self.retirement.retired_disposable_candidate(self.candidate,self.child,self.cap).has_value();
        }
    } witness{approved,retirement,staged,candidate,cap,check,state};
    const auto scope=approved.binding();
    const auto before=observe_disposable_writer_binding(held_scratch.value,previous.held_directory(),staged.held_directory(),
        held_profile.value,held_excluded_root.value,held_excluded_profile.value,scope.plan);
    if(!before || !same_binding(*before,scope) || !Local::current(&witness)
        || !read_durable_reverted_journal(previous,staged,owner,scope.plan,Local::current,&witness)) return {};
    const auto after=observe_disposable_writer_binding(held_scratch.value,previous.held_directory(),staged.held_directory(),
        held_profile.value,held_excluded_root.value,held_excluded_profile.value,scope.plan);
    if(!after || !same_binding(*after,scope) || !Local::current(&witness)) return {};
    return DisposableRevertedObservation(candidate,approved.signed_material_digests()[0],approved.scope());
}
}
