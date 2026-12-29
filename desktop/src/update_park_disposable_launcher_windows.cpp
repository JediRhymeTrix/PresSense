#include "update_disposable_native_owner_windows.hpp"
#include "update_park_disposable_launcher_windows.hpp"
#include "update_disposable_candidate_observer_windows.hpp"
#include "update_role6_logical_terminal_windows.hpp"
#include "update_role6_issuer_pipe_windows.hpp"
#include "update_launcher_dispatch_windows.hpp"
#include <algorithm>
#include <atomic>
#include "update_disposable_pipe_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#include "update_disposable_startup_transport_windows.hpp"
#include "update_owner_enable_windows.hpp"

namespace pressense::bootstrap {
namespace {
bool counts(HANDLE job,DWORD live,DWORD total) noexcept {
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION count{};
    return QueryInformationJobObject(job,JobObjectBasicAccountingInformation,&count,sizeof(count),nullptr)
        && count.ActiveProcesses==live && count.TotalProcesses==total;
}
}
std::optional<ParkedDisposableLaunch> ParkedDisposableLaunch::create(
    std::shared_ptr<const HeldInstallation> tools,Handle verifier,
    std::shared_ptr<const HeldInstallation> launcher,const Digest& expected,
    Digest challenge,std::uint64_t cutoff,EnrollmentCurrent current,std::shared_ptr<void> original,ParkedDisposablePurpose purpose) noexcept {
    static std::atomic_flag attempted;
    try {
        if (attempted.test_and_set() || !standard_interactive_token() || !tools || !launcher || !verifier || !cutoff || !current
            || !original || challenge==Digest{} || expected==Digest{} || GetTickCount64()>=cutoff
            || !measured_role6_issuer_readiness_tools(*tools,verifier.value) || !launcher->unchanged()
            || HeldInstallation::digest_held_regular(launcher->image(Role::launcher))!=expected) return {};
        const auto pid=GetCurrentProcessId();
        DWORD session{};
        const auto self=GetCurrentProcess();
        constexpr DWORD query=PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE;
        Handle actual;
        if (!ProcessIdToSessionId(pid,&session) || !session
            || !DuplicateHandle(self,self,self,&actual.value,query,FALSE,0)
            || !tools->corroborate_inherited(actual.value,Role::launcher,session)
            || !current(original.get()) || GetTickCount64()>=cutoff) return {};

        ParkedDisposableLaunch result;
        result.issuer_=std::move(tools); result.launcher_=std::move(launcher);
        result.original_=std::move(original); result.verifier_=std::move(verifier); result.cutoff_=cutoff;
        result.issuer_process_=std::move(actual); result.check_=current;
        result.expected_launcher_=expected; result.challenge_=challenge;
        result.job_=Handle{CreateJobObjectW(nullptr,nullptr)};
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
        auto& bounds=policy.BasicLimitInformation;
        bounds.LimitFlags=JOB_OBJECT_LIMIT_ACTIVE_PROCESS|JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        bounds.ActiveProcessLimit=1;
        if (!result.job_ || !SetInformationJobObject(result.job_.value,JobObjectExtendedLimitInformation,
                &policy,sizeof(policy)) || !counts(result.job_.value,0,0)) return {};

        Handle bootstrap_read,inherited_read,inherited_issuer,inherited_job;
        result.logical_terminal_only_=purpose==ParkedDisposablePurpose::logical_terminal;
        if (result.logical_terminal_only_) {
#if defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
            auto exact_transport=Role6IssuerPipe::create_once(true,true);
            if (!exact_transport) return {};
            bootstrap_read=exact_transport->take_reader();
            result.bootstrap_writer_=exact_transport->take_writer();
#else
            return {};
#endif
        } else if (!CreatePipe(&bootstrap_read.value,&result.bootstrap_writer_.value,nullptr,4096)) return {};
        if(!DuplicateHandle(self,bootstrap_read.value,self,&inherited_read.value,FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE,TRUE,0)
            || !DuplicateHandle(self,result.issuer_process_.value,self,&inherited_issuer.value,query,TRUE,0)
            || !DuplicateHandle(self,result.job_.value,self,&inherited_job.value,JOB_OBJECT_QUERY,TRUE,0)) return {};
        HANDLE inherited[]{inherited_read.value,inherited_job.value,inherited_issuer.value};
        SIZE_T bytes{};
        (void)InitializeProcThreadAttributeList(nullptr,2,0,&bytes);
        if (!bytes || bytes>65536) return {};
        std::vector<unsigned char> memory(bytes);
        auto attrs=reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(memory.data());
        if (!InitializeProcThreadAttributeList(attrs,2,0,&bytes)) return {};
        struct AttrLease { LPPROC_THREAD_ATTRIBUTE_LIST attrs; ~AttrLease() { DeleteProcThreadAttributeList(attrs); } };
        const AttrLease lease{attrs};
        if (!UpdateProcThreadAttribute(attrs,0,PROC_THREAD_ATTRIBUTE_JOB_LIST,&result.job_.value,
                sizeof(HANDLE),nullptr,nullptr) || !UpdateProcThreadAttribute(attrs,0,PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                    inherited,sizeof(inherited),nullptr,nullptr)) return {};
        const auto& root=result.launcher_->bound_directory();
        const auto path=root+L"\\pressense-launcher.exe";
        auto command=L"\""+path+L"\"";
        STARTUPINFOEXW start{};
        start.StartupInfo.cb=sizeof(start);
        start.StartupInfo.dwFlags=STARTF_USESTDHANDLES;
        start.StartupInfo.hStdInput=inherited[0];
        start.StartupInfo.hStdOutput=inherited[1];
        start.StartupInfo.hStdError=inherited[2];
        start.lpAttributeList=attrs;
        PROCESS_INFORMATION process{};
        if (!result.launcher_->unchanged() || !current(result.original_.get()) || GetTickCount64()>=cutoff
            || !CreateProcessW(path.c_str(),command.data(),nullptr,nullptr,TRUE,
                EXTENDED_STARTUPINFO_PRESENT|CREATE_SUSPENDED|DETACHED_PROCESS,nullptr,
                root.c_str(),&start.StartupInfo,&process)) return {};
        result.process_=Handle{process.hProcess}; result.thread_=Handle{process.hThread};
        // Even a late refusal returns custody of the actual process and Job.
        // A non-admitted return cannot reveal a grant identity or be resumed.
        FILETIME created{},ended{},kernel{},user{};
        result.identity_={process.dwProcessId,session,0};
        if (GetProcessTimes(result.process_.value,&created,&ended,&kernel,&user))
            result.identity_.creation=(std::uint64_t{created.dwHighDateTime}<<32)|created.dwLowDateTime;
        const auto child=result.launcher_->corroborate_parked(result.process_.value,Role::launcher,session);
        BOOL member{};
        result.admitted_=child && result.identity_.creation && *child==result.identity_
            && child->pid!=pid && IsProcessInJob(result.process_.value,result.job_.value,&member)
            && member && counts(result.job_.value,1,1) && current(result.original_.get()) && GetTickCount64()<cutoff;
        return result;
    } catch (...) { return {}; }
}

std::optional<ReservedDisposableInputs> ParkedDisposableLaunch::reserve_observed_inputs_once(
    const DisposableStageHandles& proposed,const HeldDisposableBaselineExclusions& baseline,
    const Plan& plan,const std::array<unsigned char,20>& source,
    const std::array<unsigned char,20>& tree,const std::array<unsigned char,20>& workflow) noexcept {
    return reserve_observed_inputs_impl(proposed,baseline,plan,source,tree,workflow,false);
}
std::optional<ReservedDisposableInputs> ParkedDisposableLaunch::reserve_observed_v2_inputs_once(
    const DisposableStageHandles& proposed,const HeldDisposableBaselineExclusions& baseline,
    const Plan& plan,const std::array<unsigned char,20>& source,const std::array<unsigned char,20>& tree,
    const std::array<unsigned char,20>& workflow) noexcept {
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_ISSUER_CUSTODY) && defined(PRESSENSE_PRIVATE_ROLE6_V2_LOCAL_COMMITMENT)
    return reserve_observed_inputs_impl(proposed,baseline,plan,source,tree,workflow,true);
#else
    (void)proposed;(void)baseline;(void)plan;(void)source;(void)tree;(void)workflow;return {};
#endif
}
std::optional<ReservedDisposableInputs> ParkedDisposableLaunch::reserve_observed_inputs_impl(
    const DisposableStageHandles& proposed,const HeldDisposableBaselineExclusions& baseline,
    const Plan& plan,const std::array<unsigned char,20>& source,const std::array<unsigned char,20>& tree,
    const std::array<unsigned char,20>& workflow,bool v2_file_custody) noexcept {
    if (std::exchange(reservation_attempted_,true) || !admitted_ || resume_attempted_ || resumed_
        || !issuer_ || !launcher_ || !original_ || !check_ || !cutoff_ || GetTickCount64()>=cutoff_
        || source==std::array<unsigned char,20>{} || tree==std::array<unsigned char,20>{}
        || workflow==std::array<unsigned char,20>{} || plan.installation==Digest{}
        || plan.approved_release==Digest{} || plan.previous_profile==Digest{}
        || plan.previous_slot==Digest{} || plan.next_slot==Digest{} || plan.previous_slot==plan.next_slot
        || !plan.consent_generation) return {};
    DisposableStageHandles retained;
    const auto own=GetCurrentProcess();
    for(std::size_t i=0;i<retained.roles.size();++i) {
        const auto role=static_cast<DisposableStageRole>(i);
        const bool dir=role==DisposableStageRole::scratch || role==DisposableStageRole::previous
            || role==DisposableStageRole::candidate || role==DisposableStageRole::installed_root;
        const auto rights=FILE_READ_ATTRIBUTES|SYNCHRONIZE|(dir?FILE_LIST_DIRECTORY:FILE_READ_DATA);
        const auto held=role==DisposableStageRole::installed_root?baseline.root()
            :role==DisposableStageRole::installed_profile?baseline.profile():proposed.roles[i].value;
        if (!DuplicateHandle(own,held,own,&retained.roles[i].value,rights,FALSE,0)) return {};
    }
    const auto current=[&]() noexcept {
        BOOL inside{};
        return GetTickCount64()<cutoff_ && check_(original_.get()) && GetTickCount64()<cutoff_
            && launcher_->corroborate_parked(process_.value,Role::launcher,identity_.session)==identity_
            && GetProcessIdOfThread(thread_.value)==identity_.pid && IsProcessInJob(process_.value,job_.value,&inside)
            && inside && counts(job_.value,1,1) && WaitForSingleObject(process_.value,0)==WAIT_TIMEOUT;
    };
    const auto actual_launcher=retained.get(DisposableStageRole::launcher);
    const auto held_catalog=retained.get(DisposableStageRole::catalog);
    const auto& previous_dir=retained.get(DisposableStageRole::previous);
    // True kernel-alias equality remains part of the legacy protocol.
    // The v2 issuer independently reopens its immutable exact files.
    const auto same_stage_file=[&](HANDLE a,HANDLE b) noexcept {
        if(!v2_file_custody)return same_enable_object(a,b);
        FILE_ID_INFO first{},second{};
        return a&&b&&GetFileType(a)==FILE_TYPE_DISK&&GetFileType(b)==FILE_TYPE_DISK
            &&GetFileInformationByHandleEx(a,FileIdInfo,&first,sizeof(first))
            &&GetFileInformationByHandleEx(b,FileIdInfo,&second,sizeof(second))
            &&first.VolumeSerialNumber&&first.VolumeSerialNumber==second.VolumeSerialNumber
            &&std::any_of(std::begin(first.FileId.Identifier),std::end(first.FileId.Identifier),[](auto byte){return byte!=0;})
            &&std::equal(std::begin(first.FileId.Identifier),std::end(first.FileId.Identifier),
                std::begin(second.FileId.Identifier));
    };
    FILE_ID_INFO previous_id{}, exact_previous{};
    if (!current() || !same_stage_file(retained.get(DisposableStageRole::verifier),verifier_.value)
        || !GetFileInformationByHandleEx(previous_dir,FileIdInfo,&previous_id,sizeof(previous_id))
        || !GetFileInformationByHandleEx(launcher_->held_directory(),FileIdInfo,&exact_previous,sizeof(exact_previous))
        || previous_id.VolumeSerialNumber!=exact_previous.VolumeSerialNumber
        || !std::equal(std::begin(previous_id.FileId.Identifier),std::end(previous_id.FileId.Identifier),
            std::begin(exact_previous.FileId.Identifier))
        || !same_stage_file(actual_launcher,launcher_->image(Role::launcher))
        || HeldInstallation::digest_held_regular(actual_launcher)!=expected_launcher_) return {};
    const auto catalog=HeldInstallation::digest_held_regular(held_catalog);
    NativeDisposableObservations result{};
    result.root=retained.get(DisposableStageRole::scratch);
    result.previous=previous_dir;
    result.candidate=retained.get(DisposableStageRole::candidate);
    result.profile=retained.get(DisposableStageRole::profile);
    result.installed_root=retained.get(DisposableStageRole::installed_root);
    result.installed_profile=retained.get(DisposableStageRole::installed_profile);
    result.launcher_image=actual_launcher;
    result.catalog=held_catalog;
    const auto binding=observe_disposable_writer_binding(result.root,result.previous,result.candidate,
        result.profile,result.installed_root,result.installed_profile,plan);
    if (!catalog || *catalog==Digest{} || !binding || !current()) return {};
    result.scope={challenge_,*catalog,plan.previous_profile,cutoff_,identity_.creation,identity_.pid,identity_.session};
    result.writer=*binding;
    result.source=source;
    result.tree=tree;
    result.workflow=workflow;
    result.launcher=expected_launcher_;
    // The later protected approval records are intentionally absent. This
    // snapshot cannot pass role-6 until independent evidence is correlated.
    return ReservedDisposableInputs{result,std::move(retained)};
}

std::optional<std::string> ParkedDisposableLaunch::preview_approval_request_once(ReservedDisposableInputs& reservation,
    const Digest& exact_approval_artifact,std::uint64_t approved_environment,
    std::int64_t issued,std::int64_t expires) noexcept {
    if (std::exchange(reservation.exported_,true) || !same_parked_reservation(reservation.observed_)) return {};
    auto bytes=encode_disposable_preapproval_template(reservation.observed_,exact_approval_artifact,
        approved_environment,issued,expires);
    if (!bytes) return {};
    const auto digest=digest_disposable_preapproval(*bytes);
    if (!digest || *digest==Digest{} || !same_parked_reservation(reservation.observed_)) return {};
    reservation.request_digest_=*digest;
    reservation.artifact_=exact_approval_artifact;
    reservation.environment_=approved_environment;
    return bytes;
}

bool ParkedDisposableLaunch::same_parked_reservation(const NativeDisposableObservations& o) noexcept {
    BOOL inside{};
    return admitted_ && !resumed_ && !resume_attempted_ && check_ && original_ && launcher_
        && o.scope.challenge==challenge_ && o.scope.original_cutoff==cutoff_
        && ChildIdentity{o.scope.pid,o.scope.session,o.scope.creation}==identity_ && o.launcher==expected_launcher_
        && GetTickCount64()<cutoff_ && check_(original_.get()) && GetTickCount64()<cutoff_
        && launcher_->corroborate_parked(process_.value,Role::launcher,identity_.session)==identity_
        && GetProcessIdOfThread(thread_.value)==identity_.pid && IsProcessInJob(process_.value,job_.value,&inside)
        && inside && counts(job_.value,1,1);
}

bool ParkedDisposableLaunch::correlate_approval_once(ReservedDisposableInputs& reservation,
    const ObservedDisposableApproval& source) noexcept {
    const auto evidence=source;
    if (std::exchange(reservation.evidence_attempted_,true) || !reservation.exported_
        || reservation.request_digest_==Digest{} || evidence.request_digest!=reservation.request_digest_
        || evidence.approval_artifact!=reservation.artifact_ || evidence.kickoff_witness==Digest{}
        || !evidence.environment || evidence.environment!=reservation.environment_
        || !evidence.kickoff_run || !evidence.workflow_run || evidence.kickoff_run==evidence.workflow_run) return false;
    auto& observed=reservation.observed_;
    if (observed.source!=evidence.source || observed.tree!=evidence.tree || observed.workflow!=evidence.workflow
        || !same_parked_reservation(observed)) return false;
    // Mere correlation produces expected observations, never permission.
    // The role-6 verifier still has to authenticate the exact signed scope.
    observed.approval_artifact=evidence.approval_artifact;
    observed.kickoff_witness=evidence.kickoff_witness;
    observed.workflow_run=evidence.workflow_run;
    observed.kickoff_run=evidence.kickoff_run;
    observed.approval_environment=evidence.environment;
    return true;
}

bool ParkedDisposableLaunch::abort_and_reap() noexcept {
    // Reap even if approval expired; cleanup never prolongs writer authority.
    admitted_=false;
    if (!job_ || !process_ || !identity_.pid || !identity_.creation) return false;
    constexpr UINT abort_code=41;
    if (!abort_requested_) {
        if (!TerminateJobObject(job_.value,abort_code)) return false;
        abort_requested_=true;
    }
    if (WaitForSingleObject(process_.value,1500)!=WAIT_OBJECT_0
        || GetProcessId(process_.value)!=identity_.pid || !counts(job_.value,0,1)) return false;
    FILETIME created{},ended{},kernel{},user{};
    DWORD exited{};
    return GetProcessTimes(process_.value,&created,&ended,&kernel,&user)
        && ((std::uint64_t{created.dwHighDateTime}<<32)|created.dwLowDateTime)==identity_.creation
        && GetExitCodeProcess(process_.value,&exited) && exited==abort_code;
}

bool ParkedDisposableLaunch::acknowledge_role6_reverted_terminal_once(const ApprovedDisposableCapsule& capsule,
    const DisposableRevertedObservation& observed) noexcept {
#if !defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
    (void)capsule;(void)observed;return false;
#else
    if (std::exchange(resume_attempted_,true) || !logical_terminal_only_ || !admitted_ || resumed_ || abort_requested_
        || !job_ || !process_ || !thread_ || !issuer_ || !issuer_process_ || !original_ || !check_
        || !launcher_ || !bootstrap_writer_) return false;
    const auto& scope=capsule.scope();
    if (scope.challenge!=challenge_ || scope.original_cutoff!=cutoff_
        || identity_!=ChildIdentity{scope.pid,scope.session,scope.creation}
        || capsule.launcher_digest()!=expected_launcher_
        || observed.signed_scope()!=capsule.signed_material_digests()[0] || !observed.matches_original(scope))
        return false;
    const auto live=[&]() noexcept {
        return capsule.still_current() && check_(original_.get()) && capsule.still_current()
            && GetProcessId(issuer_process_.value)==GetCurrentProcessId()
            && issuer_->corroborate_inherited(issuer_process_.value,Role::launcher,identity_.session).has_value();
    };
    const auto parked=[&]() noexcept {
        BOOL in_job{};
        return live() && launcher_->corroborate_parked(process_.value,Role::launcher,identity_.session)==identity_
            && HeldInstallation::digest_held_regular(launcher_->image(Role::launcher))==expected_launcher_
            && GetProcessIdOfThread(thread_.value)==identity_.pid
            && IsProcessInJob(process_.value,job_.value,&in_job) && in_job && counts(job_.value,1,1);
    };
    const auto frame=encode_role6_logical_terminal(capsule,identity_,observed.retired_candidate());
    DWORD written{};
    if (!parked()
        || !WriteFile(bootstrap_writer_.value,frame.data(),static_cast<DWORD>(frame.size()),&written,nullptr)
        || written!=frame.size() || !parked()) return false;
    // The sole writer is sealed before the terminal child can run. The
    // separate issuer process alias, not the writer, keeps live provenance.
    bootstrap_writer_=Handle{};
    if (!parked()) return false;
    resumed_=true;
    if (ResumeThread(thread_.value)!=1 || !live()) return false;
    const auto deadline=(std::min)(capsule.effective_cutoff(),GetTickCount64()+2000);
    for (;;) {
        const auto now=GetTickCount64();
        if (now>=deadline || !live()) return false;
        const auto result=WaitForSingleObject(process_.value,static_cast<DWORD>((std::min)(deadline-now,std::uint64_t{10})));
        if (result==WAIT_OBJECT_0) break;
        if (result!=WAIT_TIMEOUT) return false;
    }
    DWORD exit{};
    FILETIME born{},end{},cpu{},user{};
    if (!live() || !counts(job_.value,0,1) || GetProcessId(process_.value)!=identity_.pid
        || !GetProcessTimes(process_.value,&born,&end,&cpu,&user)
        || ((std::uint64_t{born.dwHighDateTime}<<32)|born.dwLowDateTime)!=identity_.creation
        || !GetExitCodeProcess(process_.value,&exit) || exit!=static_cast<DWORD>(LauncherExit::disposable_precommit_reverted)
        || GetTickCount64()>=deadline || !live()) return false;
    return live();
#endif
}

DisposableResume ParkedDisposableLaunch::resume_authorized_once(const ApprovedDisposableCapsule& capsule,const DisposableStageHandles& stage,
    std::span<const unsigned char> grant,std::span<const unsigned char> bundle) noexcept {
    return resume_authorized_impl(capsule,stage,grant,bundle,nullptr);
}
DisposableResume ParkedDisposableLaunch::resume_authorized_with_candidate_observation_once(
    const ApprovedDisposableCapsule& capsule,const DisposableStageHandles& stage,std::span<const unsigned char> grant,
    std::span<const unsigned char> bundle,Role6IssuerRevertedObservation& observation) noexcept {
    return resume_authorized_impl(capsule,stage,grant,bundle,&observation);
}
DisposableResume ParkedDisposableLaunch::resume_authorized_impl(const ApprovedDisposableCapsule& capsule,
    const DisposableStageHandles& stage,std::span<const unsigned char> grant,std::span<const unsigned char> bundle,
    Role6IssuerRevertedObservation* observation) noexcept {
    if(std::exchange(resume_attempted_,true) || logical_terminal_only_) return DisposableResume::denied_before_resume;
#if defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
    if(!observation) return DisposableResume::denied_before_resume;
#else
    if(observation) return DisposableResume::denied_before_resume;
#endif
    try {
        const auto scope=capsule.scope();
        if(!admitted_ || !standard_interactive_token() || !capsule.still_current() || !original_ || !check_ || !launcher_ || !issuer_
            || !thread_ || !job_ || !issuer_process_ || !verifier_ || !bootstrap_writer_
            || capsule.launcher_digest()!=expected_launcher_ || scope.challenge!=challenge_
            || scope.original_cutoff!=cutoff_ || scope.original_cutoff!=capsule.original_cutoff()
            || identity_!=ChildIdentity{scope.pid,scope.session,scope.creation}
            || grant.empty() || grant.size()>4096 || bundle.empty() || bundle.size()>192*1024)
            return DisposableResume::denied_before_resume;
        const std::vector<unsigned char> fixed_grant(grant.begin(),grant.end()), fixed_bundle(bundle.begin(),bundle.end());
        if(!matches_disposable_material(capsule,fixed_grant,fixed_bundle)) return DisposableResume::denied_before_resume;
        auto channel=DisposableReceiptServer::create_grant_channel(challenge_);
        if(!channel) return DisposableResume::denied_before_resume;
#if defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
        if(!observation->expects_original(capsule)) return DisposableResume::denied_before_resume;
        auto observer_server=create_role6_candidate_observer_server(capsule);
        if(!observer_server) return DisposableResume::denied_before_resume;
#endif
        const auto measure=[&]() noexcept {
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
            BOOL member{};
            constexpr DWORD required=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            return capsule.still_current() && check_(original_.get()) && capsule.still_current()
                && launcher_->corroborate_parked(process_.value,Role::launcher,identity_.session)==identity_
                && GetProcessIdOfThread(thread_.value)==identity_.pid
                && IsProcessInJob(process_.value,job_.value,&member) && member && counts(job_.value,1,1)
                && QueryInformationJobObject(job_.value,JobObjectExtendedLimitInformation,&policy,sizeof(policy),nullptr)
                && policy.BasicLimitInformation.LimitFlags==required && policy.BasicLimitInformation.ActiveProcessLimit==1
                && issuer_->corroborate_inherited(issuer_process_.value,Role::launcher,identity_.session).has_value()
                && measured_disposable_first_images(*issuer_,verifier_.value) && capsule.still_current();
        };
        if(!measure()
            || !send_disposable_held_startup_once(std::move(bootstrap_writer_),process_.value,capsule,stage,verifier_.value,
                check_,original_.get()) || !measure()) return DisposableResume::denied_before_resume;
        signed_scope_=capsule.signed_material_digests()[0];
        // After this edge even an error is uncertain. Keep original thread,
        // process, images and Job held; never launch again or infer rollback.
        resumed_=true;
        if(ResumeThread(thread_.value)!=1 || !capsule.still_current()
            || !channel->accept_once(*launcher_,process_.value,job_.value,identity_,cutoff_)
            || !channel->send_grant_once(capsule,fixed_grant,fixed_bundle,check_,original_))
            return DisposableResume::fenced_after_attempt;
#if defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
        if(!observe_exact_role6_candidate_once(std::move(observer_server),process_.value,job_.value,*launcher_,
            capsule,*observation,check_,original_) || !capsule.still_current())
            return DisposableResume::fenced_after_attempt;
#endif
        material_sent_=true;
        return DisposableResume::material_sent;
    } catch(...) {
        return resumed_?DisposableResume::fenced_after_attempt:DisposableResume::denied_before_resume;
    }
}

std::optional<ProtectedDisposableReceipt> ParkedDisposableLaunch::observe_signed_retirement_once(
    ProtectedDisposablePeer retirement) noexcept {
    if(std::exchange(retirement_attempted_,true) || !material_sent_ || abort_requested_ || !process_
        || !job_ || !resumed_ || !check_ || !original_ || signed_scope_==Digest{}
        || GetTickCount64()>=cutoff_ || !check_(original_.get()) || GetTickCount64()>=cutoff_) return {};
    // The independent issuer's WPR1 binds the verified grant SHA-256 as its
    // scope digest. This is observed process retirement, never rollback.
    auto receipt=retirement.read_retirement_once(challenge_,cutoff_,signed_scope_,process_.value,job_.value,identity_);
    if(!receipt || GetTickCount64()>=cutoff_ || !check_(original_.get()) || GetTickCount64()>=cutoff_) return {};
    return receipt;
}
std::optional<ProtectedDisposableReceipt> ParkedDisposableLaunch::observe_signed_precommit_reverted_retirement_once(
    ProtectedDisposablePeer retirement,const DisposableRevertedObservation& observed,
    const disposable_ingress::Scope& requested) noexcept {
    const auto scope=requested;
    if (std::exchange(retirement_attempted_,true) || !material_sent_ || abort_requested_ || !process_
        || !job_ || !resumed_ || !check_ || !original_ || signed_scope_==Digest{}
        || observed.signed_scope()!=signed_scope_ || !observed.matches_original(scope)
        || scope.challenge!=challenge_ || scope.original_cutoff!=cutoff_
        || identity_!=ChildIdentity{scope.pid,scope.session,scope.creation}
        || GetTickCount64()>=cutoff_ || !check_(original_.get()) || GetTickCount64()>=cutoff_) return {};
    auto receipt=retirement.read_precommit_reverted_retirement_once(scope,observed,process_.value,job_.value,identity_);
    if (!receipt || GetTickCount64()>=cutoff_ || !check_(original_.get())
        || !observed.matches_original(scope) || GetTickCount64()>=cutoff_) return {};
    return receipt;
}

}
