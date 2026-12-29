#include "update_stock_psi1_channel_windows.hpp"
#include "update_stock_psi1_record_wire_windows.hpp"
#include "update_stock_cross_token_windows.hpp"
#include <bcrypt.h>
#include <sddl.h>
#include "update_owner_enable_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#include <winternl.h>
#include <algorithm>
#include <atomic>
#include <cstring>
#include <span>

namespace pressense::bootstrap {
namespace {
constexpr DWORD record_rights=FILE_READ_DATA|FILE_READ_ATTRIBUTES|READ_CONTROL|SYNCHRONIZE;
constexpr DWORD proc_rights=PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE;
constexpr size_t request_size=84,response_size=148;
using Request=std::array<unsigned char,request_size>;
using Response=std::array<unsigned char,response_size>;
bool current(const ApprovedStockPsi1Channel& x) noexcept {
    const auto now=GetTickCount64(),until=x.subject.release.original_cutoff;
    return x.current&&x.lease&&now<until&&until-now<=5000
        &&stock_bootstrap_cancel(x.original_cancel.value)&&x.current(x.lease.get())&&GetTickCount64()<until;
}
bool overlapped_pipe(HANDLE h) noexcept {
    using Function=NTSTATUS(NTAPI*)(HANDLE,PIO_STATUS_BLOCK,PVOID,ULONG,FILE_INFORMATION_CLASS);
    const auto lib=GetModuleHandleW(L"ntdll.dll");
    const auto sym=lib?GetProcAddress(lib,"NtQueryInformationFile"):nullptr;
    Function f{};
    static_assert(sizeof(f)==sizeof(sym));
    std::memcpy(&f,&sym,sizeof(f));
    IO_STATUS_BLOCK done{};
    ULONG mode{};
    return f&&f(h,&done,&mode,sizeof(mode),static_cast<FILE_INFORMATION_CLASS>(16))==0
        &&done.Information==sizeof(mode)&&!(mode&(0x10u|0x20u));
}
bool exact_channel(const ApprovedStockPsi1Channel& x,bool server) noexcept {
    const auto h=x.endpoint.value;
    const auto& s=server?x.local:x.remote;
    const auto& c=server?x.remote:x.local;
    ULONG sp{},cp{},ss{},cs{};
    DWORD info{},mode{},flags{};
    return x.endpoint&&x.peer&&x.local_image&&x.peer_image&&x.local.pid==GetCurrentProcessId()
        &&x.local.pid!=x.remote.pid&&x.challenge!=Digest{}&&x.binding!=Digest{}&&current(x)
        &&GetFileType(h)==FILE_TYPE_PIPE&&overlapped_pipe(h)&&GetHandleInformation(h,&flags)&&!(flags&HANDLE_FLAG_INHERIT)
        &&GetNamedPipeInfo(h,&info,nullptr,nullptr,nullptr)&&(info&PIPE_TYPE_MESSAGE)&&bool(info&PIPE_SERVER_END)==server
        &&GetNamedPipeHandleStateW(h,&mode,nullptr,nullptr,nullptr,nullptr,0)&&(mode&PIPE_READMODE_MESSAGE)&&!(mode&PIPE_NOWAIT)
        &&GetNamedPipeServerProcessId(h,&sp)&&sp==s.pid&&GetNamedPipeClientProcessId(h,&cp)&&cp==c.pid
        &&GetNamedPipeServerSessionId(h,&ss)&&ss==s.session&&GetNamedPipeClientSessionId(h,&cs)&&cs==c.session
        &&corroborate_approved_cross_token_process(GetCurrentProcess(),*x.local_image,x.local,true)
        &&corroborate_approved_cross_token_process(x.peer.value,*x.peer_image,x.remote,true)&&current(x);
}
template<class B> bool io(const ApprovedStockPsi1Channel& x,bool server,bool send,B& data) noexcept {
    if(!exact_channel(x,server))return false;
    Handle done(CreateEventW(nullptr,TRUE,FALSE,nullptr));
    if(!done)return false;
    const auto h=x.endpoint.value;
    OVERLAPPED op{};
    op.hEvent=done.value;
    DWORD count{};
    const auto n=static_cast<DWORD>(data.size());
    const auto issued=send?WriteFile(h,data.data(),n,&count,&op):ReadFile(h,data.data(),n,&count,&op);
    if(!issued){
        if(GetLastError()!=ERROR_IO_PENDING)return false;
        const HANDLE waiters[]{x.peer.value,done.value};
        while(current(x)){
            const auto wait=WaitForMultipleObjects(2,waiters,FALSE,5);
            if(wait==WAIT_TIMEOUT)continue;
            if(wait==WAIT_OBJECT_0+1)
                return GetOverlappedResult(h,&op,&count,FALSE)&&count==n&&exact_channel(x,server);
            break;
        }
        (void)CancelIoEx(h,&op);
        // Drain this specific stack OVERLAPPED before destroying it.
        (void)GetOverlappedResult(h,&op,&count,TRUE);
        return false;
    }
    return count==n&&exact_channel(x,server);
}
template<class T> void put(std::span<unsigned char> a,size_t offset,T value) noexcept {
    for(size_t i{};i<sizeof(T);++i)a[offset+i]=static_cast<unsigned char>(value>>(i*8));
}
template<class T> T get(std::span<const unsigned char> a,size_t offset) noexcept {
    T v{};
    for(size_t i{};i<sizeof(T);++i)v|=static_cast<T>(a[offset+i])<<(i*8);
    return v;
}
Request pack(const ApprovedStockPsi1Channel& x,const ChildIdentity& issuer) noexcept {
    Request out{};
    out[0]='P';out[1]='S';out[2]='Q';out[3]='1';
    std::copy(x.challenge.begin(),x.challenge.end(),out.begin()+4);
    std::copy(x.binding.begin(),x.binding.end(),out.begin()+36);
    put(out,68,issuer.pid);put(out,72,issuer.session);put(out,76,issuer.creation);
    return out;
}
bool strict_readonly(HANDLE file) noexcept {
    using Query=NTSTATUS(NTAPI*)(HANDLE,OBJECT_INFORMATION_CLASS,PVOID,ULONG,PULONG);
    const auto lib=GetModuleHandleW(L"ntdll.dll");
    const auto sym=lib?GetProcAddress(lib,"NtQueryObject"):nullptr;
    Query query{};
    static_assert(sizeof(query)==sizeof(sym));
    std::memcpy(&query,&sym,sizeof(query));
    PUBLIC_OBJECT_BASIC_INFORMATION info{};
    DWORD flags{};
    FILE_ATTRIBUTE_TAG_INFO attrs{};
    FILE_STANDARD_INFO st{};
    return query&&query(file,ObjectBasicInformation,&info,sizeof(info),nullptr)==0
        &&info.GrantedAccess==record_rights&&GetHandleInformation(file,&flags)&&!(flags&HANDLE_FLAG_INHERIT)
        &&GetFileType(file)==FILE_TYPE_DISK&&GetFileInformationByHandleEx(file,FileAttributeTagInfo,&attrs,sizeof(attrs))
        &&!(attrs.FileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)&&GetFileInformationByHandleEx(file,FileStandardInfo,&st,sizeof(st))
        &&!st.Directory&&!st.DeletePending&&st.NumberOfLinks==1&&st.EndOfFile.QuadPart>0&&st.EndOfFile.QuadPart<=4096
        &&stock_admin_protected_record(file);
}
bool same_record(HANDLE h,const FILE_ID_INFO& id) noexcept {
    FILE_ID_INFO actual{};
    return strict_readonly(h)&&id.VolumeSerialNumber
        &&std::any_of(std::begin(id.FileId.Identifier),std::end(id.FileId.Identifier),[](auto v){return v!=0;})
        &&GetFileInformationByHandleEx(h,FileIdInfo,&actual,sizeof(actual))
        &&actual.VolumeSerialNumber==id.VolumeSerialNumber
        &&std::memcmp(id.FileId.Identifier,actual.FileId.Identifier,sizeof(id.FileId.Identifier))==0;
}
bool exact_record(HANDLE h,const FILE_ID_INFO& id,const Digest& sha) noexcept {
    return sha!=Digest{}&&same_record(h,id)&&HeldInstallation::digest_held_regular(h)==sha;
}
bool request_matches(const ApprovedStockPsi1Channel& s,const SupervisedStockFirstRequest& r) noexcept {
    return r.supervisor_image&&r.issuer_image&&s.local==r.supervisor&&s.subject==r.original
        &&s.challenge==r.challenge&&s.binding==r.original_binding&&s.current==r.current&&same_stock_bootstrap_lease(s.lease,r.held_original)
        &&r.exact_target.unchanged()&&r.exact_target.pinned_inventory()==s.subject.inventory&&current(s);
}
bool bootstrap_server(HANDLE pipe,const SupervisedStockFirstRequest& r) noexcept {
    ULONG sp{},ss{},cp{},cs{};
    DWORD mode{},flags{},out{},state{};
    return pipe&&GetFileType(pipe)==FILE_TYPE_PIPE&&stock_bootstrap_synchronous(pipe)
        &&stock_bootstrap_access(pipe,FILE_WRITE_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE)
        &&GetNamedPipeHandleStateW(pipe,&state,nullptr,nullptr,nullptr,nullptr,0)&&(state&PIPE_NOWAIT)
        &&GetHandleInformation(pipe,&flags)&&!(flags&HANDLE_FLAG_INHERIT)
        &&GetNamedPipeInfo(pipe,&mode,&out,nullptr,nullptr)&&(mode&PIPE_SERVER_END)&&(mode&PIPE_TYPE_MESSAGE)
        &&out>=4096&&GetNamedPipeServerProcessId(pipe,&sp)&&sp==r.supervisor.pid
        &&GetNamedPipeClientProcessId(pipe,&cp)&&cp==r.supervisor.pid
        &&GetNamedPipeServerSessionId(pipe,&ss)&&ss==r.supervisor.session
        &&GetNamedPipeClientSessionId(pipe,&cs)&&cs==r.supervisor.session;
}
struct Registered final : RegisteredStockOriginal {
    ApprovedStockPsi1Channel origin;
    Handle issuer,job,record,bootstrap,cancel;
    ChildIdentity id;
    FILE_ID_INFO file{};
    Digest sha{};
    bool bootstrap_attempted{};
    Registered(ApprovedStockPsi1Channel&& s,Handle&& p,Handle&& j,Handle&& row,ChildIdentity i,FILE_ID_INFO f,Digest d) noexcept
        :origin(std::move(s)),issuer(std::move(p)),job(std::move(j)),record(std::move(row)),id(i),file(f),sha(d){}
    bool matches_parked(HANDLE p,HANDLE j,const ChildIdentity& child,const SupervisedStockFirstRequest& r) noexcept override {
        BOOL member{};
        return same_enable_object(p,issuer.value)&&same_enable_object(j,job.value)
            &&IsProcessInJob(issuer.value,job.value,&member)&&member&&is_held(child,r,true);
    }
    bool publish_bootstrap_before_resume(HANDLE p,HANDLE j,const ChildIdentity& child,
            const SupervisedStockFirstRequest& r) noexcept override {
        if(std::exchange(bootstrap_attempted,true)||!matches_parked(p,j,child,r)
            ||!bootstrap_server(bootstrap.value,r)||!cancel||WaitForSingleObject(cancel.value,0)!=WAIT_TIMEOUT
            ||!exact_record(record.value,file,sha))return false;
        std::array<unsigned char,4096> bytes{};
        LARGE_INTEGER zero{},size{};
        DWORD got{};
        if(!GetFileSizeEx(record.value,&size)||size.QuadPart<=4||size.QuadPart>static_cast<LONGLONG>(bytes.size())
            ||!SetFilePointerEx(record.value,zero,nullptr,FILE_BEGIN)
            ||!ReadFile(record.value,bytes.data(),static_cast<DWORD>(size.QuadPart),&got,nullptr)
            ||got!=static_cast<DWORD>(size.QuadPart)||std::memcmp(bytes.data(),"PSI1",4)!=0
            ||!matches_parked(p,j,child,r))return false;
        // Commissioning configures a synchronous MESSAGE|NOWAIT endpoint
        // and enough empty pipe quota for the single bounded PSI1 message.
        // One write only: short/zero writes fence instead of retrying.
        DWORD sent{};
        if(!WriteFile(bootstrap.value,bytes.data(),got,&sent,nullptr))return false;
        // Keep server connected and original scope held while the issuer reads.
        return sent==got&&WaitForSingleObject(cancel.value,0)==WAIT_TIMEOUT&&matches_parked(p,j,child,r);
    }
    bool still_held(const ChildIdentity& child,const SupervisedStockFirstRequest& r) noexcept override {
        return is_held(child,r,false);
    }
    bool is_held(const ChildIdentity& child,const SupervisedStockFirstRequest& r,bool parked) noexcept {
        return request_matches(origin,r)&&child==id
            &&corroborate_approved_cross_token_process(issuer.value,*r.issuer_image,id,parked)
            &&sha!=Digest{}&&same_record(record.value,file)&&current(origin);
    }
};
}
std::optional<PreparedStockBootstrapSend> PreparedStockBootstrapSend::bind_once(
    ApprovedStockBootstrapPeer&& open,Handle&& original_cancel,const SupervisedStockFirstRequest& r) noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set())return {};
    try {
        const auto active=[&]() noexcept {
            const auto tick=GetTickCount64();
            return open.current&&same_stock_bootstrap_lease(open.lease,r.held_original)&&open.current==r.current
                &&open.cutoff==r.original.release.original_cutoff&&tick<open.cutoff&&open.cutoff-tick<=5000
                &&open.current(open.lease.get())&&GetTickCount64()<open.cutoff
                &&original_cancel&&WaitForSingleObject(original_cancel.value,0)==WAIT_TIMEOUT;
        };
        if(open.endpoint||!open.image||open.image!=r.supervisor_image||open.server!=r.supervisor
            ||open.server.pid!=GetCurrentProcessId()||!standard_interactive_token()||!active()
            ||!stock_bootstrap_cancel(original_cancel.value)
            ||!same_enable_object(open.original_cancel.value,original_cancel.value)
            ||!corroborate_approved_cross_token_process(open.process.value,*open.image,open.server,true))return {};
        Handle token;
        if(!OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&token.value))return {};
        alignas(TOKEN_GROUPS) std::array<unsigned char,256> storage{};
        DWORD count{};
        if(!GetTokenInformation(token.value,TokenLogonSid,storage.data(),static_cast<DWORD>(storage.size()),&count)
            ||count<sizeof(TOKEN_GROUPS))return {};
        const auto& slots=*reinterpret_cast<const TOKEN_GROUPS*>(storage.data());
        struct LocalMemory { PWSTR sid{}; PSECURITY_DESCRIPTOR desc{};
            ~LocalMemory(){if(sid)LocalFree(sid);if(desc)LocalFree(desc);} } mem;
        if(slots.GroupCount!=1||!IsValidSid(slots.Groups[0].Sid)
            ||(slots.Groups[0].Attributes&SE_GROUP_LOGON_ID)!=SE_GROUP_LOGON_ID
            ||!ConvertSidToStringSidW(slots.Groups[0].Sid,&mem.sid))return {};
        // Temporary read-end requires FILE_WRITE_ATTRIBUTES solely to set
        // message/NOWAIT. The exported capability drops it and gains nothing.
        const auto sddl=std::wstring(L"D:P(A;;0x00100181;;;")+mem.sid+L")";
        if(!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(),SDDL_REVISION_1,&mem.desc,nullptr))
            return {};
        SECURITY_ATTRIBUTES security{sizeof(security),mem.desc,FALSE};
        std::array<unsigned char,16> random{};
        if(BCryptGenRandom(nullptr,random.data(),static_cast<ULONG>(random.size()),BCRYPT_USE_SYSTEM_PREFERRED_RNG)<0)
            return {};
        std::wstring name=LR"(\\.\pipe\PresSense-Stock-Bootstrap-)";
        constexpr wchar_t hex[]=L"0123456789abcdef";
        for(auto n:random){name+=hex[n>>4];name+=hex[n&15u];}
        Handle server(CreateNamedPipeW(name.c_str(),PIPE_ACCESS_OUTBOUND|FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_MESSAGE|PIPE_READMODE_MESSAGE|PIPE_NOWAIT|PIPE_REJECT_REMOTE_CLIENTS,1,4096,4096,0,&security));
        Handle setup(CreateFileW(name.c_str(),stock_bootstrap_receive_rights|FILE_WRITE_ATTRIBUTES,
            0,nullptr,OPEN_EXISTING,SECURITY_SQOS_PRESENT|SECURITY_IDENTIFICATION,nullptr));
        DWORD mode=PIPE_READMODE_MESSAGE|PIPE_NOWAIT;
        if(!server||!setup||!SetNamedPipeHandleState(setup.value,&mode,nullptr,nullptr)
            ||(!ConnectNamedPipe(server.value,nullptr)&&GetLastError()!=ERROR_PIPE_CONNECTED)||!active())return {};
        Handle writer;
        const auto self=GetCurrentProcess();
        constexpr DWORD write=FILE_WRITE_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE;
        if(!DuplicateHandle(self,setup.value,self,&open.endpoint.value,stock_bootstrap_receive_rights,FALSE,0)
            ||!DuplicateHandle(self,server.value,self,&writer.value,write,FALSE,0)
            ||!approved_stock_bootstrap_peer(open,false,true)||!bootstrap_server(writer.value,r)||!active())return {};
        return PreparedStockBootstrapSend(std::move(open),std::move(writer),std::move(original_cancel));
    }catch(...){return {};}
}
bool RemoteAwardedStockOriginController::permits(const SupervisedStockFirstRequest& r) noexcept {
    return !used_&&standard_interactive_token()&&request_matches(src_,r)&&exact_channel(src_,false);
}
std::optional<ApprovedStockBootstrapPeer> RemoteAwardedStockOriginController::take_prepared_issuer_bootstrap_once(
    const SupervisedStockFirstRequest& r) noexcept {
    if(std::exchange(bootstrap_taken_,true)||!permits(r)||!bootstrap_)return {};
    auto& b=*bootstrap_;
    if(b.client.server!=r.supervisor||!same_stock_bootstrap_lease(b.client.lease,r.held_original)||b.client.current!=r.current
        ||!same_enable_object(b.cancel.value,src_.original_cancel.value)
        ||!same_enable_object(b.client.original_cancel.value,src_.original_cancel.value)
        ||b.client.cutoff!=r.original.release.original_cutoff||!approved_stock_bootstrap_peer(b.client,false,true)
        ||!bootstrap_server(b.server.value,r)||!b.cancel||WaitForSingleObject(b.cancel.value,0)!=WAIT_TIMEOUT)return {};
    return std::move(b.client);
}
std::unique_ptr<RegisteredStockOriginal> RemoteAwardedStockOriginController::publish_while_parked(
    HANDLE exact,HANDLE exact_job,const ChildIdentity& id,const SupervisedStockFirstRequest& r) noexcept {
    if(!permits(r)||std::exchange(used_,true)||!bootstrap_taken_||!bootstrap_)return {};
    try {
        Handle issuer,job;
        BOOL member{};
        const auto self=GetCurrentProcess();
        if(!DuplicateHandle(self,exact,self,&issuer.value,proc_rights,FALSE,0)
            ||!DuplicateHandle(self,exact_job,self,&job.value,JOB_OBJECT_QUERY,FALSE,0)
            ||!IsProcessInJob(issuer.value,job.value,&member)||!member
            ||r.issuer_image->corroborate_parked(issuer.value,Role::launcher,id.session)!=id)return {};
        auto request=pack(src_,id);
        Response answer{};
        if(!io(src_,false,true,request)||!io(src_,false,false,answer))return {};
        request[3]='2';
        if(!std::equal(request.begin(),request.end(),answer.begin()))return {};
        const auto numeric=get<std::uint64_t>(answer,84);
        if(!numeric||static_cast<std::uint64_t>(static_cast<std::uintptr_t>(numeric))!=numeric)return {};
        HANDLE incoming=reinterpret_cast<HANDLE>(static_cast<std::uintptr_t>(numeric));
        if(!strict_readonly(incoming))return {};
        Handle record(incoming);
        FILE_ID_INFO file{};
        file.VolumeSerialNumber=get<std::uint64_t>(answer,92);
        std::copy_n(answer.begin()+100,sizeof(file.FileId.Identifier),file.FileId.Identifier);
        Digest sha{};
        std::copy_n(answer.begin()+116,sha.size(),sha.begin());
        if(!exact_record(record.value,file,sha)||!current(src_))return {};
        auto held=std::make_unique<Registered>(std::move(src_),std::move(issuer),std::move(job),std::move(record),id,file,sha);
        held->bootstrap=std::move(bootstrap_->server);
        held->cancel=std::move(bootstrap_->cancel);
        if(!held->matches_parked(exact,exact_job,id,r)||!bootstrap_server(held->bootstrap.value,r))return {};
        return held;
    }catch(...){return {};}
}
#if defined(PRESSENSE_PRIVATE_STOCK_ADMIN_RECORD_WORKER)
bool run_awarded_stock_psi1_admin_worker_once(ApprovedStockPsi1Channel&& s,ProtectedStockOriginInput&& original,
    Handle&& issuer,Handle&& job,AwardedStockIssuerRecordProvisioner& provisioner) noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set()||!issuer||!job||original.approved.subject!=s.subject
        ||original.current!=s.current||!same_stock_bootstrap_lease(original.original,s.lease)
        ||!stock_bootstrap_cancel(original.original_cancel.value)
        ||!same_enable_object(original.original_cancel.value,s.original_cancel.value)||!exact_channel(s,true))return false;
    const auto id=original.issuer;
    Request demand{};
    if(!io(s,true,false,demand)||demand!=pack(s,id)||!current(s))return false;
    auto row=write_reviewed_stock_psi1_once(std::move(original),issuer.value,job.value,provisioner);
    if(!row||!exact_record(row->readonly_record.value,row->id,row->sha256)||!current(s)
        ||!provisioner.publish_readonly_to_prepared_issuer(*row,id,s.subject,s.challenge,s.binding,s.original_cancel.value)
        ||!current(s))return false;
    HANDLE remote_record{};
    if(!DuplicateHandle(GetCurrentProcess(),row->readonly_record.value,s.peer.value,&remote_record,record_rights,FALSE,0))return false;
    Response answer{};
    demand[3]='2';
    std::copy(demand.begin(),demand.end(),answer.begin());
    put(answer,84,static_cast<std::uint64_t>(reinterpret_cast<std::uintptr_t>(remote_record)));
    put(answer,92,row->id.VolumeSerialNumber);
    std::copy(std::begin(row->id.FileId.Identifier),std::end(row->id.FileId.Identifier),answer.begin()+100);
    std::copy(row->sha256.begin(),row->sha256.end(),answer.begin()+116);
    return io(s,true,true,answer);
}
#endif
}
