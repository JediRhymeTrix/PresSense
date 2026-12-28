#include "update_disposable_supplier_windows.hpp"
#include "update_standard_interactive_windows.hpp"

namespace pressense::bootstrap {
DisposableStartupIntake stage_disposable_from_native_entry() noexcept {
    constexpr auto deny=DisposableStartupIntake::denied;
    STARTUPINFOW inherited{};
    inherited.cb=sizeof(inherited);
    GetStartupInfoW(&inherited);
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    if (!(inherited.dwFlags&STARTF_USESTDHANDLES) || !inherited.hStdOutput || inherited.hStdOutput==INVALID_HANDLE_VALUE
        || !QueryInformationJobObject(inherited.hStdOutput,JobObjectExtendedLimitInformation,&limits,sizeof(limits),nullptr))
        return DisposableStartupIntake::ordinary;
    // A native Job occupying the reserved startup slot must not fall back
    // to Alpha enrollment, ordinary managed startup, or recovery.
    constexpr DWORD required=JOB_OBJECT_LIMIT_ACTIVE_PROCESS|JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if(!standard_interactive_token() || limits.BasicLimitInformation.LimitFlags!=required
        || limits.BasicLimitInformation.ActiveProcessLimit!=1) return deny;
    DWORD pipe_flags{},issuer_flags{},job_flags{},issuer_session{};
    ULONG server{};
    BOOL in_job=FALSE;
    const auto self=GetCurrentProcess();
    DisposableInheritedTransport input;
    input.issuer_pid=GetProcessId(inherited.hStdError);
    if (!input.issuer_pid || input.issuer_pid==GetCurrentProcessId()
        || !ProcessIdToSessionId(input.issuer_pid,&issuer_session)
        || !ProcessIdToSessionId(GetCurrentProcessId(),&input.session)
        || !input.session || input.session!=issuer_session
        || GetFileType(inherited.hStdInput)!=FILE_TYPE_PIPE
        || !GetNamedPipeServerProcessId(inherited.hStdInput,&server) || server!=input.issuer_pid
        || !GetHandleInformation(inherited.hStdInput,&pipe_flags) || !(pipe_flags&HANDLE_FLAG_INHERIT)
        || !GetHandleInformation(inherited.hStdOutput,&job_flags) || !(job_flags&HANDLE_FLAG_INHERIT)
        || !GetHandleInformation(inherited.hStdError,&issuer_flags) || !(issuer_flags&HANDLE_FLAG_INHERIT)
        || !IsProcessInJob(self,inherited.hStdOutput,&in_job) || !in_job
        || !DuplicateHandle(self,inherited.hStdInput,self,&input.startup_read.value,
            FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE,FALSE,0)
        || !DuplicateHandle(self,inherited.hStdError,self,&input.issuer.value,
            PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,0)
        || !DuplicateHandle(self,inherited.hStdOutput,self,&input.exact_job.value,JOB_OBJECT_QUERY,FALSE,0))
        return deny;

    input.received=receive_disposable_held_startup_once(std::move(input.startup_read),input.issuer.value,GetTickCount64()+2500);
    if (!input.received) return deny;
    auto supplied=acquire_disposable_inherited_supply(input);
    if(!supplied || !supplied->measured_launcher || !supplied->scoped.owner || !supplied->scoped.scratch_root
        || !supplied->scoped.previous || !supplied->scoped.candidate || !supplied->scoped.profile
        || !supplied->scoped.installed_root || !supplied->scoped.installed_profile
        || supplied->scoped.exact_issuer.pid!=input.issuer_pid
        || supplied->scoped.exact_issuer.session!=input.session)
        return deny;
    // This copy roots downstream issuer checks in the real inherited process,
    // never in another process handle proposed by the local supplier.
    supplied->scoped.issuer=std::move(input.issuer);
    return publish_protected_disposable_startup(std::move(supplied->scoped),
        std::move(supplied->measured_launcher),std::move(input.exact_job),*input.received) ? DisposableStartupIntake::staged : deny;
}
}
