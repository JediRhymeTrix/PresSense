#include "update_first_custody_pipe_windows.hpp"
#include "update_owner_enable_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#include <algorithm>
#include <cstring>
#include <span>
#include <utility>
#include <winternl.h>
#include <sddl.h>

namespace pressense::bootstrap {
namespace {
using Record=std::array<unsigned char,626>;
constexpr size_t op_position=3,identity_position=68,handles_position=84,images_position=108,subject_position=156;
constexpr unsigned char park=1,parked=2,acknowledge=3,acknowledged=4;
constexpr DWORD query_process=PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE;
constexpr DWORD read_pipe=FILE_READ_DATA|SYNCHRONIZE;

bool current(const FirstCustodyPipe& x) noexcept {
    const auto cutoff=x.original.release.original_cutoff;
    const auto before=GetTickCount64();
    return x.current&&x.held_original&&before<cutoff&&cutoff-before<=5000&&x.current(x.held_original.get())&&
        GetTickCount64()<cutoff;
}

bool overlapped_pipe(HANDLE h) noexcept {
    // FileModeInformation is the documented native class (16). Both
    // synchronous flags must be clear before any time-bounded operation.
    using Query=NTSTATUS(NTAPI*)(HANDLE,PIO_STATUS_BLOCK,PVOID,ULONG,FILE_INFORMATION_CLASS);
    const auto library=GetModuleHandleW(L"ntdll.dll");
    if(!library)return false;
    const auto symbol=GetProcAddress(library,"NtQueryInformationFile");
    Query query{};
    static_assert(sizeof(query)==sizeof(symbol));
    std::memcpy(&query,&symbol,sizeof(query));
    IO_STATUS_BLOCK status{};
    ULONG mode{};
    constexpr ULONG synchronous=0x10u|0x20u;
    return query&&query(h,&status,&mode,sizeof(mode),static_cast<FILE_INFORMATION_CLASS>(16))==0&&
        status.Information==sizeof(mode)&&!(mode&synchronous);
}

bool peer_is(const FirstCustodyPipe& x,bool server) noexcept {
    const auto h=x.endpoint.value;
    const auto& l=x.local;
    const auto& p=x.peer;
    ULONG sp{},cp{},ss{},cs{};
    DWORD info{},read_mode{},flags{};
    return x.endpoint&&x.peer_process&&x.local_image&&x.peer_image&&l.pid==GetCurrentProcessId()&&
        l.pid!=p.pid&&l.session==p.session&&l.session&&x.challenge!=Digest{}&&x.original_binding!=Digest{}&&
        x.original.enrollment.generation&&managed_install_scope_shape(x.original.release)&&current(x)&&
        GetFileType(h)==FILE_TYPE_PIPE&&overlapped_pipe(h)&&GetHandleInformation(h,&flags)&&!(flags&HANDLE_FLAG_INHERIT)&&
        GetNamedPipeInfo(h,&info,nullptr,nullptr,nullptr)&&(info&PIPE_TYPE_MESSAGE)&&bool(info&PIPE_SERVER_END)==server&&
        GetNamedPipeHandleStateW(h,&read_mode,nullptr,nullptr,nullptr,nullptr,0)&&
        (read_mode&PIPE_READMODE_MESSAGE)&&!(read_mode&PIPE_NOWAIT)&&
        GetNamedPipeServerProcessId(h,&sp)&&sp==(server?l.pid:p.pid)&&GetNamedPipeClientProcessId(h,&cp)&&cp==(server?p.pid:l.pid)&&
        GetNamedPipeServerSessionId(h,&ss)&&ss==l.session&&GetNamedPipeClientSessionId(h,&cs)&&cs==l.session&&
        x.local_image->corroborate_inherited(GetCurrentProcess(),Role::launcher,l.session)==l&&
        x.peer_image->corroborate_inherited(x.peer_process.value,Role::launcher,p.session)==p&&current(x);
}

std::wstring isolated_name(const Digest& challenge) {
    if(challenge==Digest{})return {};
    constexpr wchar_t hex[]=L"0123456789abcdef";
    std::wstring result=L"\\\\.\\pipe\\PresSense.protected-first-custody.v1.";
    for(const auto value:challenge){result+=hex[value>>4];result+=hex[value&15];}
    return result;
}

bool measured_local(const FirstCustodyPipe& x) noexcept {
    return !x.endpoint&&x.local_image&&x.local.pid==GetCurrentProcessId()&&x.local.session&&x.local.creation&&
        x.challenge!=Digest{}&&x.original_binding!=Digest{}&&x.original.enrollment.generation&&
        managed_install_scope_shape(x.original.release)&&standard_interactive_token()&&current(x)&&
        x.local_image->corroborate_inherited(GetCurrentProcess(),Role::launcher,x.local.session)==x.local&&current(x);
}

bool measured_remote(const FirstCustodyPipe& x) noexcept {
    return x.peer_process&&x.peer_image&&x.peer.pid!=x.local.pid&&x.peer.session==x.local.session&&x.peer.creation&&
        x.peer_image->corroborate_inherited(x.peer_process.value,Role::launcher,x.peer.session)==x.peer&&current(x);
}

Handle local_same_logon_server(const Digest& challenge) {
    const auto name=isolated_name(challenge);
    Handle token;
    DWORD bytes{};
    if(name.empty()||!OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&token.value))return {};
    (void)GetTokenInformation(token.value,TokenLogonSid,nullptr,0,&bytes);
    if(bytes<sizeof(TOKEN_GROUPS)||bytes>65536)return {};
    std::vector<unsigned char> data(bytes);
    if(!GetTokenInformation(token.value,TokenLogonSid,data.data(),bytes,&bytes))return {};
    const auto& group=*reinterpret_cast<const TOKEN_GROUPS*>(data.data());
    if(group.GroupCount!=1||!group.Groups[0].Sid||!IsValidSid(group.Groups[0].Sid)||
        (group.Groups[0].Attributes&SE_GROUP_LOGON_ID)!=SE_GROUP_LOGON_ID)return {};
    struct LocalWide final { LPWSTR value{}; ~LocalWide(){if(value)LocalFree(value);} } sid;
    if(!ConvertSidToStringSidW(group.Groups[0].Sid,&sid.value))return {};
    // FILE_READ/WRITE_DATA, FILE_READ/WRITE_ATTRIBUTES, and SYNCHRONIZE;
    // explicitly no FILE_APPEND_DATA/FILE_CREATE_PIPE_INSTANCE grant.
    const std::wstring acl=std::wstring(L"D:P(A;;0x00100183;;;")+sid.value+L")";
    struct LocalAcl final { PSECURITY_DESCRIPTOR value{}; ~LocalAcl(){if(value)LocalFree(value);} } sd;
    if(!ConvertStringSecurityDescriptorToSecurityDescriptorW(acl.c_str(),SDDL_REVISION_1,&sd.value,nullptr))return {};
    SECURITY_ATTRIBUTES security{sizeof(security),sd.value,FALSE};
    return Handle(CreateNamedPipeW(name.c_str(),PIPE_ACCESS_DUPLEX|FILE_FLAG_FIRST_PIPE_INSTANCE|FILE_FLAG_OVERLAPPED,
        PIPE_TYPE_MESSAGE|PIPE_READMODE_MESSAGE|PIPE_WAIT|PIPE_REJECT_REMOTE_CLIENTS,1,4096,4096,0,&security));
}

bool connect_exact_server(const FirstCustodyPipe& x) noexcept {
    if(!x.endpoint||!measured_remote(x)||!current(x))return false;
    Handle event{CreateEventW(nullptr,TRUE,FALSE,nullptr)};
    if(!event)return false;
    OVERLAPPED op{}; op.hEvent=event.value;
    if(!ConnectNamedPipe(x.endpoint.value,&op)){
        const auto why=GetLastError();
        if(why==ERROR_IO_PENDING){
            HANDLE waits[]{event.value,x.peer_process.value};
            const auto now=GetTickCount64();
            const auto cutoff=x.original.release.original_cutoff;
            DWORD count{};
            if(WaitForMultipleObjects(2,waits,FALSE,now<cutoff?static_cast<DWORD>(cutoff-now):0)!=WAIT_OBJECT_0){
                (void)CancelIoEx(x.endpoint.value,&op);
                (void)GetOverlappedResult(x.endpoint.value,&op,&count,TRUE);
                return false;
            }
            if(!GetOverlappedResult(x.endpoint.value,&op,&count,FALSE))return false;
        } else if(why!=ERROR_PIPE_CONNECTED)return false;
    }
    return peer_is(x,true);
}
bool io(const FirstCustodyPipe& x,bool server,bool write,Record& bytes,bool final_reply=false) noexcept {
    if(!peer_is(x,server))return false;
    Handle event{CreateEventW(nullptr,TRUE,FALSE,nullptr)};
    if(!event)return false;
    OVERLAPPED op{}; op.hEvent=event.value;
    DWORD effected{};
    const auto h=x.endpoint.value;
    const auto n=static_cast<DWORD>(bytes.size());
    if(!(write?WriteFile(h,bytes.data(),n,&effected,&op):ReadFile(h,bytes.data(),n,&effected,&op))){
        if(GetLastError()!=ERROR_IO_PENDING)return false;
        HANDLE waits[]{event.value,x.peer_process.value};
        const auto cutoff=x.original.release.original_cutoff;
        const auto now=GetTickCount64();
        if(WaitForMultipleObjects(2,waits,FALSE,now<cutoff?static_cast<DWORD>(cutoff-now):0)!=WAIT_OBJECT_0){
            (void)CancelIoEx(h,&op);
            (void)GetOverlappedResult(h,&op,&effected,TRUE);
            return false;
        }
        if(!GetOverlappedResult(h,&op,&effected,FALSE))return false;
    }
    // The already authenticated issuer may exit immediately after the final
    // reply. That exact natural exit is checked separately on its held handle.
    return effected==n&&(final_reply?current(x):peer_is(x,server));
}

template<typename T> void le(std::span<unsigned char> out,T value) noexcept {
    for(size_t i=0;i<sizeof(T);++i)out[i]=static_cast<unsigned char>(value>>(i*8u));
}
template<typename T> T from_le(std::span<const unsigned char> in) noexcept {
    T result{};
    for(size_t i=0;i<sizeof(T);++i)result|=static_cast<T>(in[i])<<(i*8u);
    return result;
}

std::optional<FILE_ID_INFO> file_id(HANDLE h) noexcept {
    FILE_ID_INFO id{};
    if(!h||GetFileType(h)!=FILE_TYPE_DISK||!GetFileInformationByHandleEx(h,FileIdInfo,&id,sizeof(id))||
        !id.VolumeSerialNumber||std::all_of(std::begin(id.FileId.Identifier),std::end(id.FileId.Identifier),[](auto n){return n==0;}))
        return {};
    return id;
}
bool same_file(HANDLE a,HANDLE b) noexcept {
    const auto x=file_id(a),y=file_id(b);
    return x&&y&&x->VolumeSerialNumber==y->VolumeSerialNumber&&
        std::memcmp(x->FileId.Identifier,y->FileId.Identifier,sizeof(x->FileId.Identifier))==0;
}
bool target_binding(std::span<unsigned char> f,const HeldInstallation& target) noexcept {
    const auto d=file_id(target.held_directory()),p=file_id(target.image(Role::launcher));
    if(!d||!p||d->VolumeSerialNumber!=p->VolumeSerialNumber||!target.unchanged())return false;
    const auto put=[&](const FILE_ID_INFO& id,size_t at) noexcept {
        le<std::uint64_t>(f.subspan(at,8),id.VolumeSerialNumber);
        std::copy(std::begin(id.FileId.Identifier),std::end(id.FileId.Identifier),f.subspan(at+8).begin());
    };
    put(*d,0); put(*p,24);
    return true;
}
bool same_target(const HeldInstallation& a,const HeldInstallation& b) noexcept {
    return a.pinned_inventory()==b.pinned_inventory()&&a.unchanged()&&b.unchanged()&&
        same_file(a.held_directory(),b.held_directory())&&same_file(a.image(Role::launcher),b.image(Role::launcher));
}
void native_first_subject(std::span<unsigned char> out,const FirstInstallSubject& exact) noexcept {
    size_t at{};
    const auto bytes=[&](const auto& v) noexcept {
        for(const auto c:v)out[at++]=static_cast<unsigned char>(c);
    };
    const auto number=[&](std::uint64_t v) noexcept {
        le(out.subspan(at,8),v);
        at+=8;
    };
    const auto& e=exact.enrollment;
    const auto& r=exact.release;
    for(const auto* v:{&e.install,&e.slot,&e.build,&e.profile})bytes(*v);
    number(e.generation);
    bytes(r.catalog); bytes(r.artifact); bytes(r.source); bytes(r.tag);
    for(const auto v:{r.revision,r.consent,r.size,r.repository_id,r.release_id,r.original_cutoff,r.focus_epoch})number(v);
    out[at++]=r.flavor;
    out[at++]=r.channel;
    for(const auto& image:exact.inventory)bytes(image);
}
bool common(const FirstCustodyPipe& x,const Record& b,unsigned char kind) noexcept {
    Record expected{};
    native_first_subject(std::span<unsigned char>(expected).subspan(subject_position),x.original);
    return b[0]=='P'&&b[1]=='F'&&b[2]=='H'&&b[3]==kind&&
        std::equal(x.challenge.begin(),x.challenge.end(),b.begin()+4)&&
        std::equal(x.original_binding.begin(),x.original_binding.end(),b.begin()+36)&&
        std::equal(b.begin()+subject_position,b.end(),expected.begin()+subject_position);
}
bool local_job(HANDLE process,HANDLE job,DWORD pid) noexcept {
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    JOBOBJECT_BASIC_PROCESS_ID_LIST procs{};
    BOOL member{};
    constexpr DWORD escape=JOB_OBJECT_LIMIT_BREAKAWAY_OK|JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
    return process&&job&&pid&&IsProcessInJob(process,job,&member)&&member&&
        QueryInformationJobObject(job,JobObjectExtendedLimitInformation,&limits,sizeof(limits),nullptr)&&
        (limits.BasicLimitInformation.LimitFlags&JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)&&
        !(limits.BasicLimitInformation.LimitFlags&escape)&&
        QueryInformationJobObject(job,JobObjectBasicProcessIdList,&procs,sizeof(procs),nullptr)&&
        procs.NumberOfProcessIdsInList==1&&procs.NumberOfAssignedProcesses==1&&procs.ProcessIdList[0]==pid;
}
Handle from_peer(HANDLE peer,std::uint64_t raw,DWORD access) noexcept {
    const auto cast=static_cast<ULONG_PTR>(raw);
    Handle held;
    if(!raw||static_cast<std::uint64_t>(cast)!=raw||cast==static_cast<ULONG_PTR>(-1)||
        !DuplicateHandle(peer,reinterpret_cast<HANDLE>(cast),GetCurrentProcess(),&held.value,access,FALSE,0))return {};
    return held;
}
bool reply(const FirstCustodyPipe& x,Record b,unsigned char kind) noexcept {
    b[op_position]=kind;
    return io(x,true,true,b,kind==acknowledged);
}
}

std::optional<PreparedFirstCustodyListener> PreparedFirstCustodyListener::bind_once(const FirstCustodyPipe& origin) noexcept {
    try {
        if(!measured_local(origin))return {};
        auto server=local_same_logon_server(origin.challenge);
        if(!server||!overlapped_pipe(server.value)||!current(origin))return {};
        return PreparedFirstCustodyListener(std::move(server),origin.challenge,origin.original_binding,origin.local);
    }catch(...){return {};}
}

std::unique_ptr<MeasuredFirstCustodySender> MeasuredFirstCustodySender::connect_measured(FirstCustodyPipe&& origin) noexcept {
    try {
        if(!measured_local(origin)||!measured_remote(origin))return {};
        const auto name=isolated_name(origin.challenge);
        constexpr DWORD access=FILE_READ_DATA|FILE_WRITE_DATA|FILE_READ_ATTRIBUTES|FILE_WRITE_ATTRIBUTES|SYNCHRONIZE;
        origin.endpoint=Handle(CreateFileW(name.c_str(),access,0,nullptr,OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED|SECURITY_SQOS_PRESENT|SECURITY_IDENTIFICATION,nullptr));
        DWORD mode=PIPE_READMODE_MESSAGE|PIPE_WAIT;
        if(!origin.endpoint||!SetNamedPipeHandleState(origin.endpoint.value,&mode,nullptr,nullptr)||!peer_is(origin,false))return {};
        return std::unique_ptr<MeasuredFirstCustodySender>(new MeasuredFirstCustodySender(std::move(origin)));
    }catch(...){return {};}
}

bool MeasuredFirstCustodySender::retain_parked_first(ParkedFirstAcknowledgment&& exact) noexcept {
    const auto id=exact.identity();
    if(std::exchange(parked_attempted_,true)||exact.subject()!=origin_.original||
        exact.exact_target().pinned_inventory()!=origin_.original.inventory||id.session!=origin_.local.session||
        id.pid==origin_.peer.pid||id.pid==origin_.local.pid||
        exact.exact_target().corroborate_inherited(exact.launcher_.value,Role::launcher,id.session)!=id||
        !local_job(exact.launcher_.value,exact.job_.value,id.pid)||GetFileType(exact.ack_.value)!=FILE_TYPE_PIPE||
        !peer_is(origin_,false))return false;
    Record bytes{'P','F','H',park};
    std::copy(origin_.challenge.begin(),origin_.challenge.end(),bytes.begin()+4);
    std::copy(origin_.original_binding.begin(),origin_.original_binding.end(),bytes.begin()+36);
    auto out=std::span<unsigned char>(bytes);
    le<std::uint32_t>(out.subspan(identity_position,4),id.pid);
    le<std::uint32_t>(out.subspan(identity_position+4,4),id.session);
    le<std::uint64_t>(out.subspan(identity_position+8,8),id.creation);
    size_t at=handles_position;
    for(const auto h:{exact.launcher_.value,exact.job_.value,exact.ack_.value}){
        le<std::uint64_t>(out.subspan(at,8),reinterpret_cast<ULONG_PTR>(h)); at+=8;
    }
    if(!target_binding(out.subspan(images_position,48),exact.exact_target()))return false;
    native_first_subject(out.subspan(subject_position),exact.subject());
    parked_.emplace(std::move(exact));
    if(!io(origin_,false,true,bytes))return false;
    bytes[op_position]=parked;
    Record ack{};
    if(!io(origin_,false,false,ack)||ack!=bytes)return false;
    parked_confirmed_=true;
    request_=bytes;
    return true;
}

bool MeasuredFirstCustodySender::retain_observed_first(ObservedFirstAcknowledgment&& exact) noexcept {
    if(std::exchange(observed_attempted_,true)||!parked_confirmed_||!parked_||exact.subject()!=origin_.original||
        exact.identity()!=parked_->identity()||!same_target(exact.exact_target(),parked_->exact_target())||
        !same_enable_object(exact.launcher_.value,parked_->launcher_.value)||
        !same_enable_object(exact.job_.value,parked_->job_.value)||!same_enable_object(exact.ack_.value,parked_->ack_.value))return false;
    auto bytes=request_; bytes[op_position]=acknowledge;
    if(!io(origin_,false,true,bytes))return false;
    Record ack{}; bytes[op_position]=acknowledged;
    return io(origin_,false,false,ack)&&ack==bytes;
}

std::unique_ptr<MeasuredFirstCustodyReceiver> MeasuredFirstCustodyReceiver::accept_measured(
    PreparedFirstCustodyListener&& listener,FirstCustodyPipe&& origin,HeldInstallation&& target) noexcept {
    try {
        if(!listener.endpoint_||listener.challenge_!=origin.challenge||listener.binding_!=origin.original_binding||
            listener.local_!=origin.local||!measured_local(origin)||!measured_remote(origin)||
            target.pinned_inventory()!=origin.original.inventory||!target.unchanged())return {};
        origin.endpoint=std::move(listener.endpoint_);
        if(!connect_exact_server(origin))return {};
        return std::unique_ptr<MeasuredFirstCustodyReceiver>(new MeasuredFirstCustodyReceiver(std::move(origin),std::move(target)));
    }catch(...){return {};}
}

bool MeasuredFirstCustodyReceiver::retain_exact_parked_once() noexcept {
    if(std::exchange(pre_attempted_,true))return false;
    Record bytes{};
    if(!io(origin_,true,false,bytes)||!common(origin_,bytes,park))return false;
    const auto in=std::span<const unsigned char>(bytes);
    const ChildIdentity id{from_le<DWORD>(in.subspan(identity_position,4)),from_le<DWORD>(in.subspan(identity_position+4,4)),
        from_le<std::uint64_t>(in.subspan(identity_position+8,8))};
    Record expected{};
    if(!id.pid||id.pid==origin_.local.pid||id.pid==origin_.peer.pid||id.session!=origin_.local.session||!id.creation||
        !target_binding(std::span<unsigned char>(expected).subspan(images_position,48),target_)||
        !std::equal(bytes.begin()+images_position,bytes.begin()+subject_position,expected.begin()+images_position))return false;
    const auto peer=origin_.peer_process.value;
    auto p=from_peer(peer,from_le<std::uint64_t>(in.subspan(handles_position,8)),query_process);
    auto j=from_peer(peer,from_le<std::uint64_t>(in.subspan(handles_position+8,8)),JOB_OBJECT_QUERY);
    auto a=from_peer(peer,from_le<std::uint64_t>(in.subspan(handles_position+16,8)),read_pipe);
    DWORD pending{};
    if(!p||!j||!a||GetFileType(a.value)!=FILE_TYPE_PIPE||!PeekNamedPipe(a.value,nullptr,0,nullptr,&pending,nullptr)||pending||
        target_.corroborate_inherited(p.value,Role::launcher,id.session)!=id||!local_job(p.value,j.value,id.pid)||!peer_is(origin_,true))
        return false;
    launcher_=std::move(p); job_=std::move(j); ack_=std::move(a); launcher_identity_=id; parked_record_=bytes;
    pre_confirmed_=reply(origin_,bytes,parked);
    return pre_confirmed_;
}

bool MeasuredFirstCustodyReceiver::retain_exact_acknowledgment_once() noexcept {
    if(std::exchange(post_attempted_,true)||!pre_confirmed_||!launcher_||!job_||!ack_)return false;
    Record bytes{};
    auto expected=parked_record_; expected[op_position]=acknowledge;
    DWORD pending{};
    // The measured issuer consumes the nonce. The independent receiver
    // additionally verifies true EOF on the already held original ACK pipe.
    if(!io(origin_,true,false,bytes)||bytes!=expected||!target_.unchanged()||
        PeekNamedPipe(ack_.value,nullptr,0,nullptr,&pending,nullptr)||GetLastError()!=ERROR_BROKEN_PIPE||!peer_is(origin_,true))
        return false;
    Handle issuer_query;
    if(!DuplicateHandle(GetCurrentProcess(),origin_.peer_process.value,GetCurrentProcess(),
        &issuer_query.value,query_process,FALSE,0)||!same_enable_object(issuer_query.value,origin_.peer_process.value))return false;
    post_confirmed_=reply(origin_,bytes,acknowledged);
    origin_.peer_process=std::move(issuer_query);
    return post_confirmed_;
}

std::optional<ObservedFirstAcknowledgment> MeasuredFirstCustodyReceiver::take_exact_retired_once() noexcept {
    if(proof_attempted_||!post_confirmed_||!current(origin_)||WaitForSingleObject(origin_.peer_process.value,0)!=WAIT_OBJECT_0||
        WaitForSingleObject(launcher_.value,0)!=WAIT_OBJECT_0)return {};
    proof_attempted_=true;
    DWORD exit{};
    if(!GetExitCodeProcess(origin_.peer_process.value,&exit)||exit!=0||!target_.unchanged())return {};
    ObservedFirstAcknowledgment proof(origin_.original,std::move(target_),launcher_identity_,
        std::move(launcher_),std::move(job_),std::move(ack_));
    if(!proof.original_naturally_retired()||!current(origin_))return {};
    return proof;
}
}