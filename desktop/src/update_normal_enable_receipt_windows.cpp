#include "update_normal_enable_receipt_windows.hpp"
#include "update_owner_enable_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#include <algorithm>
#include <cstring>
#include <utility>

namespace pressense::bootstrap {
namespace {
using Wire=std::array<unsigned char,296>;
constexpr std::array<unsigned char,8> magic{'P','S','N','E','A','0','0','1'};
bool original_shape(const NormalEnableReceiptScope& s) noexcept {
    return s.challenge!=Digest{}&&s.enrolled.generation&&s.ready.consent&&s.supervisor.pid&&s.issuer.pid&&s.desktop.pid
        &&s.supervisor.pid!=s.issuer.pid&&s.supervisor.pid!=s.desktop.pid&&s.issuer.pid!=s.desktop.pid
        &&s.supervisor.session&&s.supervisor.session==s.issuer.session&&s.supervisor.session==s.desktop.session
        &&s.supervisor.creation&&s.issuer.creation&&s.desktop.creation
        &&s.enrolled.install!=Digest{}&&s.enrolled.slot!=Digest{}&&s.enrolled.build!=Digest{}&&s.enrolled.profile!=Digest{}
        &&s.ready.install==s.enrolled.install&&s.ready.slot==s.enrolled.slot
        &&s.ready.build==s.enrolled.build&&s.ready.profile==s.enrolled.profile
        &&s.plan.previous_slot!=Digest{}&&s.plan.previous_slot!=s.plan.next_slot
        &&s.plan.installation==s.enrolled.install&&s.plan.approved_release==s.enrolled.build
        &&s.plan.previous_profile==s.enrolled.profile&&s.plan.next_slot==s.enrolled.slot
        &&s.plan.consent_generation==s.ready.consent;
}
Wire exact_receipt(const NormalEnableReceiptScope& x) noexcept {
    Wire result{};
    std::copy(magic.begin(),magic.end(),result.begin());
    const auto num=[&](std::size_t at,std::uint64_t value,unsigned bytes)noexcept{
        for(unsigned i=0;i<bytes;++i)result[at+i]=static_cast<unsigned char>(value>>(i*8));
    };
    const auto peer=[&](std::size_t at,const ChildIdentity& id)noexcept{
        num(at,id.pid,4);num(at+4,id.session,4);num(at+8,id.creation,8);
    };
    const auto digest=[&](std::size_t at,const Digest& d)noexcept{
        std::copy(d.begin(),d.end(),result.begin()+at);
    };
    peer(8,x.supervisor);peer(24,x.issuer);peer(40,x.desktop);
    num(56,x.cutoff,8);num(64,x.enrolled.generation,8);num(72,x.ready.consent,8);
    digest(80,x.challenge);digest(112,x.enrolled.install);digest(144,x.enrolled.slot);
    digest(176,x.enrolled.build);digest(208,x.enrolled.profile);digest(240,x.plan.previous_slot);
    return result;
}
bool exact_pipe_peer(HANDLE pipe,bool server,const NormalEnableReceiptScope& s) noexcept {
    ULONG a{},b{},as{},bs{}; DWORD flags{},mode{},info{};
    return GetHandleInformation(pipe,&flags)&&!(flags&HANDLE_FLAG_INHERIT)
        &&GetFileType(pipe)==FILE_TYPE_PIPE&&GetNamedPipeInfo(pipe,&info,nullptr,nullptr,nullptr)
        &&bool(info&PIPE_SERVER_END)==server&&(info&PIPE_TYPE_MESSAGE)
        &&GetNamedPipeHandleStateW(pipe,&mode,nullptr,nullptr,nullptr,nullptr,0)
        &&(mode&(PIPE_NOWAIT|PIPE_READMODE_MESSAGE))==(PIPE_NOWAIT|PIPE_READMODE_MESSAGE)
        &&GetNamedPipeServerProcessId(pipe,&a)&&a==s.supervisor.pid
        &&GetNamedPipeClientProcessId(pipe,&b)&&b==s.desktop.pid
        &&GetNamedPipeServerSessionId(pipe,&as)&&as==s.supervisor.session
        &&GetNamedPipeClientSessionId(pipe,&bs)&&bs==s.desktop.session;
}
}
NormalEnableReceiptPipe::NormalEnableReceiptPipe(Handle pipe,Handle peer,Handle job,Handle enable,
    HeldInstallation self,HeldInstallation peer_image,NormalEnableReceiptScope scope,bool supervisor,
    std::shared_ptr<OriginalNormalEnableReceipt> original) noexcept : pipe_(std::move(pipe)),peer_(std::move(peer)),
    job_(std::move(job)),enable_(std::move(enable)),self_(std::move(self)),peer_image_(std::move(peer_image)),
    scope_(scope),supervisor_(supervisor),original_(std::move(original)) {}

std::unique_ptr<NormalEnableReceiptPipe> NormalEnableReceiptPipe::capture(Handle pipe,Handle peer,Handle job,
    Handle enable,HeldInstallation self,HeldInstallation peer_image,NormalEnableReceiptScope scope,bool supervisor,
    std::shared_ptr<OriginalNormalEnableReceipt> original) noexcept {
    try {
        if(!standard_interactive_token()||!original_shape(scope))return {};
        auto result=std::unique_ptr<NormalEnableReceiptPipe>(new NormalEnableReceiptPipe(std::move(pipe),std::move(peer),
            std::move(job),std::move(enable),std::move(self),std::move(peer_image),scope,supervisor,std::move(original)));
        return result->current()?std::move(result):nullptr;
    }catch(...){return {};}
}
bool NormalEnableReceiptPipe::current() const noexcept {
    const auto now=GetTickCount64();
    if(now>=scope_.cutoff||scope_.cutoff-now>5000||!pipe_||!peer_||!job_||!enable_||!original_)return false;
    const auto self=GetCurrentProcess();
    const auto& local=supervisor_?scope_.supervisor:scope_.desktop;
    const auto& remote=supervisor_?scope_.desktop:scope_.supervisor;
    const auto desktop=supervisor_?peer_.value:self;
    BOOL member{};
    return local.pid==GetCurrentProcessId()&&WaitForSingleObject(peer_.value,0)==WAIT_TIMEOUT
        &&self_.corroborate_inherited(self,supervisor_?Role::launcher:Role::desktop,local.session)==local
        &&peer_image_.corroborate_inherited(peer_.value,supervisor_?Role::desktop:Role::launcher,remote.session)==remote
        &&IsProcessInJob(desktop,job_.value,&member)&&member&&exact_pipe_peer(pipe_.value,supervisor_,scope_)
        &&original_->current(scope_,job_.value,enable_.value)&&GetTickCount64()<scope_.cutoff;
}
bool NormalEnableReceiptPipe::matches_desktop(const ChildIdentity& launcher,const ChildIdentity& desktop,
    const EnrollmentScope& enrolled,const ReadyScope& ready,const Digest& challenge,HANDLE enable,std::uint64_t cutoff) noexcept {
    return !supervisor_&&!attempted_&&launcher==scope_.issuer&&desktop==scope_.desktop&&enrolled==scope_.enrolled
        &&ready==scope_.ready&&challenge==scope_.challenge&&cutoff==scope_.cutoff
        &&same_enable_object(enable,enable_.value)&&current();
}
bool NormalEnableReceiptPipe::matches_supervisor(const ChildIdentity& supervisor,const ChildIdentity& issuer,
    const ChildIdentity& desktop,const EnrollmentScope& enrollment,const ReadyScope& ready,const Plan& plan,
    HANDLE exact_job,std::uint64_t cutoff) noexcept {
    // Ownership of the original measured pipe survives its one-use receive.
    // This is enduring correlation, not permission to read another receipt.
    return supervisor_&&supervisor==scope_.supervisor&&issuer==scope_.issuer
        &&desktop==scope_.desktop&&enrollment==scope_.enrolled&&ready==scope_.ready&&plan==scope_.plan
        &&cutoff==scope_.cutoff&&same_enable_object(exact_job,job_.value)&&current();
}
bool NormalEnableReceiptPipe::send_consumed_once() noexcept {
    if(supervisor_||std::exchange(attempted_,true)||!current())return false;
    const auto message=exact_receipt(scope_);
    DWORD count{};
    // Fixed message within the established local pipe's original deadline.
    // Any uncertain send is one-use; never retry or report an unstarted Enable.
    return WriteFile(pipe_.value,message.data(),static_cast<DWORD>(message.size()),&count,nullptr)
        &&count==message.size()&&current();
}
bool NormalEnableReceiptPipe::receive_consumed_once() noexcept {
    if(!supervisor_||std::exchange(attempted_,true)||!current())return false;
    const auto expected=exact_receipt(scope_);
    Wire observed{};
    while(GetTickCount64()<scope_.cutoff) {
        DWORD count{};
        if(ReadFile(pipe_.value,observed.data(),static_cast<DWORD>(observed.size()),&count,nullptr))
            return count==observed.size()&&observed==expected&&current();
        if(GetLastError()!=ERROR_NO_DATA||WaitForSingleObject(peer_.value,5)!=WAIT_TIMEOUT)return false;
    }
    return false;
}
}
