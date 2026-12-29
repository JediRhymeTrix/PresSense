#include "update_supervised_stock_first_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#include <atomic>
#include <cstring>
#include <vector>

namespace pressense::bootstrap {
namespace {
constexpr DWORD query_process=PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE;
bool live(const SupervisedStockFirstRequest& r) noexcept {
    const auto end=r.original.release.original_cutoff, now=GetTickCount64();
    return r.current&&r.held_original&&now<end&&end-now<=5000&&r.current(r.held_original.get())&&GetTickCount64()<end;
}
bool distinct_dirs(const HeldInstallation& a,const HeldInstallation& b) noexcept {
    FILE_ID_INFO one{},two{};
    return a.unchanged()&&b.unchanged()&&GetFileInformationByHandleEx(a.held_directory(),FileIdInfo,&one,sizeof(one))
        &&GetFileInformationByHandleEx(b.held_directory(),FileIdInfo,&two,sizeof(two))&&one.VolumeSerialNumber
        &&two.VolumeSerialNumber&&(one.VolumeSerialNumber!=two.VolumeSerialNumber
          || std::memcmp(one.FileId.Identifier,two.FileId.Identifier,sizeof(one.FileId.Identifier))!=0);
}
bool same_held_file(HANDLE a,HANDLE b) noexcept {
    FILE_ID_INFO x{},y{};
    return GetFileInformationByHandleEx(a,FileIdInfo,&x,sizeof(x))&&
        GetFileInformationByHandleEx(b,FileIdInfo,&y,sizeof(y))&&x.VolumeSerialNumber&&
        x.VolumeSerialNumber==y.VolumeSerialNumber&&
        std::memcmp(x.FileId.Identifier,y.FileId.Identifier,sizeof(x.FileId.Identifier))==0;
}
struct Logon final { LUID auth; DWORD session; };
std::optional<Logon> medium_logon(HANDLE process) noexcept {
    Handle token;
    if(!OpenProcessToken(process,TOKEN_QUERY,&token.value))return {};
    TOKEN_STATISTICS stats{};
    TOKEN_ELEVATION elevation{};
    alignas(TOKEN_MANDATORY_LABEL) std::array<unsigned char,128> label{};
    DWORD length{},session{};
    if(!GetTokenInformation(token.value,TokenStatistics,&stats,sizeof(stats),&length)||length!=sizeof(stats)
        || !GetTokenInformation(token.value,TokenElevation,&elevation,sizeof(elevation),&length)
        || length!=sizeof(elevation)||elevation.TokenIsElevated
        || !GetTokenInformation(token.value,TokenSessionId,&session,sizeof(session),&length)
        || length!=sizeof(session)||!session
        || !GetTokenInformation(token.value,TokenIntegrityLevel,label.data(),static_cast<DWORD>(label.size()),&length)
        || length<sizeof(TOKEN_MANDATORY_LABEL))return {};
    const auto s=reinterpret_cast<const TOKEN_MANDATORY_LABEL*>(label.data())->Label.Sid;
    SID_IDENTIFIER_AUTHORITY authority=SECURITY_MANDATORY_LABEL_AUTHORITY;
    if(!s||!IsValidSid(s)||*GetSidSubAuthorityCount(s)!=1||*GetSidSubAuthority(s,0)!=SECURITY_MANDATORY_MEDIUM_RID
        || std::memcmp(GetSidIdentifierAuthority(s),&authority,sizeof(authority))!=0)return {};
    return Logon{stats.AuthenticationId,session};
}
bool same_logon(const Logon& a,const Logon& b) noexcept {
    return a.session==b.session&&a.auth.LowPart==b.auth.LowPart&&a.auth.HighPart==b.auth.HighPart;
}
}

std::optional<RetiredSupervisedStockFirst> run_supervised_stock_first_once(
    SupervisedStockFirstRequest&& supplied,AwardedStockOriginController& origin) noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set()||!standard_interactive_token())return {};
    try {
        auto r=std::move(supplied);
        const auto self=GetCurrentProcess();
        if(!live(r)||!r.supervisor_image||!r.issuer_image||r.supervisor.pid!=GetCurrentProcessId()
            ||r.original.release.channel!=2||r.original.release.flavor!=1
            ||!managed_install_scope_shape(r.original.release)||r.challenge==Digest{}||r.original_binding==Digest{}
            ||r.exact_target.pinned_inventory()!=r.original.inventory
            ||r.supervisor_image->corroborate_inherited(self,Role::launcher,r.supervisor.session)!=r.supervisor
            ||!distinct_dirs(*r.supervisor_image,*r.issuer_image)||!distinct_dirs(*r.supervisor_image,r.exact_target)
            ||!distinct_dirs(*r.issuer_image,r.exact_target)||!origin.permits(r)||!live(r))return {};
        const auto supervisor_token=medium_logon(self);
        if(!supervisor_token||supervisor_token->session!=r.supervisor.session)return {};
        FirstCustodyPipe pipe;
        pipe.local_image=r.supervisor_image;
        pipe.peer_image=r.issuer_image;
        pipe.local=r.supervisor;
        pipe.challenge=r.challenge;
        pipe.original_binding=r.original_binding;
        pipe.original=r.original;
        pipe.current=r.current;
        pipe.held_original=r.held_original;
        auto listener=PreparedFirstCustodyListener::bind_once(pipe);
        // Independently measure and pin the observer target before any stock
        // process starts, under the same original unextended lease.
        auto target=HeldInstallation::pin(r.exact_target.bound_directory(),r.original.inventory);
        if(!listener||!target||!r.exact_target.unchanged()||
            !same_held_file(target->held_directory(),r.exact_target.held_directory())||
            !same_held_file(target->image(Role::launcher),r.exact_target.image(Role::launcher))||!live(r))return {};

        // No active-count cap: the supervised issuer must run its own bounded
        // Role4 verifier and lower launcher. No breakaway. Only the original
        // authority's one prepared bootstrap endpoint and its already held
        // query-only exact process locator may be inherited (plus inert NUL).
        auto endpoint=origin.take_prepared_issuer_bootstrap_once(r);
        Handle inherited;
        Handle inert_output, inherited_supervisor;
        SECURITY_ATTRIBUTES inherit_inert{sizeof(SECURITY_ATTRIBUTES),nullptr,TRUE};
        if(!endpoint||!same_stock_bootstrap_lease(endpoint->lease,r.held_original)||endpoint->current!=r.current
            ||endpoint->cutoff!=r.original.release.original_cutoff
            ||!approved_stock_bootstrap_peer(*endpoint,false,true)
            ||!DuplicateHandle(self,endpoint->endpoint.value,self,&inherited.value,
                stock_bootstrap_receive_rights,TRUE,0)
            ||!stock_bootstrap_endpoint(inherited.value,true)
            ||!DuplicateHandle(self,endpoint->process.value,self,&inherited_supervisor.value,query_process,TRUE,0)
            ||!stock_bootstrap_access(inherited_supervisor.value,query_process)||!live(r))return {};
        inert_output=Handle(CreateFileW(L"NUL",GENERIC_WRITE,FILE_SHARE_READ|FILE_SHARE_WRITE,
            &inherit_inert,OPEN_EXISTING,FILE_ATTRIBUTE_NORMAL,nullptr));
        if(!inert_output||GetFileType(inert_output.value)!=FILE_TYPE_CHAR)return {};
        HANDLE inherited_only[]{inherited.value,inert_output.value,inherited_supervisor.value};
        Handle job(CreateJobObjectW(nullptr,nullptr));
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
        policy.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if(!job||!SetInformationJobObject(job.value,JobObjectExtendedLimitInformation,&policy,sizeof(policy)))return {};
        SIZE_T size{};
        (void)InitializeProcThreadAttributeList(nullptr,2,0,&size);
        if(!size||size>65536)return {};
        std::vector<unsigned char> storage(size);
        auto attrs=reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.data());
        if(!InitializeProcThreadAttributeList(attrs,2,0,&size))return {};
        struct Drop {LPPROC_THREAD_ATTRIBUTE_LIST attrs;~Drop(){DeleteProcThreadAttributeList(attrs);}} hold{attrs};
        if(!UpdateProcThreadAttribute(attrs,0,PROC_THREAD_ATTRIBUTE_JOB_LIST,&job.value,sizeof(HANDLE),nullptr,nullptr)
            ||!UpdateProcThreadAttribute(attrs,0,PROC_THREAD_ATTRIBUTE_HANDLE_LIST,inherited_only,
                sizeof(inherited_only),nullptr,nullptr))return {};
        STARTUPINFOEXW start{};
        start.StartupInfo.cb=sizeof(start);
        start.StartupInfo.dwFlags=STARTF_USESTDHANDLES;
        start.StartupInfo.hStdInput=inherited.value;
        start.StartupInfo.hStdOutput=inert_output.value;
        // The dedicated reviewed child strips this non-writable descriptor
        // before code can consume the independently supplied approval.
        start.StartupInfo.hStdError=inherited_supervisor.value;
        start.lpAttributeList=attrs;
        PROCESS_INFORMATION created{};
        const auto exe=r.issuer_image->bound_directory()+L"\\pressense-launcher.exe";
        auto command=L"\""+exe+L"\"";
        if(!r.issuer_image->unchanged()||!live(r)||
            !CreateProcessW(exe.c_str(),command.data(),nullptr,nullptr,TRUE,
                EXTENDED_STARTUPINFO_PRESENT|CREATE_SUSPENDED|CREATE_NO_WINDOW,
                nullptr,r.issuer_image->bound_directory().c_str(),&start.StartupInfo,&created))return {};
        Handle issuer(created.hProcess), thread(created.hThread);
        inherited=Handle{};
        inert_output=Handle{};
        inherited_supervisor=Handle{};
        endpoint->endpoint=Handle{};
        BOOL belongs{};
        const auto measured=r.issuer_image->corroborate_parked(issuer.value,Role::launcher,r.supervisor.session);
        const auto issuer_token=medium_logon(issuer.value);
        if(!measured||measured->pid!=created.dwProcessId||measured->creation<r.supervisor.creation||
            !issuer_token||!same_logon(*supervisor_token,*issuer_token)
            ||GetProcessIdOfThread(thread.value)!=measured->pid
            ||!IsProcessInJob(issuer.value,job.value,&belongs)||!belongs||!live(r))return {};
        Handle parked_query,authority_job;
        if(!DuplicateHandle(self,issuer.value,self,&parked_query.value,query_process,FALSE,0)
            ||!DuplicateHandle(self,job.value,self,&authority_job.value,JOB_OBJECT_QUERY,FALSE,0))return {};
        auto registered=origin.publish_while_parked(parked_query.value,authority_job.value,*measured,r);
        if(!registered||!registered->matches_parked(parked_query.value,authority_job.value,*measured,r)
            ||r.issuer_image->corroborate_parked(issuer.value,Role::launcher,r.supervisor.session)!=measured
            ||!live(r))return {};
        if(!DuplicateHandle(self,issuer.value,self,&pipe.peer_process.value,query_process|PROCESS_DUP_HANDLE,FALSE,0)
            ||!registered->publish_bootstrap_before_resume(parked_query.value,authority_job.value,*measured,r)
            ||!registered->matches_parked(parked_query.value,authority_job.value,*measured,r)
            ||!live(r)||ResumeThread(thread.value)!=1)return {};
        pipe.peer=*measured;
        if(!target->unchanged()||!r.exact_target.unchanged()||!live(r))return {};
        auto receiver=MeasuredFirstCustodyReceiver::accept_measured(std::move(*listener),std::move(pipe),std::move(*target));
        if(!receiver||!registered->still_held(*measured,r)||!receiver->retain_exact_parked_once()
            ||!registered->still_held(*measured,r)||!receiver->retain_exact_acknowledgment_once())return {};
        while(live(r)&&registered->still_held(*measured,r)){
            const auto exited=WaitForSingleObject(issuer.value,1);
            if(exited==WAIT_TIMEOUT)continue;
            DWORD code{};
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION state{};
            if(exited!=WAIT_OBJECT_0||!GetExitCodeProcess(issuer.value,&code)||code!=0
                ||!QueryInformationJobObject(job.value,JobObjectBasicAccountingInformation,&state,sizeof(state),nullptr))return {};
            // The process wait and Job accounting updates are independent.
            if(state.ActiveProcesses){Sleep(1);continue;}
            auto exact=receiver->take_exact_retired_once();
            if(!exact||!live(r)||!registered->still_held(*measured,r)||!exact->original_naturally_retired())return {};
            return RetiredSupervisedStockFirst{std::move(r),std::move(registered),std::move(*exact)};
        }
    }catch(...){}
    return {};
}
}
