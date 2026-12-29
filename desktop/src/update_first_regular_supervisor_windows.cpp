#include "update_first_regular_supervisor_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#include <atomic>
#include <utility>

namespace pressense::bootstrap {
namespace {
bool fresh(const IndependentFirstRegularGrant& grant) noexcept {
    const auto now=GetTickCount64();
    return now<grant.fresh_cutoff&&grant.fresh_cutoff-now<=5000&&grant.challenge!=Digest{};
}
bool lone_parked(HANDLE process,HANDLE thread,HANDLE job,const ChildIdentity& identity) noexcept {
    JOBOBJECT_BASIC_PROCESS_ID_LIST processes{};
    BOOL member{};
    return process&&thread&&job&&identity.pid&&identity.session&&identity.creation&&
        GetProcessId(process)==identity.pid&&GetProcessIdOfThread(thread)==identity.pid&&
        WaitForSingleObject(process,0)==WAIT_TIMEOUT&&IsProcessInJob(process,job,&member)&&member&&
        QueryInformationJobObject(job,JobObjectBasicProcessIdList,&processes,sizeof(processes),nullptr)&&
        processes.NumberOfAssignedProcesses==1&&processes.NumberOfProcessIdsInList==1&&processes.ProcessIdList[0]==identity.pid;
}
}
std::optional<FirstRegularExecution> launch_regular_first_under_supervision(
    ObservedFirstAcknowledgment&& genuine,const IndependentFirstRegularGrant& requested,
    OriginalFirstRegularController& original) noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set()||!standard_interactive_token())return {};
    try {
        const auto exact=requested;
        const auto& active=genuine.exact_target();
        const auto& subject=genuine.subject();
        DWORD session{};
        if(exact.enrolled!=subject.enrollment||!fresh(exact)||!genuine.original_naturally_retired()||
            subject.inventory!=active.pinned_inventory()||!active.unchanged()||
            subject.release.channel!=2||subject.release.flavor!=1||!managed_install_scope_shape(subject.release)||
            !ProcessIdToSessionId(GetCurrentProcessId(),&session)||session!=genuine.identity().session||
            !original.permits_before_park(genuine,exact)||!fresh(exact))return {};
        Handle job(CreateJobObjectW(nullptr,nullptr));
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
        // Normal launcher, Desktop, monitoring and checked helpers are all
        // inside this new protected Job. The original FIRST Job is retired.
        limits.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if(!job||!SetInformationJobObject(job.value,JobObjectExtendedLimitInformation,&limits,sizeof(limits)))return {};
        SIZE_T n{};
        (void)InitializeProcThreadAttributeList(nullptr,1,0,&n);
        if(!n||n>65536)return {};
        std::vector<unsigned char> storage(n);
        const auto attr=reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.data());
        if(!InitializeProcThreadAttributeList(attr,1,0,&n))return {};
        struct Drop final { LPPROC_THREAD_ATTRIBUTE_LIST value; ~Drop(){DeleteProcThreadAttributeList(value);} } attrs{attr};
        if(!UpdateProcThreadAttribute(attr,0,PROC_THREAD_ATTRIBUTE_JOB_LIST,&job.value,sizeof(HANDLE),nullptr,nullptr))
            return {};
        STARTUPINFOEXW startup{};
        startup.StartupInfo.cb=sizeof(startup);
        startup.lpAttributeList=attr;
        PROCESS_INFORMATION created{};
        const auto image=active.bound_directory()+L"\\pressense-launcher.exe";
        auto command=L"\""+image+L"\"";
        if(!active.unchanged()||!fresh(exact)||!CreateProcessW(image.c_str(),command.data(),nullptr,nullptr,FALSE,
            EXTENDED_STARTUPINFO_PRESENT|CREATE_SUSPENDED|CREATE_NO_WINDOW,nullptr,active.bound_directory().c_str(),
            &startup.StartupInfo,&created))return {};
        Handle launcher(created.hProcess),thread(created.hThread);
        const auto id=active.corroborate_parked(launcher.value,Role::launcher,session);
        if(!id||id->pid!=created.dwProcessId||id->pid==genuine.identity().pid||id->creation<=genuine.identity().creation||
            !lone_parked(launcher.value,thread.value,job.value,*id)||!fresh(exact)||!genuine.original_naturally_retired())return {};
        const auto self=GetCurrentProcess();
        Handle narrow_launcher,narrow_job;
        if(!DuplicateHandle(self,launcher.value,self,&narrow_launcher.value,PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,0)||
            !DuplicateHandle(self,job.value,self,&narrow_job.value,JOB_OBJECT_QUERY,FALSE,0))return {};
        auto bridge=original.register_while_parked(narrow_launcher.value,narrow_job.value,*id,genuine,exact);
        if(!bridge||!bridge->same_parked_original(narrow_launcher.value,narrow_job.value,*id,exact)||
            !lone_parked(launcher.value,thread.value,job.value,*id)||
            active.corroborate_parked(launcher.value,Role::launcher,session)!=id||!fresh(exact))return {};
        // Retain both original and new ownership before the irreversible
        // process resume boundary. Controller separately retains these roles.
        FirstRegularExecution result{std::move(genuine),std::move(bridge),std::move(launcher),std::move(job),*id,exact};
        if(ResumeThread(thread.value)!=1)return result;
        if(result.independent->read_exact_actual_takeover(narrow_launcher.value,narrow_job.value,*id,exact)&&fresh(exact))
            result.effect=FirstRegularEffect::confirmed;
        return result;
    }catch(...){return {};}
}
std::optional<FirstEnrollmentRuntimeResult> run_protected_first_to_regular_once(
    SupervisedStockFirstRequest&& request,AwardedStockOriginController& stock,
    AwardedRegularFirstHandoff& regular) noexcept {
    auto exact=run_supervised_stock_first_once(std::move(request),stock);
    if(!exact||!exact->protected_publication||!exact->observed.original_naturally_retired())return {};
    const auto grant=regular.approve_actual_retirement(*exact);
    if(!grant||grant->enrolled!=exact->original.original.enrollment||!fresh(*grant)||
        grant->challenge==exact->original.challenge||!exact->observed.original_naturally_retired())return {};
    auto started=launch_regular_first_under_supervision(std::move(exact->observed),*grant,regular);
    if(!started)return {};
    // Preserve the exact original protected stock record even when the
    // independently supervised regular launch is now fenced.
    return FirstEnrollmentRuntimeResult{std::move(exact->original),std::move(exact->protected_publication),std::move(*started)};
}
}