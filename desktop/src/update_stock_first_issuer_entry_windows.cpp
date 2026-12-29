#include "update_stock_first_issuer_source_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#if defined(PRESSENSE_REVIEWED_STOCK_ISSUER_TARGET)
#include "update_owner_enable_windows.hpp"
#endif

#include <utility>
#include <cstdio>
#include <io.h>

int WINAPI wWinMain(HINSTANCE,HINSTANCE,PWSTR command,int) {
    using namespace pressense::bootstrap;
    const auto deny=static_cast<int>(LauncherExit::denied);
    const auto fenced=static_cast<int>(LauncherExit::fenced);
    if(!command||*command||!standard_interactive_token())return deny;
    const auto inherited=GetStdHandle(STD_INPUT_HANDLE);
    const auto sink=GetStdHandle(STD_OUTPUT_HANDLE);
    // The scoped parent creates NUL; here check type/separation, not identity.
    if(!sink||sink==INVALID_HANDLE_VALUE||sink==inherited||
        GetFileType(sink)!=FILE_TYPE_CHAR||!stock_bootstrap_endpoint(inherited,true))return deny;
#if defined(PRESSENSE_REVIEWED_STOCK_ISSUER_TARGET)
    STARTUPINFOW startup{};
    startup.cb=sizeof(startup);
    GetStartupInfoW(&startup);
    const auto raw_process=startup.hStdError;
    constexpr DWORD query=PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE;
    DWORD ownership{};
    if(!(startup.dwFlags&STARTF_USESTDHANDLES)||startup.hStdInput!=inherited||startup.hStdOutput!=sink
        ||!raw_process||raw_process==INVALID_HANDLE_VALUE||raw_process==sink||raw_process==inherited
        ||GetStdHandle(STD_ERROR_HANDLE)!=raw_process||!GetHandleInformation(raw_process,&ownership)
        ||!(ownership&HANDLE_FLAG_INHERIT)||!stock_bootstrap_access(raw_process,query)
        ||!GetProcessId(raw_process)||GetProcessId(raw_process)==GetCurrentProcessId()
        ||WaitForSingleObject(raw_process,0)!=WAIT_TIMEOUT)return deny;
    Handle parked_supervisor;
    const auto current_process=GetCurrentProcess();
    if(!DuplicateHandle(current_process,raw_process,current_process,&parked_supervisor.value,query,FALSE,0)
        ||!stock_bootstrap_access(parked_supervisor.value,query))return deny;
    // CRT may own the inherited descriptor, or report its documented -2
    // no-underlying-stream sentinel. Anything else is an unsafe mismatch.
    const auto stderr_fd=_fileno(stderr);
    const auto crt_error=stderr_fd==-2?static_cast<intptr_t>(-2):
        (stderr_fd>=0?_get_osfhandle(stderr_fd):static_cast<intptr_t>(-1));
    if(crt_error!=reinterpret_cast<intptr_t>(raw_process)&&crt_error!=-2)return deny;
    if(!SetStdHandle(STD_ERROR_HANDLE,nullptr))return deny;
    if(crt_error==-2){
        if(!CloseHandle(raw_process))return deny;
    }else if(std::fclose(stderr)!=0)return deny;
#else
    if(GetStdHandle(STD_ERROR_HANDLE)!=sink)return deny;
#endif
    const auto fd=_fileno(stdin);
    if(fd<0||_get_osfhandle(fd)!=reinterpret_cast<intptr_t>(inherited))return deny;
    Handle bootstrap;
    const auto self=GetCurrentProcess();
    if(!DuplicateHandle(self,inherited,self,&bootstrap.value,stock_bootstrap_receive_rights,FALSE,0)||
        !stock_bootstrap_endpoint(bootstrap.value,false)||!SetStdHandle(STD_INPUT_HANDLE,nullptr)||
        std::fclose(stdin)!=0)return deny;
    // fclose closed the original CRT-owned handle; never pass its value on.
    // Independent expectation cannot read the only remaining pipe capability.
    auto peer=take_approved_stock_bootstrap_peer_once();
    if(!peer||peer->endpoint)return deny;
#if defined(PRESSENSE_REVIEWED_STOCK_ISSUER_TARGET)
    // The inherited handle only vetoes a mismatched independently approved
    // process; the peer factory never receives it and cannot derive approval.
    if(!same_enable_object(parked_supervisor.value,peer->process.value))return deny;
#endif
    peer->endpoint=std::move(bootstrap);
    if(!approved_stock_bootstrap_peer(*peer,false))return deny;
    auto program=acquire_stock_first_program(*peer);
    if(!approved_stock_bootstrap_peer(*peer,false))return deny;
    if(!program||program->owner.current!=peer->current||!same_stock_bootstrap_lease(program->owner.original,peer->lease)||
        program->owner.expected.subject.release.original_cutoff!=peer->cutoff)return deny;
    const bool handoff=program->purpose==StockFirstProgramPurpose::handoff_original_to_supervisor;
    const bool legacy=program->purpose==StockFirstProgramPurpose::legacy_qualification;
    if((!handoff&&!legacy) || (handoff&&(!program->supervisor_pipe||program->complete))
        || (legacy&&(!program->complete||program->supervisor_pipe))) return deny;
    const auto original=program->owner.original;
    const auto current=program->owner.current;
    const auto cutoff=program->owner.expected.subject.release.original_cutoff;
    const auto live=[&]() noexcept {
        return cutoff&&GetTickCount64()<cutoff&&current(original.get())&&GetTickCount64()<cutoff;
    };
    if(!live())return deny;
    std::shared_ptr<FirstAcknowledgmentCustodian> custody;
    if(handoff){
        if(program->supervisor_pipe->original!=program->owner.expected.subject)return deny;
        custody=MeasuredFirstCustodySender::connect_measured(std::move(*program->supervisor_pipe));
        if(!custody)return deny;
    }
    auto owner=StockFirstParent::launch_once(std::move(program->owner),std::move(custody));
    // A failure after the verified first ACK could still have escaped to the
    // original custodian. Nothing authorizes a retry on this invocation.
    if(!owner)return handoff?fenced:deny;
    if(handoff){
        // Success here means original acknowledgment + natural retirement
        // only. The independent custodian proves it before a fresh startup.
        return owner->retire() && live() && owner->current()
            ? static_cast<int>(LauncherExit::completed) : fenced;
    }
    const auto scoped=[](void* held) noexcept {return static_cast<StockFirstParent*>(held)->current();};
    const auto result=live()&&owner->current()
        ?program->complete(*owner,scoped,owner.get()):LauncherExit::fenced;
    const bool same=live()&&owner->current();
    if(!owner->retire()||!same||!live()||!owner->current())return fenced;
    return static_cast<int>(result==LauncherExit::completed?result:LauncherExit::fenced);
}
