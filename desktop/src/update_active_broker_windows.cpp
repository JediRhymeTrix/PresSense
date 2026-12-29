#include "update_active_broker_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#include <algorithm>
#include <cstring>
#include <sddl.h>

namespace pressense::bootstrap {
namespace {
using Frame=std::array<unsigned char,976>;
constexpr std::size_t review_at=208, payload=504, proof_at=680;
constexpr bool startup_remaining(std::uint64_t now,std::uint64_t original) noexcept {
    return original>now&&original-now<=5000;
}
static_assert(startup_remaining(100,5100));
static_assert(startup_remaining(1201,5100)); // cold startup already took >1 second
static_assert(!startup_remaining(5100,5100)); // no new window after expiry
static_assert(!startup_remaining(99,5100));
constexpr std::array<unsigned char,8> magic{'P','S','R','U','N','0','0','2'};
static_assert(review_at+sizeof(NativeSubmitReview)==payload
    &&payload+sizeof(NativeActiveSessionView)==proof_at&&proof_at+sizeof(NativeSubmitReview)==sizeof(Frame));
bool valid_review(const NativeSubmitReview& x) noexcept {
    const auto last=std::find(x.asset.begin(),x.asset.end(),0);
    return x.repository&&x.release&&x.artifact_size&&x.session_epoch&&x.enrolled_generation&&x.profile_revision
        &&x.focus_epoch&&x.consent&&GetTickCount64()<x.action_cutoff&&x.action_cutoff<=x.review_cutoff
        &&x.nonce!=Digest{}&&x.artifact!=Digest{}&&x.source!=decltype(x.source){}
        &&x.channel<=2&&x.reserved==decltype(x.reserved){}
        &&last!=x.asset.begin()&&last!=x.asset.end()
        &&std::all_of(last,x.asset.end(),[](auto b){return b==0;})
        &&std::all_of(x.asset.begin(),last,[](auto b){return (b>='A'&&b<='Z')||(b>='a'&&b<='z')
            ||(b>='0'&&b<='9')||b=='-'||b=='_'||b=='.';});
}
bool matches_review_proof(const NativeSubmitReviewProof& proof,const NativeSubmitReview& expected) noexcept {
    const auto& a=proof.active;
    return proof.review==expected&&a.session_epoch==expected.session_epoch
        &&a.enrolled_generation==expected.enrolled_generation&&a.profile_revision==expected.profile_revision
        &&a.focus_epoch==expected.focus_epoch&&a.current_action_consent_generation==expected.consent;
}
bool request_scope(const RuntimeReceiptRequest& request) noexcept {
    switch(request.purpose) {
      case RuntimeReceiptKind::active: return !request.channel&&!request.consent&&!request.deadline;
      case RuntimeReceiptKind::check: return request.channel<=2&&request.consent&&request.deadline>GetTickCount64();
      case RuntimeReceiptKind::submit:
      case RuntimeReceiptKind::quit: return !request.channel&&request.consent&&request.deadline>GetTickCount64();
      case RuntimeReceiptKind::submit_review: return request.channel<=2&&request.consent&&request.deadline>GetTickCount64();
    }
    return false;
}
std::uint64_t field(const Frame& frame,std::size_t offset) noexcept {
    std::uint64_t value{};
    for(unsigned i=0;i<8;++i)value|=std::uint64_t{frame[offset+i]}<<(8*i);
    return value;
}
Frame challenge(const RuntimeBrokerScope& input,const RuntimeReceiptRequest& request,std::uint64_t seq) noexcept {
    Frame result{};
    std::copy(magic.begin(),magic.end(),result.begin());
    result[9]=static_cast<unsigned char>(request.purpose);
    result[10]=request.channel;
    for(unsigned i=0;i<8;++i) {
        result[16+i]=static_cast<unsigned char>(seq>>(8*i));
        result[24+i]=static_cast<unsigned char>(input.enrolled.generation>>(8*i));
        result[192+i]=static_cast<unsigned char>(request.consent>>(8*i));
        result[200+i]=static_cast<unsigned char>(request.deadline>>(8*i));
    }
    // Four scope digests and the full independently admitted challenge.
    std::copy(input.challenge.begin(),input.challenge.end(),result.begin()+32);
    std::copy(input.enrolled.install.begin(),input.enrolled.install.end(),result.begin()+64);
    std::copy(input.enrolled.slot.begin(),input.enrolled.slot.end(),result.begin()+96);
    std::copy(input.enrolled.build.begin(),input.enrolled.build.end(),result.begin()+128);
    std::copy(input.enrolled.profile.begin(),input.enrolled.profile.end(),result.begin()+160);
    return result;
}
bool exact_view(const NativeActiveSessionView& v,const RuntimeBrokerScope& s) noexcept {
    return v.abi_size==sizeof(v)&&v.abi_version==1&&v.install==s.enrolled.install
        &&v.slot==s.enrolled.slot&&v.build==s.enrolled.build&&v.profile==s.enrolled.profile
        &&v.enrolled_generation==s.enrolled.generation&&v.session_epoch&&v.profile_revision&&v.focus_epoch;
}
bool pipe_peer(HANDLE pipe,bool server,const ChildIdentity& a,const ChildIdentity& b) noexcept {
    DWORD info{},flags{}; ULONG x{},y{},xs{},ys{};
    return GetHandleInformation(pipe,&flags)&&!(flags&HANDLE_FLAG_INHERIT)&&GetFileType(pipe)==FILE_TYPE_PIPE
        &&GetNamedPipeInfo(pipe,&info,nullptr,nullptr,nullptr)&&bool(info&PIPE_SERVER_END)==server
        &&(info&PIPE_TYPE_MESSAGE)&&GetNamedPipeServerProcessId(pipe,&x)&&x==a.pid
        &&GetNamedPipeClientProcessId(pipe,&y)&&y==b.pid&&GetNamedPipeServerSessionId(pipe,&xs)&&xs==a.session
        &&GetNamedPipeClientSessionId(pipe,&ys)&&ys==b.session;
}
bool same_logon(HANDLE peer) noexcept {
    Handle a,b; DWORD size{}; TOKEN_STATISTICS x{},y{}; TOKEN_ELEVATION elevation{};
    alignas(TOKEN_USER) std::array<std::byte,sizeof(TOKEN_USER)+SECURITY_MAX_SID_SIZE> local_user{},peer_user{};
    alignas(TOKEN_MANDATORY_LABEL) std::array<std::byte,sizeof(TOKEN_MANDATORY_LABEL)+SECURITY_MAX_SID_SIZE> integrity{};
    if(!OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&a.value)||!OpenProcessToken(peer,TOKEN_QUERY,&b.value)
        ||!GetTokenInformation(b.value,TokenElevation,&elevation,sizeof(elevation),&size)
        ||size!=sizeof(elevation)||elevation.TokenIsElevated
        ||!GetTokenInformation(a.value,TokenStatistics,&x,sizeof(x),&size)||size!=sizeof(x)
        ||!GetTokenInformation(b.value,TokenStatistics,&y,sizeof(y),&size)||size!=sizeof(y)
        ||x.TokenType!=TokenPrimary||y.TokenType!=TokenPrimary
        ||x.AuthenticationId.LowPart!=y.AuthenticationId.LowPart||x.AuthenticationId.HighPart!=y.AuthenticationId.HighPart
        ||!GetTokenInformation(a.value,TokenUser,local_user.data(),static_cast<DWORD>(local_user.size()),&size)
        ||size<sizeof(TOKEN_USER)
        ||!GetTokenInformation(b.value,TokenUser,peer_user.data(),static_cast<DWORD>(peer_user.size()),&size)
        ||size<sizeof(TOKEN_USER)
        ||!GetTokenInformation(b.value,TokenIntegrityLevel,integrity.data(),static_cast<DWORD>(integrity.size()),&size)
        ||size<sizeof(TOKEN_MANDATORY_LABEL))return false;
    const auto local=reinterpret_cast<const TOKEN_USER*>(local_user.data())->User.Sid;
    const auto remote=reinterpret_cast<const TOKEN_USER*>(peer_user.data())->User.Sid;
    const auto level=reinterpret_cast<const TOKEN_MANDATORY_LABEL*>(integrity.data())->Label.Sid;
    SID_IDENTIFIER_AUTHORITY authority=SECURITY_MANDATORY_LABEL_AUTHORITY;
    return local&&remote&&level&&IsValidSid(local)&&IsValidSid(remote)&&IsValidSid(level)
        &&EqualSid(local,remote)&&*GetSidSubAuthorityCount(level)==1
        &&*GetSidSubAuthority(level,0)==SECURITY_MANDATORY_MEDIUM_RID
        &&std::memcmp(GetSidIdentifierAuthority(level),&authority,sizeof(authority))==0;
}
std::wstring broker_name(const Digest& challenge) {
    if(challenge==Digest{})return {};
    constexpr wchar_t digits[]=L"0123456789abcdef";
    std::wstring result=LR"(\\.\pipe\PresSense.protected-runtime.v1.)";
    for(const auto byte:challenge){result+=digits[byte>>4];result+=digits[byte&15];}
    return result;
}
Handle local_logon_listener(const std::wstring& name) {
    Handle token; DWORD size{};
    if(name.empty()||!OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&token.value))return {};
    (void)GetTokenInformation(token.value,TokenLogonSid,nullptr,0,&size);
    if(size<sizeof(TOKEN_GROUPS)||size>65536)return {};
    std::vector<unsigned char> bytes(size);
    if(!GetTokenInformation(token.value,TokenLogonSid,bytes.data(),size,&size))return {};
    const auto& groups=*reinterpret_cast<const TOKEN_GROUPS*>(bytes.data());
    if(groups.GroupCount!=1||!groups.Groups[0].Sid||!IsValidSid(groups.Groups[0].Sid)
        ||(groups.Groups[0].Attributes&SE_GROUP_LOGON_ID)!=SE_GROUP_LOGON_ID)return {};
    struct Text { LPWSTR value{}; ~Text(){if(value)LocalFree(value);} } sid;
    if(!ConvertSidToStringSidW(groups.Groups[0].Sid,&sid.value))return {};
    // No create-instance/append permission for clients.
    const std::wstring acl=std::wstring(L"D:P(A;;0x00100183;;;")+sid.value+L")";
    struct Descriptor { PSECURITY_DESCRIPTOR value{}; ~Descriptor(){if(value)LocalFree(value);} } sd;
    if(!ConvertStringSecurityDescriptorToSecurityDescriptorW(acl.c_str(),SDDL_REVISION_1,&sd.value,nullptr))return {};
    SECURITY_ATTRIBUTES attrs{sizeof(attrs),sd.value,FALSE};
    return Handle(CreateNamedPipeW(name.c_str(),PIPE_ACCESS_DUPLEX|FILE_FLAG_FIRST_PIPE_INSTANCE,
        PIPE_TYPE_MESSAGE|PIPE_READMODE_MESSAGE|PIPE_NOWAIT|PIPE_REJECT_REMOTE_CLIENTS,1,4096,4096,0,&attrs));
}
template<class Current>
bool receive(HANDLE pipe,HANDLE peer,Frame& frame,Current active) noexcept {
    while(active()) {
        DWORD count{};
        if(ReadFile(pipe,frame.data(),static_cast<DWORD>(frame.size()),&count,nullptr))
            return count==frame.size()&&active();
        if(GetLastError()!=ERROR_NO_DATA||WaitForSingleObject(peer,5)!=WAIT_TIMEOUT)return false;
    }
    return false;
}
bool send(HANDLE pipe,const Frame& frame) noexcept {
    DWORD size{};
    return WriteFile(pipe,frame.data(),static_cast<DWORD>(frame.size()),&size,nullptr)&&size==frame.size();
}
}

RuntimeBrokerPipe::RuntimeBrokerPipe(Handle pipe,Handle peer,HeldInstallation local,HeldInstallation remote,
    ChildIdentity launcher,ChildIdentity desktop,bool server,RuntimeBrokerScope scope,
    std::shared_ptr<RuntimeBrokerOriginal> original) noexcept : pipe_(std::move(pipe)),peer_(std::move(peer)),
    local_image_(std::move(local)),peer_image_(std::move(remote)),launcher_(launcher),desktop_(desktop),
    server_(server),scope_(scope),original_(std::move(original)) {}

bool RuntimeBrokerPipe::current(std::uint64_t cutoff,bool startup) noexcept {
    const auto now=GetTickCount64();
    const auto local=server_?launcher_:desktop_, remote=server_?desktop_:launcher_;
    return (startup?startup_remaining(now,cutoff):(cutoff>now&&cutoff-now<=1000))
        &&pipe_&&peer_&&original_&&local.pid==GetCurrentProcessId()
        &&local.pid!=remote.pid&&local.session&&local.session==remote.session&&local.creation&&remote.creation
        &&WaitForSingleObject(peer_.value,0)==WAIT_TIMEOUT
        &&local_image_.corroborate_inherited(GetCurrentProcess(),server_?Role::launcher:Role::desktop,local.session)==local
        &&peer_image_.corroborate_inherited(peer_.value,server_?Role::desktop:Role::launcher,remote.session)==remote
        &&same_logon(peer_.value)&&pipe_peer(pipe_.value,server_,launcher_,desktop_)
        &&original_->current(scope_,launcher_,desktop_)&&GetTickCount64()<cutoff;
}
std::optional<RuntimeBrokerPipe> RuntimeBrokerPipe::attach(Handle pipe,Handle peer,HeldInstallation local,
    HeldInstallation remote,ChildIdentity launcher,ChildIdentity desktop,bool server,RuntimeBrokerScope scope,
    std::uint64_t cutoff,std::shared_ptr<RuntimeBrokerOriginal> original) noexcept {
    RuntimeBrokerPipe endpoint(std::move(pipe),std::move(peer),std::move(local),std::move(remote),
        launcher,desktop,server,scope,std::move(original));
    DWORD mode=PIPE_READMODE_MESSAGE|PIPE_NOWAIT, observed{};
    if(!standard_interactive_token()||scope.challenge==Digest{}||scope.enrolled.install==Digest{}
        ||scope.enrolled.slot==Digest{}||scope.enrolled.build==Digest{}||scope.enrolled.profile==Digest{}
        ||!scope.enrolled.generation||!endpoint.current(cutoff,true)
        ||!SetNamedPipeHandleState(endpoint.pipe_.value,&mode,nullptr,nullptr)
        ||!GetNamedPipeHandleStateW(endpoint.pipe_.value,&observed,nullptr,nullptr,nullptr,nullptr,0)
        ||(mode&observed)!=mode||!endpoint.current(cutoff,true))return {};
    return endpoint;
}
std::optional<RuntimeBrokerPipe> RuntimeBrokerPipe::open_local(Handle peer,HeldInstallation local_image,
    HeldInstallation peer_image,ChildIdentity launcher,ChildIdentity desktop,bool server,RuntimeBrokerScope scope,
    std::uint64_t cutoff,std::shared_ptr<RuntimeBrokerOriginal> original,HANDLE cancel) noexcept {
    try {
        const auto mine=server?launcher:desktop,remote=server?desktop:launcher;
        const auto waiting=[&](DWORD milliseconds) noexcept {
            if(!peer||!startup_remaining(GetTickCount64(),cutoff))return false;
            const HANDLE waits[]{peer.value,cancel};
            return WaitForMultipleObjects(cancel?2u:1u,waits,FALSE,milliseconds)==WAIT_TIMEOUT
                &&startup_remaining(GetTickCount64(),cutoff);
        };
        const auto current=[&]() noexcept {
            return waiting(0)&&original&&mine.pid==GetCurrentProcessId()
                &&mine.pid!=remote.pid&&mine.session&&mine.session==remote.session&&mine.creation&&remote.creation
                &&local_image.corroborate_inherited(GetCurrentProcess(),server?Role::launcher:Role::desktop,mine.session)==mine
                &&peer_image.corroborate_inherited(peer.value,server?Role::desktop:Role::launcher,mine.session)==remote
                &&same_logon(peer.value)&&original->current(scope,launcher,desktop)&&waiting(0);
        };
        if(!standard_interactive_token()||scope.challenge==Digest{}||!current())return {};
        const auto name=broker_name(scope.challenge);
        Handle pipe;
        if(server) {
            pipe=local_logon_listener(name);
            if(!pipe)return {};
            while(waiting(0)) {
                if(ConnectNamedPipe(pipe.value,nullptr)) {
                    if(pipe_peer(pipe.value,true,launcher,desktop))break;
                    // NOWAIT can return success on the listening transition.
                } else {
                    const auto error=GetLastError();
                    if(error==ERROR_PIPE_CONNECTED)break;
                    if(error!=ERROR_PIPE_LISTENING&&error!=ERROR_NO_DATA)return {};
                }
                if(!waiting(5))return {};
            }
        } else {
            constexpr DWORD access=FILE_READ_DATA|FILE_WRITE_DATA|FILE_READ_ATTRIBUTES|FILE_WRITE_ATTRIBUTES|SYNCHRONIZE;
            while(waiting(0)) {
                pipe=Handle(CreateFileW(name.c_str(),access,0,nullptr,OPEN_EXISTING,SECURITY_SQOS_PRESENT|
                    SECURITY_IDENTIFICATION,nullptr));
                if(pipe)break;
                const auto error=GetLastError();
                if(error!=ERROR_FILE_NOT_FOUND&&error!=ERROR_PIPE_BUSY)return {};
                if(!waiting(5))return {};
            }
        }
        if(!pipe||!current()||!pipe_peer(pipe.value,server,launcher,desktop))return {};
        return attach(std::move(pipe),std::move(peer),std::move(local_image),std::move(peer_image),
            launcher,desktop,server,scope,cutoff,std::move(original));
    }catch(...){return {};}
}

std::optional<NativeActiveSessionView> RuntimeBrokerPipe::read_once(const RuntimeReceiptRequest& requested,std::uint64_t cutoff) noexcept {
    const auto exact=requested;
    if(server_||poisoned_||completed_==UINT64_MAX||exact.purpose==RuntimeReceiptKind::submit_review
        ||!request_scope(exact)||!current(cutoff))return {};
    poisoned_=true;
    auto record=challenge(scope_,exact,completed_+1); Frame response{};
    if(!send(pipe_.value,record)||!original_->wake_peer(scope_,launcher_,desktop_)
        ||!receive(pipe_.value,peer_.value,response,[&]{return current(cutoff);}))return {};
    record[8]=1;
    if(!std::equal(record.begin(),record.begin()+payload,response.begin()))return {};
    NativeActiveSessionView view{};
    std::memcpy(&view,response.data()+payload,sizeof(view));
    if(!exact_view(view,scope_)||(exact.consent&&view.current_action_consent_generation!=exact.consent)
        ||!std::all_of(response.begin()+proof_at,response.end(),[](auto b){return !b;})
        ||!request_scope(exact)||!current(cutoff))return {};
    ++completed_; poisoned_=false;
    return view;
}
std::optional<NativeSubmitReviewProof> RuntimeBrokerPipe::read_submit_review_once(
    const NativeSubmitReview& requested,std::uint64_t cutoff) noexcept {
    const auto exact=requested;
    if(server_||poisoned_||review_attempted_||completed_==UINT64_MAX||!valid_review(exact)
        ||exact.enrolled_generation!=scope_.enrolled.generation||!current(cutoff))return {};
    review_attempted_=true;
    poisoned_=true;
    const RuntimeReceiptRequest packet{RuntimeReceiptKind::submit_review,exact.channel,exact.consent,exact.action_cutoff};
    auto expected=challenge(scope_,packet,completed_+1);
    std::memcpy(expected.data()+review_at,&exact,sizeof(exact));
    Frame response{};
    if(!send(pipe_.value,expected)||!original_->wake_peer(scope_,launcher_,desktop_)
        ||!receive(pipe_.value,peer_.value,response,[&]{return current(cutoff);}))return {};
    expected[8]=1;
    if(!std::equal(expected.begin(),expected.begin()+payload,response.begin()))return {};
    NativeSubmitReviewProof proof{};
    std::memcpy(&proof.active,response.data()+payload,sizeof(proof.active));
    std::memcpy(&proof.review,response.data()+proof_at,sizeof(proof.review));
    if(!valid_review(exact)||!matches_review_proof(proof,exact)||!exact_view(proof.active,scope_)||!current(cutoff))return {};
    ++completed_;poisoned_=false;
    return proof;
}

bool RuntimeBrokerPipe::serve_once(std::uint64_t cutoff) noexcept {
    if(!server_||poisoned_||completed_==UINT64_MAX||!current(cutoff))return false;
    // Caller owns the authenticated wake/command context; no resident polling
    // is installed by this transport. No input means no attempt was opened.
    DWORD available{};
    if(!PeekNamedPipe(pipe_.value,nullptr,0,nullptr,&available,nullptr)) {poisoned_=true;return false;}
    if(!available)return false;
    poisoned_=true;
    Frame request{};
    if(!receive(pipe_.value,peer_.value,request,[&]{return current(cutoff);}))return false;
    const RuntimeReceiptRequest exact{static_cast<RuntimeReceiptKind>(request[9]),request[10],
        field(request,192),field(request,200)};
    auto record=challenge(scope_,exact,completed_+1);
    if(!request_scope(exact))return false;
    if(exact.purpose==RuntimeReceiptKind::submit_review) {
        NativeSubmitReview asked{};
        std::memcpy(&asked,request.data()+review_at,sizeof(asked));
        std::memcpy(record.data()+review_at,&asked,sizeof(asked));
        if(request!=record||review_attempted_||!valid_review(asked)||asked.channel!=exact.channel
            ||asked.consent!=exact.consent||asked.action_cutoff!=exact.deadline
            ||asked.enrolled_generation!=scope_.enrolled.generation||!current(cutoff))return false;
        review_attempted_=true;
        auto independent=original_->take_original_submit_review(scope_,asked);
        if(!independent||!matches_review_proof(*independent,asked)||!exact_view(independent->active,scope_)
            ||!valid_review(asked)||!current(cutoff))return false;
        record[8]=1;
        std::memcpy(record.data()+payload,&independent->active,sizeof(independent->active));
        std::memcpy(record.data()+proof_at,&independent->review,sizeof(independent->review));
        if(!send(pipe_.value,record)||!current(cutoff))return false;
        ++completed_;poisoned_=false;
        return true;
    }
    if(request!=record)return false;
    // Readback only: the protected broker must already own the exact pending
    // purpose/channel/consent/cutoff. Request bytes cannot create approval.
    auto view=original_->read_existing(scope_,exact);
    if(!view||!exact_view(*view,scope_)||(exact.consent&&view->current_action_consent_generation!=exact.consent)
        ||!request_scope(exact)||!current(cutoff))return false;
    record[8]=1;
    std::memcpy(record.data()+payload,&*view,sizeof(*view));
    if(!send(pipe_.value,record)||!current(cutoff))return false;
    ++completed_; poisoned_=false;
    return true;
}
std::optional<NativeActiveSessionView> RuntimeBrokerWorker::read(const RuntimeReceiptRequest& request,
    std::uint64_t cutoff) noexcept {
    if(!TryAcquireSRWLockExclusive(&guard_))return {};
    struct Unlock { SRWLOCK& guard; ~Unlock(){ReleaseSRWLockExclusive(&guard);} } unlock{guard_};
    return pipe_.read_once(request,cutoff);
}
std::optional<NativeSubmitReviewProof> RuntimeBrokerWorker::read_submit_review(
    const NativeSubmitReview& exact,std::uint64_t cutoff) noexcept {
    if(!TryAcquireSRWLockExclusive(&guard_))return {};
    struct Unlock { SRWLOCK& guard; ~Unlock(){ReleaseSRWLockExclusive(&guard);} } unlock{guard_};
    return pipe_.read_submit_review_once(exact,cutoff);
}
std::shared_ptr<RuntimeBrokerWorker> RuntimeBrokerActiveReader::take_worker(
    const ChildIdentity& launcher,const ChildIdentity& desktop,const DesktopOwnerView& exact) noexcept {
    return matches_pending(launcher,desktop,exact)?endpoint_:nullptr;
}
bool RuntimeBrokerActiveReader::matches_pending(const ChildIdentity& launcher,const ChildIdentity& desktop,
    const DesktopOwnerView& exact) noexcept {
    return endpoint_&&endpoint_->matches_peers(launcher,desktop)&&pending_&&pending_->matches_pending(launcher,desktop,exact);
}
std::optional<DesktopRuntimeCompanionSources> RuntimeBrokerActiveReader::held_companions(
    const ChildIdentity& launcher,const ChildIdentity& desktop,const DesktopOwnerView& exact) noexcept {
    if(!matches_pending(launcher,desktop,exact))return {};
    return pending_->held_companions(launcher,desktop,exact);
}
bool RuntimeBrokerActiveReader::read_acknowledged_active(const ChildIdentity& launcher,const ChildIdentity& desktop,
    const DesktopOwnerView& exact,NativeActiveSessionView& out) noexcept {
    if(!endpoint_||!endpoint_->matches_peers(launcher,desktop))return false;
    auto readback=endpoint_->read({RuntimeReceiptKind::active,0,0,0},GetTickCount64()+1000);
    const auto& r=exact.ready;
    if(!readback||readback->install!=r.install||readback->slot!=r.slot||readback->build!=r.build
        ||readback->profile!=r.profile||readback->enrolled_generation!=exact.enrollment_generation)return false;
    out=*readback;
    return true;
}
}

extern "C" bool ps_update_runtime_broker_read(void* opaque,std::uint8_t kind,std::uint8_t channel,
    std::uint64_t consent,std::uint64_t action_deadline,std::uint64_t io_deadline,
    pressense::bootstrap::NativeActiveSessionView* out) noexcept {
    if(!opaque||!out)return false;
    using namespace pressense::bootstrap;
    auto& transport=*static_cast<std::shared_ptr<RuntimeBrokerWorker>*>(opaque);
    if(!transport)return false;
    auto proof=transport->read({static_cast<RuntimeReceiptKind>(kind),channel,consent,action_deadline},io_deadline);
    if(!proof)return false;
    *out=*proof;
    return true;
}
extern "C" void ps_update_runtime_broker_release(void* opaque) noexcept {
    delete static_cast<std::shared_ptr<pressense::bootstrap::RuntimeBrokerWorker>*>(opaque);
}

extern "C" bool ps_update_runtime_broker_submit_review(void* opaque,
    const pressense::bootstrap::NativeSubmitReview* request,std::uint64_t cutoff,
    pressense::bootstrap::NativeSubmitReviewProof* out) noexcept {
    if(!opaque||!request||!out)return false;
    using namespace pressense::bootstrap;
    const auto exact=*request;
    auto& transport=*static_cast<std::shared_ptr<RuntimeBrokerWorker>*>(opaque);
    if(!transport)return false;
    auto proof=transport->read_submit_review(exact,cutoff);
    if(!proof)return false;
    *out=*proof;
    return true;
}
