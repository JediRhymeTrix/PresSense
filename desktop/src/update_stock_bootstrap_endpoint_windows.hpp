#pragma once
#include "update_stock_cross_token_windows.hpp"
#include "update_first_host_windows.hpp"
#include <winternl.h>

namespace pressense::bootstrap {
inline bool same_stock_bootstrap_lease(const std::shared_ptr<void>& a,
    const std::shared_ptr<void>& b) noexcept {
    return a&&a==b&&!a.owner_before(b)&&!b.owner_before(a);
}
inline constexpr DWORD stock_bootstrap_receive_rights=FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE;
struct ApprovedStockBootstrapPeer final {
    Handle endpoint,process,original_cancel;
    std::shared_ptr<const HeldInstallation> image;
    ChildIdentity server{};
    EnrollmentCurrent current{};
    std::shared_ptr<void> lease;
    std::uint64_t cutoff{};
};
inline bool stock_bootstrap_access(HANDLE file,DWORD expected) noexcept {
    using Query=NTSTATUS(NTAPI*)(HANDLE,OBJECT_INFORMATION_CLASS,PVOID,ULONG,PULONG);
    const auto lib=GetModuleHandleW(L"ntdll.dll");
    const auto symbol=lib?GetProcAddress(lib,"NtQueryObject"):nullptr;
    Query query{};
    static_assert(sizeof(query)==sizeof(symbol));
    std::memcpy(&query,&symbol,sizeof(query));
    PUBLIC_OBJECT_BASIC_INFORMATION access{};
    return file&&file!=INVALID_HANDLE_VALUE&&query
        &&query(file,ObjectBasicInformation,&access,sizeof(access),nullptr)==0
        &&access.GrantedAccess==expected;
}
inline bool stock_bootstrap_cancel(HANDLE event) noexcept {
    using Query=NTSTATUS(NTAPI*)(HANDLE,OBJECT_INFORMATION_CLASS,PVOID,ULONG,PULONG);
    const auto lib=GetModuleHandleW(L"ntdll.dll");
    const auto symbol=lib?GetProcAddress(lib,"NtQueryObject"):nullptr;
    Query query{};
    static_assert(sizeof(query)==sizeof(symbol));
    std::memcpy(&query,&symbol,sizeof(query));
    alignas(PUBLIC_OBJECT_TYPE_INFORMATION) std::array<unsigned char,256> raw{};
    if(!stock_bootstrap_access(event,SYNCHRONIZE)||!query||
        query(event,ObjectTypeInformation,raw.data(),static_cast<ULONG>(raw.size()),nullptr)!=0)return false;
    const auto& name=reinterpret_cast<const PUBLIC_OBJECT_TYPE_INFORMATION*>(raw.data())->TypeName;
    return name.Buffer&&name.Length==5*sizeof(wchar_t)&&std::wstring_view(name.Buffer,5)==L"Event"
        &&WaitForSingleObject(event,0)==WAIT_TIMEOUT;
}
inline bool stock_bootstrap_synchronous(HANDLE pipe) noexcept {
    using Query=NTSTATUS(NTAPI*)(HANDLE,PIO_STATUS_BLOCK,PVOID,ULONG,FILE_INFORMATION_CLASS);
    const auto lib=GetModuleHandleW(L"ntdll.dll");
    const auto symbol=lib?GetProcAddress(lib,"NtQueryInformationFile"):nullptr;
    Query query{};
    static_assert(sizeof(query)==sizeof(symbol));
    std::memcpy(&query,&symbol,sizeof(query));
    IO_STATUS_BLOCK result{};
    ULONG flags{};
    return query&&query(pipe,&result,&flags,sizeof(flags),static_cast<FILE_INFORMATION_CLASS>(16))==0
        &&result.Information==sizeof(flags)&&(flags&0x30u)==0x20u;
}
inline bool stock_bootstrap_endpoint(HANDLE file,bool inherited) noexcept {
    DWORD flags{},info{};
    return file&&file!=INVALID_HANDLE_VALUE&&GetFileType(file)==FILE_TYPE_PIPE
        &&GetNamedPipeInfo(file,&info,nullptr,nullptr,nullptr)&&!(info&PIPE_SERVER_END)
        &&GetHandleInformation(file,&flags)&&bool(flags&HANDLE_FLAG_INHERIT)==inherited
        &&stock_bootstrap_access(file,stock_bootstrap_receive_rights)&&stock_bootstrap_synchronous(file);
}
inline bool approved_stock_bootstrap_peer(const ApprovedStockBootstrapPeer& p,bool inherited,bool local_server=false) noexcept {
    const auto now=GetTickCount64();
    ULONG pid{},session{};
    return p.current&&p.lease&&p.cutoff>now&&p.cutoff-now<=5000&&p.current(p.lease.get())
        &&p.image&&p.process&&stock_bootstrap_cancel(p.original_cancel.value)
        &&((p.server.pid==GetCurrentProcessId())==local_server)
        &&stock_bootstrap_endpoint(p.endpoint.value,inherited)
        &&GetNamedPipeServerProcessId(p.endpoint.value,&pid)&&pid==p.server.pid
        &&GetNamedPipeServerSessionId(p.endpoint.value,&session)&&session==p.server.session
        &&corroborate_approved_cross_token_process(p.process.value,*p.image,p.server,true)
        &&stock_bootstrap_cancel(p.original_cancel.value)
        &&p.current(p.lease.get())&&GetTickCount64()<p.cutoff;
}
}
