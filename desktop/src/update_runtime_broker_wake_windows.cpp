#include "update_runtime_broker_wake_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#include <algorithm>
#include <cstring>
#include <winternl.h>

namespace pressense::bootstrap {
namespace {
constexpr DWORD peer_access=PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE;

bool event_signal_only(HANDLE h) noexcept {
    DWORD flags{};
    if(!h||h==INVALID_HANDLE_VALUE||!GetHandleInformation(h,&flags)||(flags&HANDLE_FLAG_INHERIT))return false;
    using Query=NTSTATUS(NTAPI*)(HANDLE,OBJECT_INFORMATION_CLASS,PVOID,ULONG,PULONG);
    const auto ntdll=GetModuleHandleW(L"ntdll.dll");
    if(!ntdll)return false;
    const auto symbol=GetProcAddress(ntdll,"NtQueryObject");
    Query query{};
    static_assert(sizeof(query)==sizeof(symbol));
    std::memcpy(&query,&symbol,sizeof(query));
    PUBLIC_OBJECT_BASIC_INFORMATION info{};
    alignas(PUBLIC_OBJECT_TYPE_INFORMATION) std::array<unsigned char,512> type{};
    constexpr wchar_t expected[]=L"Event";
    if(!query||query(h,ObjectBasicInformation,&info,sizeof(info),nullptr)!=0
        ||info.GrantedAccess!=EVENT_MODIFY_STATE
        ||query(h,ObjectTypeInformation,type.data(),static_cast<ULONG>(type.size()),nullptr)!=0)return false;
    const auto name=reinterpret_cast<const PUBLIC_OBJECT_TYPE_INFORMATION*>(type.data())->TypeName;
    return name.Length==sizeof(expected)-sizeof(wchar_t)&&name.Buffer
        &&std::memcmp(name.Buffer,expected,name.Length)==0;
}

bool matches(const RuntimeBrokerScope& a,const RuntimeBrokerScope& b) noexcept {
    return a.challenge==b.challenge&&a.enrolled==b.enrolled;
}

// Pins one original and one orientation. Client has signal-only wake;
// host owns cancel wait and never gains authorization from the event.
class WakeOriginal final : public RuntimeBrokerOriginal {
public:
    WakeOriginal(RuntimeBrokerScope scope,ChildIdentity server,ChildIdentity client,
        std::shared_ptr<RuntimeBrokerOriginal> original,Handle signal,HANDLE cancel) noexcept :
        scope_(scope),server_(server),client_(client),original_(std::move(original)),signal_(std::move(signal)),cancel_(cancel) {}
    bool current(const RuntimeBrokerScope& scope,const ChildIdentity& server,const ChildIdentity& client) noexcept override {
        return matches(scope,scope_)&&server==server_&&client==client_&&original_
            &&(!cancel_||WaitForSingleObject(cancel_,0)==WAIT_TIMEOUT)
            &&original_->current(scope_,server_,client_)
            &&(!cancel_||WaitForSingleObject(cancel_,0)==WAIT_TIMEOUT);
    }
    bool wake_peer(const RuntimeBrokerScope& scope,const ChildIdentity& server,const ChildIdentity& client) noexcept override {
        return signal_&&GetCurrentProcessId()==client_.pid&&current(scope,server,client)
            &&SetEvent(signal_.value)&&current(scope,server,client);
    }
    std::optional<NativeActiveSessionView> read_existing(const RuntimeBrokerScope& scope,
        const RuntimeReceiptRequest& request) noexcept override {
        if(signal_||GetCurrentProcessId()!=server_.pid||!current(scope,server_,client_))return {};
        auto view=original_->read_existing(scope_,request);
        return view&&current(scope,server_,client_)?view:std::nullopt;
    }
    std::optional<NativeSubmitReviewProof> take_original_submit_review(const RuntimeBrokerScope& scope,
        const NativeSubmitReview& exact) noexcept override {
        if(signal_||GetCurrentProcessId()!=server_.pid||!current(scope,server_,client_))return {};
        auto proof=original_->take_original_submit_review(scope_,exact);
        return proof&&current(scope,server_,client_)?proof:std::nullopt;
    }
private:
    RuntimeBrokerScope scope_;
    ChildIdentity server_,client_;
    std::shared_ptr<RuntimeBrokerOriginal> original_;
    Handle signal_;
    HANDLE cancel_{};
};
}

RuntimeBrokerHost::~RuntimeBrokerHost() {
    if(cancel_)(void)SetEvent(cancel_.value);
    if(worker_.joinable())worker_.join();
}

std::unique_ptr<RuntimeBrokerHost> RuntimeBrokerHost::start(Handle parked,HANDLE exact_thread,
    HeldInstallation launcher_image,HeldInstallation desktop_image,ChildIdentity launcher,ChildIdentity desktop,
    RuntimeBrokerScope scope,std::uint64_t cutoff,std::shared_ptr<RuntimeBrokerParkedOriginal> original,
    HANDLE& target_signal) noexcept {
    try {
        const auto current=[&]() noexcept {
            const auto now=GetTickCount64();
            return parked&&exact_thread&&original&&scope.challenge!=Digest{}&&cutoff>now&&cutoff-now<=5000
                &&standard_interactive_token()&&launcher.pid==GetCurrentProcessId()&&launcher.pid!=desktop.pid
                &&launcher.session&&launcher.session==desktop.session&&launcher.creation&&desktop.creation
                &&GetProcessIdOfThread(exact_thread)==desktop.pid&&WaitForSingleObject(parked.value,0)==WAIT_TIMEOUT
                &&launcher_image.corroborate_inherited(GetCurrentProcess(),Role::launcher,launcher.session)==launcher
                &&desktop_image.corroborate_parked(parked.value,Role::desktop,desktop.session)==desktop
                &&original->current(scope,launcher,desktop)
                &&original->admits_parked(parked.value,exact_thread,launcher,desktop,scope,cutoff)
                &&GetTickCount64()<cutoff;
        };
        if(!current())return {};
        const auto self=GetCurrentProcess();
        Handle event{CreateEventW(nullptr,FALSE,FALSE,nullptr)},wait_event,wait_peer,connector_peer;
        auto host=std::unique_ptr<RuntimeBrokerHost>(new RuntimeBrokerHost);
        host->cancel_=Handle(CreateEventW(nullptr,TRUE,FALSE,nullptr));
        if(!event||!host->cancel_
            ||!DuplicateHandle(self,event.value,self,&wait_event.value,SYNCHRONIZE,FALSE,0)
            ||!DuplicateHandle(self,parked.value,self,&wait_peer.value,peer_access,FALSE,0)
            ||!DuplicateHandle(self,parked.value,self,&connector_peer.value,peer_access,FALSE,0)
            ||!current())return {};
        HANDLE remote{};
        if(!DuplicateHandle(self,event.value,parked.value,&remote,EVENT_MODIFY_STATE,FALSE,0)||!remote)return {};
        // The target is still under exact parked child custody. If this last
        // check or worker start fails, caller must reap that child; never try
        // to find/close a remote numeric handle from ambient processes.
        if(!current())return {};
        const auto cancel=host->cancel_.value;
        auto authority=std::make_shared<WakeOriginal>(scope,launcher,desktop,original,Handle{},cancel);
        host->worker_=std::thread([cancel,wait=std::move(wait_event),peer=std::move(wait_peer),
            connect=std::move(connector_peer),l=std::move(launcher_image),d=std::move(desktop_image),
            launcher,desktop,scope,authority=std::move(authority),cutoff]() mutable noexcept {
            const auto now=GetTickCount64();
            if(now>=cutoff||WaitForSingleObject(cancel,0)!=WAIT_TIMEOUT)return;
            auto pipe=RuntimeBrokerPipe::open_local(std::move(connect),std::move(l),std::move(d),launcher,
                desktop,true,scope,cutoff,authority,cancel);
            if(!pipe)return;
            const HANDLE waits[]{cancel,peer.value,wait.value};
            for(;;){
                // Cancel and process retirement are prioritized over wake.
                if(WaitForMultipleObjects(3,waits,FALSE,INFINITE)!=WAIT_OBJECT_0+2)return;
                if(!pipe->serve_once(GetTickCount64()+1000))return;
            }
        });
        target_signal=remote;
        return host;
    }catch(...){return {};}
}

std::shared_ptr<RuntimeBrokerOriginal> adopt_runtime_broker_wake(Handle signal,RuntimeBrokerScope scope,
    ChildIdentity launcher,ChildIdentity desktop,std::shared_ptr<RuntimeBrokerOriginal> original) noexcept {
    try {
        if(!original||desktop.pid!=GetCurrentProcessId()||launcher.pid==desktop.pid
            ||!scope.enrolled.generation||scope.challenge==Digest{}||!standard_interactive_token()
            ||!event_signal_only(signal.value)||!original->current(scope,launcher,desktop))return {};
        return std::make_shared<WakeOriginal>(scope,launcher,desktop,std::move(original),std::move(signal),nullptr);
    }catch(...){return {};}
}
std::shared_ptr<RuntimeBrokerWorker> open_runtime_broker_client(HeldRuntimeBrokerDesktopBoot&& input) noexcept {
    try {
        // No new absolute deadline, not derived from the signal.
        const auto now=GetTickCount64();
        if(input.original_cutoff<=now||input.original_cutoff-now>5000
            ||!input.exact_launcher_process||!input.original)return {};
        auto authority=adopt_runtime_broker_wake(std::move(input.signal),input.scope,input.launcher,
            input.desktop,std::move(input.original));
        if(!authority)return {};
        auto pipe=RuntimeBrokerPipe::open_local(std::move(input.exact_launcher_process),
            std::move(input.desktop_image),std::move(input.launcher_image),input.launcher,input.desktop,false,
            input.scope,input.original_cutoff,std::move(authority));
        if(!pipe||GetTickCount64()>=input.original_cutoff)return {};
        return std::make_shared<RuntimeBrokerWorker>(std::move(*pipe));
    }catch(...){return {};}
}
}
