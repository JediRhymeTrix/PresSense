#include "update_disposable_pipe_windows.hpp"
#include <sddl.h>
#include <bcrypt.h>
#include <atomic>

namespace pressense::bootstrap {
namespace {
std::wstring name(const Digest& challenge,bool grant) {
    if (challenge==Digest{}) return {};
    constexpr wchar_t hex[]=L"0123456789abcdef";
    std::wstring result=L"\\\\.\\pipe\\PresSense.disposable-receipt.v1.";
    if(grant) result.replace(result.find(L"receipt"),7,L"grant");
    for (unsigned char v:challenge) { result+=hex[v>>4]; result+=hex[v&15]; }
    return result;
}

struct LocalMemory {
    HLOCAL ptr{};
    ~LocalMemory() { if (ptr) LocalFree(ptr); }
};
bool endpoint(HANDLE pipe,bool server,DWORD client,DWORD issuer,DWORD session) noexcept {
    DWORD handle_flags{},mode{};
    ULONG client_pid{},issuer_pid{},client_session{},issuer_session{};
    return client && issuer && client!=issuer && session
        && GetFileType(pipe)==FILE_TYPE_PIPE
        && GetHandleInformation(pipe,&handle_flags) && !(handle_flags & HANDLE_FLAG_INHERIT)
        && GetNamedPipeInfo(pipe,&mode,nullptr,nullptr,nullptr)
        && !(mode&PIPE_TYPE_MESSAGE) && bool(mode&PIPE_SERVER_END)==server
        && GetNamedPipeClientProcessId(pipe,&client_pid) && client_pid==client
        && GetNamedPipeServerProcessId(pipe,&issuer_pid) && issuer_pid==issuer
        && GetNamedPipeClientSessionId(pipe,&client_session) && client_session==session
        && GetNamedPipeServerSessionId(pipe,&issuer_session) && issuer_session==session;
}
}
std::optional<DisposableReceiptServer> DisposableReceiptServer::create(const Digest& challenge) noexcept {
    return create_role(challenge,false);
}
std::optional<DisposableReceiptServer> DisposableReceiptServer::create_grant_channel(const Digest& challenge) noexcept {
    return create_role(challenge,true);
}
std::optional<DisposableReceiptServer> DisposableReceiptServer::create_role(const Digest& challenge,bool grant) noexcept {
    try {
        const auto path=name(challenge,grant);
        Handle token;
        DWORD size{};
        if (path.empty() || !OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&token.value)) return {};
        (void)GetTokenInformation(token.value,TokenLogonSid,nullptr,0,&size);
        if (size<sizeof(TOKEN_GROUPS) || size>65536) return {};
        std::vector<unsigned char> storage(size);
        if (!GetTokenInformation(token.value,TokenLogonSid,storage.data(),size,&size)) return {};
        const auto& groups=*reinterpret_cast<const TOKEN_GROUPS*>(storage.data());
        if (groups.GroupCount!=1 || (groups.Groups[0].Attributes&SE_GROUP_LOGON_ID)!=SE_GROUP_LOGON_ID
            || !IsValidSid(groups.Groups[0].Sid)) return {};
        LPWSTR sid{};
        if (!ConvertSidToStringSidW(groups.Groups[0].Sid,&sid)) return {};
        const LocalMemory sid_owner{sid};
        // Only the exact logon can connect; the inherited pid check below
        // independently separates same-logon processes. Do not grant pipe creation.
        const std::wstring acl=std::wstring(L"D:P(A;;0x00100081;;;")+sid+L")";
        PSECURITY_DESCRIPTOR raw{};
        if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(acl.c_str(),SDDL_REVISION_1,&raw,nullptr)) return {};
        const LocalMemory acl_owner{raw};
        SECURITY_ATTRIBUTES security{sizeof(security),raw,FALSE};
        Handle pipe{CreateNamedPipeW(path.c_str(),PIPE_ACCESS_DUPLEX|FILE_FLAG_FIRST_PIPE_INSTANCE|FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE|PIPE_WAIT|PIPE_REJECT_REMOTE_CLIENTS,1,4096,4096,0,&security)};
        if (!pipe) return {};
        return DisposableReceiptServer(std::move(pipe),challenge,grant);
    } catch (...) { return {}; }
}

static Handle open_disposable_client(const Digest& challenge,bool grant,const HeldInstallation& issuer_image,
    HANDLE actual_issuer,ChildIdentity issuer,std::uint64_t cutoff) noexcept {
    try {
        const auto path=name(challenge,grant);
        const auto self=GetCurrentProcessId();
        if (path.empty() || !cutoff || GetTickCount64()>=cutoff || self==issuer.pid
            || issuer_image.corroborate_inherited(actual_issuer,Role::launcher,issuer.session)!=issuer) return {};
        Handle client{CreateFileW(path.c_str(),FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE,0,
            nullptr,OPEN_EXISTING,SECURITY_SQOS_PRESENT|SECURITY_IDENTIFICATION,nullptr)};
        if (!client || !endpoint(client.value,false,self,issuer.pid,issuer.session)
            || issuer_image.corroborate_inherited(actual_issuer,Role::launcher,issuer.session)!=issuer
            || GetTickCount64()>=cutoff) return {};
        return client;
    } catch (...) { return {}; }
}

Handle open_disposable_receipt_client(const Digest& challenge,const HeldInstallation& image,
    HANDLE issuer,ChildIdentity expected,std::uint64_t cutoff) noexcept {
    return open_disposable_client(challenge,false,image,issuer,expected,cutoff);
}

bool DisposableReceiptServer::accept_once(const HeldInstallation& image,
    HANDLE child,HANDLE job,ChildIdentity expected,std::uint64_t cutoff) noexcept {
    const auto self=GetCurrentProcessId();
    if (std::exchange(attempted_,true) || !pipe_) return false;
    const auto server=pipe_.value;
    const auto cal=(std::min)(cutoff,GetTickCount64()+3000);
    auto current=[&]() noexcept {
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION counts{};
        BOOL member{};
        constexpr DWORD flags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        return child && job && job!=INVALID_HANDLE_VALUE && GetTickCount64()<cal
            && QueryInformationJobObject(job,JobObjectExtendedLimitInformation,&policy,sizeof(policy),nullptr)
            && policy.BasicLimitInformation.LimitFlags==flags && policy.BasicLimitInformation.ActiveProcessLimit==1
            && QueryInformationJobObject(job,JobObjectBasicAccountingInformation,&counts,sizeof(counts),nullptr)
            && counts.ActiveProcesses==1 && counts.TotalProcesses==1
            && IsProcessInJob(child,job,&member) && member
            && image.corroborate_inherited(child,Role::launcher,expected.session)==expected
            && GetTickCount64()<cal;
    };
    Handle ready{CreateEventW(nullptr,TRUE,FALSE,nullptr)};
    if (!ready || !current()) return false;
    OVERLAPPED operation{};
    operation.hEvent=ready.value;
    if (!ConnectNamedPipe(server,&operation)) {
        const auto error=GetLastError();
        if (error==ERROR_IO_PENDING) {
            HANDLE waits[]{child,ready.value};
            const auto now=GetTickCount64();
            const auto wait=WaitForMultipleObjects(2,waits,FALSE,now<cal?static_cast<DWORD>(cal-now):0);
            DWORD ignored{};
            if (wait!=WAIT_OBJECT_0+1) {
                CancelIoEx(server,&operation);
                // Reap kernel completion before the stack-owned OVERLAPPED leaves scope.
                (void)GetOverlappedResult(server,&operation,&ignored,TRUE);
                return false;
            }
            if (!GetOverlappedResult(server,&operation,&ignored,FALSE)) return false;
        } else if (error!=ERROR_PIPE_CONNECTED) return false;
    }
    if (!endpoint(server,true,expected.pid,self,expected.session) || !current()) return false;
    if (!grant_) return true;
    const auto own=GetCurrentProcess();
    if (!DuplicateHandle(own,child,own,&child_.value,PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,0)
        || !DuplicateHandle(own,job,own,&job_.value,JOB_OBJECT_QUERY,FALSE,0)) return false;
    peer_=expected; cutoff_=cutoff;
    return current();
}

namespace {
constexpr std::size_t header_size=disposable_ingress::size+8;
constexpr std::size_t max_grant=4096, max_bundle=192*1024;
std::optional<Digest> material_hash(std::span<const unsigned char> bytes) noexcept {
    BCRYPT_ALG_HANDLE alg{};
    Digest result{};
    if (bytes.empty() || bytes.size()>max_bundle
        || BCryptOpenAlgorithmProvider(&alg,BCRYPT_SHA256_ALGORITHM,nullptr,0)<0) return {};
    const auto code=BCryptHash(alg,nullptr,0,const_cast<PUCHAR>(bytes.data()),
        static_cast<ULONG>(bytes.size()),result.data(),static_cast<ULONG>(result.size()));
    (void)BCryptCloseAlgorithmProvider(alg,0);
    return code>=0?std::optional(result):std::nullopt;
}
bool observed_child(HANDLE child,HANDLE job,ChildIdentity expected) noexcept {
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION info{};
    FILETIME born{},ended{},kernel{},user{};
    BOOL member{};
    return child && job && GetProcessId(child)==expected.pid
        && GetProcessTimes(child,&born,&ended,&kernel,&user)
        && ((std::uint64_t{born.dwHighDateTime}<<32)|born.dwLowDateTime)==expected.creation
        && WaitForSingleObject(child,0)==WAIT_TIMEOUT && IsProcessInJob(child,job,&member) && member
        && QueryInformationJobObject(job,JobObjectBasicAccountingInformation,&info,sizeof(info),nullptr)
        && info.ActiveProcesses==1 && info.TotalProcesses==1;
}
}
bool matches_disposable_material(const ApprovedDisposableCapsule& capsule,
    std::span<const unsigned char> grant,std::span<const unsigned char> bundle) noexcept {
    const auto& proof=capsule.signed_material_digests();
    return capsule.still_current() && !grant.empty() && grant.size()<=max_grant
        && !bundle.empty() && bundle.size()<=max_bundle
        && material_hash(grant)==proof[0] && material_hash(bundle)==proof[1] && capsule.still_current();
}
bool DisposableReceiptServer::send_grant_once(const ApprovedDisposableCapsule& approved,
    std::span<const unsigned char> grant,std::span<const unsigned char> bundle,
    EnrollmentCurrent check,std::shared_ptr<void> protection) noexcept {
    if(!grant_) return false;
    Handle pipe=std::move(pipe_); // always spend the sole writer, including any failed attempt
    try {
        const auto scope=approved.scope();
        if(!pipe || !check || !protection || !approved.still_current()
            || scope.challenge!=challenge_ || scope.original_cutoff!=cutoff_
            || peer_!=ChildIdentity{scope.pid,scope.session,scope.creation}
            || grant.empty() || grant.size()>max_grant || bundle.empty() || bundle.size()>max_bundle) return false;
        const auto proof=approved.signed_material_digests();
        const auto record=disposable_ingress::scope_record(scope);
        std::vector<unsigned char> bytes(record.begin(),record.end());
        for(const auto count:{grant.size(),bundle.size()})
            for(unsigned i=0;i<4;++i) bytes.push_back(static_cast<unsigned char>(count>>(8*i)));
        bytes.insert(bytes.end(),grant.begin(),grant.end());
        bytes.insert(bytes.end(),bundle.begin(),bundle.end());
        const std::span<const unsigned char> frozen(bytes);
        if (material_hash(frozen.subspan(header_size,grant.size()))!=proof[0]
            || material_hash(frozen.subspan(header_size+grant.size()))!=proof[1]) return false;
        const auto current=[&]() noexcept {
            return approved.still_current() && check(protection.get()) && approved.still_current()
                && observed_child(child_.value,job_.value,peer_)
                && endpoint(pipe.value,true,peer_.pid,GetCurrentProcessId(),peer_.session);
        };
        const auto cap=(std::min)(cutoff_,GetTickCount64()+3500);
        Handle event{CreateEventW(nullptr,TRUE,FALSE,nullptr)};
        if (!event || GetTickCount64()>=cap || !current()) return false;
        OVERLAPPED op{}; op.hEvent=event.value;
        DWORD wrote{};
        if(!WriteFile(pipe.value,bytes.data(),static_cast<DWORD>(bytes.size()),&wrote,&op)) {
            if(GetLastError()!=ERROR_IO_PENDING) return false;
            HANDLE waits[]{child_.value,event.value};
            const auto now=GetTickCount64();
            const auto status=WaitForMultipleObjects(2,waits,FALSE,now<cap?static_cast<DWORD>(cap-now):0);
            if(status!=WAIT_OBJECT_0+1) {
                CancelIoEx(pipe.value,&op);
                (void)GetOverlappedResult(pipe.value,&op,&wrote,TRUE);
                return false;
            }
            if(!GetOverlappedResult(pipe.value,&op,&wrote,FALSE))return false;
        }
        return wrote==bytes.size() && GetTickCount64()<cap && current() && GetTickCount64()<cap;
    } catch(...) { return false; }
}

std::optional<ReceivedDisposableMaterial> receive_disposable_material_once(
    const HeldInstallation& issuer_image,HANDLE verifier,HANDLE actual_issuer,ChildIdentity issuer,
    const disposable_ingress::Scope& independently_held,std::uint64_t wrapper_cap,
    EnrollmentCurrent check,std::shared_ptr<void> protection) noexcept {
    static std::atomic_flag attempted;
    try {
        const auto expected=independently_held;
        const auto cap=(std::min)(wrapper_cap,expected.original_cutoff);
        if(attempted.test_and_set() || !check || !protection || GetTickCount64()>=cap
            || expected.pid!=GetCurrentProcessId() || expected.session!=issuer.session
            || !measured_disposable_first_images(issuer_image,verifier)) return {};
        FILETIME born{},ended{},kernel{},user{};
        if(!GetProcessTimes(GetCurrentProcess(),&born,&ended,&kernel,&user)
            || ((std::uint64_t{born.dwHighDateTime}<<32)|born.dwLowDateTime)!=expected.creation) return {};
        const auto self=GetCurrentProcess();
        Handle issuer_hold,verifier_hold;
        if(!DuplicateHandle(self,actual_issuer,self,&issuer_hold.value,PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,0)
            || !DuplicateHandle(self,verifier,self,&verifier_hold.value,0,FALSE,DUPLICATE_SAME_ACCESS)) return {};
        auto client=open_disposable_client(expected.challenge,true,issuer_image,issuer_hold.value,issuer,cap);
        if(!client) return {};
        const auto current=[&]() noexcept {
            return GetTickCount64()<cap && check(protection.get()) && GetTickCount64()<cap
                && issuer_image.corroborate_inherited(issuer_hold.value,Role::launcher,issuer.session)==issuer;
        };
        std::vector<unsigned char> frame(header_size);
        std::size_t filled{};
        std::uint32_t grant{},bundle{};
        while(current()) {
            DWORD available{};
            if(!PeekNamedPipe(client.value,nullptr,0,nullptr,&available,nullptr)) {
                if(GetLastError()!=ERROR_BROKEN_PIPE || !grant || filled!=frame.size()
                    || !measured_disposable_first_images(issuer_image,verifier_hold.value) || !current()) return {};
                const auto begin=frame.begin()+header_size;
                return ReceivedDisposableMaterial{{begin,begin+grant},{begin+grant,frame.end()}};
            }
            if(!available) { Sleep(5); continue; }
            const auto needed=(std::min)(std::size_t{available},frame.size()-filled);
            if(!needed) return {};
            DWORD got{};
            if(!ReadFile(client.value,frame.data()+filled,static_cast<DWORD>(needed),&got,nullptr)
                || !got || got>needed) return {};
            filled+=got;
            if(filled==header_size && !grant) {
                const std::span<const unsigned char> body(frame);
                if(!disposable_ingress::matches(body.first(disposable_ingress::size),expected,cap,GetTickCount64()))
                    return {};
                grant=disposable_ingress::le<std::uint32_t>(body.subspan(disposable_ingress::size,4));
                bundle=disposable_ingress::le<std::uint32_t>(body.subspan(disposable_ingress::size+4,4));
                if(!grant || grant>max_grant || !bundle || bundle>max_bundle) return {};
                frame.resize(header_size+grant+bundle);
            }
        }
    } catch(...) {}
    return {};
}
}
