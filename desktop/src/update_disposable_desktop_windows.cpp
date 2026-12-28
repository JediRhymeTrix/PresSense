#include "update_disposable_desktop_windows.hpp"
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_DESKTOP_PREMAIN) && !defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
#error "Private role6 v2 Desktop requires the existing exact admission boundary"
#endif
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
#include "update_disposable_prior_desktop_provider_windows.hpp"
#include "update_role6_desktop_admission_windows.hpp"
#include <bit>
#include <winternl.h>
#endif
#include "update_standard_interactive_windows.hpp"
#include <algorithm>
#include <atomic>

namespace pressense::bootstrap {
namespace {
bool same(const FILE_ID_INFO& a,const FILE_ID_INFO& b) noexcept {
    return a.VolumeSerialNumber==b.VolumeSerialNumber &&
        std::equal(std::begin(a.FileId.Identifier),std::end(a.FileId.Identifier),std::begin(b.FileId.Identifier));
}
bool held(HANDLE h,const FILE_ID_INFO& id,bool directory) noexcept {
    FILE_ID_INFO actual{};
    FILE_ATTRIBUTE_TAG_INFO attributes{};
    FILE_STANDARD_INFO standard{};
    return h && GetFileInformationByHandleEx(h,FileIdInfo,&actual,sizeof(actual)) && same(actual,id)
        && GetFileInformationByHandleEx(h,FileAttributeTagInfo,&attributes,sizeof(attributes))
        && !(attributes.FileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)
        && bool(attributes.FileAttributes&FILE_ATTRIBUTE_DIRECTORY)==directory
        && GetFileInformationByHandleEx(h,FileStandardInfo,&standard,sizeof(standard))
        && !standard.DeletePending && (directory || standard.NumberOfLinks==1);
}
std::wstring kernel_path(HANDLE handle) {
    std::wstring out(32768,L'\0');
    const auto size=GetFinalPathNameByHandleW(handle,out.data(),static_cast<DWORD>(out.size()),
        FILE_NAME_NORMALIZED|VOLUME_NAME_GUID);
    if (!size || size>=out.size()) return {};
    out.resize(size);
    return out;
}
bool writer_matches(HANDLE writer,const std::wstring& root) noexcept {
    try {
        FILE_STANDARD_INFO serial{};
        FILE_ATTRIBUTE_TAG_INFO attributes{};
        return writer && !root.empty() && GetFileType(writer)==FILE_TYPE_DISK
            && GetFileInformationByHandleEx(writer,FileStandardInfo,&serial,sizeof(serial))
            && !serial.Directory && !serial.DeletePending && serial.NumberOfLinks==1
            && GetFileInformationByHandleEx(writer,FileAttributeTagInfo,&attributes,sizeof(attributes))
            && !(attributes.FileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)
            && kernel_path(writer)==root+L"\\.profile-writer.lock"
            && [&]() {
                // A merely held, shareable profile leaf is not a writer lease.
                // OPEN_EXISTING read probe never creates or mutates the lock.
                Handle competing{CreateFileW((root+L"\\.profile-writer.lock").c_str(),GENERIC_READ,
                    FILE_SHARE_READ|FILE_SHARE_WRITE|FILE_SHARE_DELETE,nullptr,OPEN_EXISTING,
                    FILE_FLAG_OPEN_REPARSE_POINT,nullptr)};
                return !competing && GetLastError()==ERROR_SHARING_VIOLATION;
            }();
    } catch (...) { return false; }
}
bool duplicate(HANDLE supplied,Handle& pinned,DWORD access) noexcept {
    const auto self=GetCurrentProcess();
    return DuplicateHandle(self,supplied,self,&pinned.value,access,FALSE,0)!=FALSE;
}
bool exact_process(HANDLE held,ChildIdentity identity) noexcept {
    FILETIME created{},ended{},kernel{},user{};
    DWORD session{};
    return identity.pid && identity.creation && identity.session && GetProcessId(held)==identity.pid
        && ProcessIdToSessionId(identity.pid,&session) && session==identity.session
        && GetProcessTimes(held,&created,&ended,&kernel,&user)
        && ((std::uint64_t{created.dwHighDateTime}<<32)|created.dwLowDateTime)==identity.creation
        && WaitForSingleObject(held,0)==WAIT_TIMEOUT;
}
class HeldScratchDesktopOwner final : public DesktopContinuationAuthority {
public:
    static std::unique_ptr<HeldScratchDesktopOwner> bind(DisposableDesktopOffer& supplied,HANDLE actual_issuer,
        const ChildIdentity& issuer,const ChildIdentity& desktop,const EnrollmentScope& enrollment,
        const ReadyScope& ready,std::uint64_t cutoff) noexcept {
        try {
            auto result=std::unique_ptr<HeldScratchDesktopOwner>(new HeldScratchDesktopOwner);
            if(!supplied.capsule.still_current() || cutoff>supplied.capsule.original_cutoff()
                || !supplied.current || !supplied.lifecycle || !supplied.profile_writer || !supplied.exact_desktop_job)
                return {};
            constexpr DWORD query=PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE;
            constexpr DWORD dir=FILE_LIST_DIRECTORY|FILE_READ_ATTRIBUTES|SYNCHRONIZE;
            constexpr DWORD file=FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE;
            result->scope_=supplied.capsule.binding();
            if(!duplicate(actual_issuer,result->issuer_,query) || !duplicate(GetCurrentProcess(),result->desktop_,query)
                || !duplicate(supplied.exact_desktop_job.value,result->job_,JOB_OBJECT_QUERY)
                || !duplicate(supplied.scratch.value,result->scratch_,dir) || !duplicate(supplied.profile.value,result->profile_,file)
                || !duplicate(supplied.installed_root.value,result->excluded_root_,dir)
                || !duplicate(supplied.installed_profile.value,result->excluded_profile_,file)) return {};
            result->writer_=std::move(supplied.profile_writer);
            result->root_=kernel_path(result->scratch_.value);
            result->enrollment_=enrollment;result->ready_=ready;
            result->issuer_id_=issuer;result->desktop_id_=desktop;result->cutoff_=cutoff;
            result->live_=supplied.current;result->lifecycle_=supplied.lifecycle;
            if (!result->current(issuer,desktop,enrollment,ready,cutoff) || !supplied.capsule.still_current()) return {};
            return result;
        } catch (...) { return {}; }
    }
    bool current(const ChildIdentity& issuer,const ChildIdentity& desktop,const EnrollmentScope& enrollment,
        const ReadyScope& ready,std::uint64_t cutoff) noexcept override {
        if (checking_ || !lifecycle_ || !live_ || !cutoff || cutoff!=cutoff_ || GetTickCount64()>=cutoff_
            || issuer!=issuer_id_ || desktop!=desktop_id_ || enrollment!=enrollment_ || ready!=ready_) return false;
        checking_=true;
        const bool valid=native_current() && live_(lifecycle_.get()) && native_current();
        checking_=false;
        return valid;
    }
    bool copy_held_profile_path(std::wstring& result) noexcept override {
        try {
            if (!native_current()) return false;
            result=root_;
            return native_current();
        } catch (...) { return false; }
    }
private:
    bool native_current() const noexcept {
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting{};
        BOOL inside{},issuer_inside=TRUE;
        constexpr DWORD required=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        return GetTickCount64()<cutoff_ && exact_process(issuer_.value,issuer_id_)
            && exact_process(desktop_.value,desktop_id_) && IsProcessInJob(desktop_.value,job_.value,&inside) && inside
            && IsProcessInJob(issuer_.value,job_.value,&issuer_inside) && !issuer_inside
            && QueryInformationJobObject(job_.value,JobObjectExtendedLimitInformation,&limits,sizeof(limits),nullptr)
            && limits.BasicLimitInformation.LimitFlags==required && limits.BasicLimitInformation.ActiveProcessLimit==1
            && QueryInformationJobObject(job_.value,JobObjectBasicAccountingInformation,&accounting,sizeof(accounting),nullptr)
            && accounting.TotalProcesses==1 && accounting.ActiveProcesses==1
            && held(scratch_.value,scope_.scratch_root,true) && held(profile_.value,scope_.profile_record,false)
            && held(excluded_root_.value,scope_.installed_root,true) && held(excluded_profile_.value,scope_.installed_profile_record,false)
            && HeldInstallation::digest_small_profile(profile_.value)==scope_.plan.previous_profile
            && writer_matches(writer_.value,root_) && GetTickCount64()<cutoff_;
    }
    Handle issuer_,desktop_,job_,scratch_,profile_,excluded_root_,excluded_profile_,writer_;
    std::shared_ptr<void> lifecycle_;
    EnrollmentCurrent live_{};
    std::wstring root_;
    DisposableWriterBinding scope_{};
    EnrollmentScope enrollment_{};
    ReadyScope ready_{};
    ChildIdentity issuer_id_{},desktop_id_{};
    std::uint64_t cutoff_{};
    bool checking_{};
};class HeldScratchEnrollment final : public EnrollmentStartupAuthority {
public:
    HeldScratchEnrollment(const ApprovedDisposableCapsule& signed_scope,EnrollmentScope expected,
        std::uint64_t startup_cutoff) noexcept : signed_(signed_scope),expected_(expected),cutoff_(startup_cutoff) {}
    bool authenticate_launcher(HANDLE actual_launcher,const HeldInstallation& held,
        const EnrollmentScope& expected,std::uint64_t cutoff) noexcept override {
        const auto& aperture=signed_.scope();
        return signed_.still_current() && cutoff==cutoff_ && cutoff<=signed_.original_cutoff() && GetTickCount64()<cutoff
            && expected==expected_ && held.corroborate_inherited(actual_launcher,Role::launcher,aperture.session)
                ==ChildIdentity{aperture.pid,aperture.session,aperture.creation}
            && HeldInstallation::digest_held_regular(held.image(Role::launcher))==signed_.launcher_digest()
            && signed_.still_current() && GetTickCount64()<cutoff;
    }
private:
    const ApprovedDisposableCapsule& signed_;
    const EnrollmentScope expected_;
    const std::uint64_t cutoff_;
};

class HeldScratchEnable final : public OwnerEnableAuthority {
public:
    HeldScratchEnable(HeldScratchEnrollment& parent_auth,EnrollmentScope enrolled,ReadyScope ready,
        HANDLE exact_event,const ApprovedDisposableCapsule& signed_scope) noexcept :
        issuer_(parent_auth),enrolled_(enrolled),ready_(ready),event_(exact_event),signed_(signed_scope) {}
    bool matches(HANDLE issuer,HANDLE inherited_event,const HeldInstallation& launcher_slot,
        const HeldInstallation& candidate,const ReadyScope& ready,std::uint64_t cutoff) noexcept override {
        return ready==ready_ && signed_.still_current() && same_enable_object(event_,inherited_event)
            && issuer_.authenticate_launcher(issuer,launcher_slot,enrolled_,cutoff)
            && held(candidate.held_directory(),signed_.binding().candidate,true)
            && signed_.still_current() && GetTickCount64()<cutoff;
    }
private:
    HeldScratchEnrollment& issuer_;
    const EnrollmentScope enrolled_;
    const ReadyScope ready_;
    HANDLE event_;
    const ApprovedDisposableCapsule& signed_;
};
struct ScratchDesktop final {
    Handle scratch,profile,excluded_root,excluded_profile;
    ApprovedDisposableCapsule approved;
    std::shared_ptr<void> lifecycle;
    EnrollmentCurrent check{};
    DesktopContinuation owner;

    bool current() noexcept {
        const auto& pin=approved.binding();
        const auto& scope=approved.scope();
        const ReadyScope expected{pin.plan.installation,pin.plan.next_slot,pin.plan.approved_release,
            pin.plan.previous_profile,pin.plan.consent_generation};
        return lifecycle && check && approved.still_current() && check(lifecycle.get())
            && approved.still_current() && owner.launcher_identity()==ChildIdentity{scope.pid,scope.session,scope.creation}
            && owner.desktop_identity().pid==GetCurrentProcessId() && owner.desktop_identity().session==scope.session
            && owner.original_cutoff() && owner.original_cutoff()<=approved.original_cutoff() && owner.ready_scope()==expected
            && held(scratch.value,pin.scratch_root,true) && held(profile.value,pin.profile_record,false)
            && held(excluded_root.value,pin.installed_root,true) && held(excluded_profile.value,pin.installed_profile_record,false)
            && !same(pin.scratch_root,pin.installed_root) && !same(pin.profile_record,pin.installed_profile_record)
            && HeldInstallation::digest_small_profile(profile.value)==scope.profile && owner.current()
            && approved.still_current();
    }
    bool own_profile() noexcept {
        try {
            std::wstring path;
            if (!owner.profile_path(path)) return false;
            Handle read{CreateFileW(path.c_str(),FILE_READ_ATTRIBUTES,FILE_SHARE_READ|FILE_SHARE_WRITE,
                nullptr,OPEN_EXISTING,FILE_FLAG_BACKUP_SEMANTICS|FILE_FLAG_OPEN_REPARSE_POINT,nullptr)};
            return read && held(read.value,approved.binding().scratch_root,true) && current();
        } catch (...) { return false; }
    }
};
std::unique_ptr<ScratchDesktop> pending;
SRWLOCK lock=SRWLOCK_INIT;
enum class State { none, checking, ready, refused, closed };
State state=State::none;
}

static bool publish_disposable_desktop(DesktopContinuation owner,ApprovedDisposableCapsule approved,
    Handle scratch,Handle profile,Handle excluded_root,Handle excluded_profile,
    std::shared_ptr<void> lifecycle,EnrollmentCurrent current) noexcept {
    AcquireSRWLockExclusive(&lock);
    const bool reserved=state==State::none;
    if (reserved) state=State::checking;
    ReleaseSRWLockExclusive(&lock);
    if (!reserved) return false;
    std::unique_ptr<ScratchDesktop> proposed;
    try {
        proposed=std::make_unique<ScratchDesktop>(ScratchDesktop{std::move(scratch),std::move(profile),
            std::move(excluded_root),std::move(excluded_profile),std::move(approved),
            std::move(lifecycle),current,std::move(owner)});
    } catch (...) {}
    const bool ready=proposed && standard_interactive_token() && proposed->owner.ready_for_transfer()
        && proposed->current() && proposed->own_profile();
    AcquireSRWLockExclusive(&lock);
    const bool publish=ready && state==State::checking;
    if (state==State::checking) state=publish?State::ready:State::refused;
    if (publish) pending=std::move(proposed);
    ReleaseSRWLockExclusive(&lock);
    return publish;
}
// Only a separately acquired, protected predecessor offer enters here.
// Do not publish a continuation, create a runtime owner, or await candidate
// Enable: this child exists only to hold and then cooperatively release its
// own private scratch writer. Enrollment retains the native parent pipe.
#if !defined(PRESSENSE_PRIVATE_ROLE6_V2_DESKTOP_PREMAIN)
static std::uint32_t serve_disposable_prior(DisposablePriorDesktopOffer&& offered) noexcept {
    auto* input=&offered.held;
    const auto& predecessor=input->candidate;
    const auto scope=input->capsule.scope();
    const auto binding=input->capsule.binding();
    const auto cutoff=input->native_startup_cutoff;
    const auto tenure=input->capsule.original_cutoff();
    if (!standard_interactive_token() || !input->lifecycle || !input->current || !input->generation
        || !cutoff || cutoff>tenure || GetTickCount64()>=cutoff || !input->capsule.still_current()
        || scope.original_cutoff!=tenure || !input->launcher.unchanged() || !predecessor.unchanged()
        || offered.predecessor_build==Digest{} || binding.plan.previous_slot==binding.plan.next_slot
        || !held(predecessor.held_directory(),binding.previous,true)
        || !held(input->launcher.held_directory(),binding.previous,true)
        || HeldInstallation::digest_held_regular(input->launcher.image(Role::launcher))!=input->capsule.launcher_digest())
        return 41;
    const auto& plan=binding.plan;
    const EnrollmentScope enrolled{plan.installation,plan.previous_slot,
        offered.predecessor_build,plan.previous_profile,input->generation};
    const ReadyScope identity{enrolled.install,enrolled.slot,enrolled.build,enrolled.profile,plan.consent_generation};
    struct Guard final {
        DisposableDesktopOffer& input;
        HeldScratchDesktopOwner* owner{};
        ChildIdentity issuer{},desktop{};
        EnrollmentScope enrollment{};
        ReadyScope identity{};
        std::uint64_t tenure{};
        static bool current(void* opaque) noexcept {
            auto& g=*static_cast<Guard*>(opaque);
            const auto& ids=g.input.capsule.binding();
            if (!g.input.capsule.still_current() || !g.input.current(g.input.lifecycle.get())
                || !g.input.capsule.still_current() || !held(g.input.scratch.value,ids.scratch_root,true)
                || !held(g.input.profile.value,ids.profile_record,false)
                || !held(g.input.installed_root.value,ids.installed_root,true)
                || !held(g.input.installed_profile.value,ids.installed_profile_record,false)
                || !held(g.input.candidate.held_directory(),ids.previous,true)
                || same(ids.scratch_root,ids.installed_root) || same(ids.profile_record,ids.installed_profile_record)
                || HeldInstallation::digest_small_profile(g.input.profile.value)!=ids.plan.previous_profile) return false;
            return !g.owner || g.owner->current(g.issuer,g.desktop,g.enrollment,g.identity,g.tenure);
        }
    } guard{*input,nullptr,{scope.pid,scope.session,scope.creation},{},enrolled,identity,tenure};
    HeldScratchEnrollment authenticate(input->capsule,enrolled,cutoff);
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
    if(!input->physical||!input->physical->tools)return 41;
    const auto& peer=*input->physical;
    const DisposableEnrollmentOrigin origin{*peer.tools,peer.verifier.value,peer.process.value,peer.logical_launcher_job.value,peer.birth,input->capsule};
    auto channel=DesktopEnrollment::attach_disposable_authorized(input->launcher,predecessor,enrolled,cutoff,
        Guard::current,&guard,authenticate,origin);
#else
    auto channel=DesktopEnrollment::attach_authorized(predecessor,enrolled,cutoff,Guard::current,&guard,authenticate);
#endif
    if (!channel || GetTickCount64()>=cutoff || !Guard::current(&guard)) return 41;
    auto quit=channel->take_prior_quit();
    Handle self;
    if (!quit || !duplicate(GetCurrentProcess(),self,PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE)) return 41;
    const auto observed=predecessor.corroborate_inherited(self.value,Role::desktop,scope.session);
    if (!observed || !GetProcessId(channel->launcher_process())) return 41;
    guard.desktop=*observed;
    // Hold the exclusive writer through the native guard, but release it
    // before ACK. No installed state, UI, threads, hardware or helper start.
    auto owner=HeldScratchDesktopOwner::bind(*input,channel->launcher_process(),guard.issuer,
        guard.desktop,enrolled,identity,tenure);
    if (!owner || GetTickCount64()>=cutoff) return 41;
    guard.owner=owner.get();
    while (Guard::current(&guard)) {
        if (quit->requested(tenure,Guard::current,&guard)) {
            auto ack=quit->prepare_ack(tenure,Guard::current,&guard);
            if (!ack || !Guard::current(&guard)) return 41;
            guard.owner=nullptr;
            owner.reset();
            return Guard::current(&guard) && ack->signal()?1:41;
        }
        Sleep(20);
    }
    return 41;
}

#endif

#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
std::uint32_t run_role6_admitted_prior_before_main_once(AdmittedRole6DesktopStartup input) noexcept {
    static std::atomic_flag once;
    try {
        const auto& a=input.admission();
        const auto& e=a.expected().offer;
        if(once.test_and_set()||e.purpose!=disposable_desktop::Purpose::predecessor
            ||!standard_interactive_token()||!a.still_current()||!input.writer())return 41;
        const auto& p=*a.pins();
        const auto root=kernel_path(p.scratch.value);
        if(!writer_matches(input.writer(),root))return 41;
        const EnrollmentScope scope{e.binding.plan.installation,e.slot,e.build,e.binding.plan.previous_profile,e.generation};
        class PriorOrigin final : public EnrollmentStartupAuthority {
        public:
            explicit PriorOrigin(const VerifiedRole6DesktopAdmission& proof) noexcept:proof_(proof){}
            bool authenticate_launcher(HANDLE native,const HeldInstallation& image,const EnrollmentScope& request,
                std::uint64_t until) noexcept override {
                const auto& offer=proof_.expected().offer;
                return proof_.still_current()&&until==offer.effective&&request.slot==offer.slot&&request.build==offer.build
                    &&same_enable_object(native,proof_.pins()->logical_launcher.value)
                    &&image.corroborate_inherited(native,Role::launcher,offer.parent.session)==offer.parent
                    &&proof_.still_current();
            }
        private:
            const VerifiedRole6DesktopAdmission& proof_;
        } authority(a);
        auto channel=DesktopEnrollment::attach_role6_admitted(a,scope,authority);
        if(!channel||!a.still_current())return 41;
        auto quit=channel->take_prior_quit();
        if(!quit)return 41;
        struct Guard {
            const VerifiedRole6DesktopAdmission& admission;
            const std::wstring& root;
            HANDLE writer;
            bool released{};
            static bool current(void* raw) noexcept {
                const auto& g=*static_cast<Guard*>(raw);
                const auto& p=*g.admission.pins();
                const auto& b=g.admission.expected().offer.binding;
                return g.admission.still_current()
                    &&held(p.scratch.value,b.scratch_root,true)&&held(p.profile.value,b.profile_record,false)
                    &&held(p.excluded_root.value,b.installed_root,true)&&held(p.excluded_profile.value,b.installed_profile_record,false)
                    &&HeldInstallation::digest_small_profile(p.profile.value)==b.plan.previous_profile
                    &&(g.released||writer_matches(g.writer,g.root))&&g.admission.still_current();
            }
        } guard{a,root,input.writer()};
        const auto cutoff=e.effective;
        while(Guard::current(&guard)) {
            if(quit->requested(cutoff,Guard::current,&guard)) {
                auto ack=quit->prepare_ack(cutoff,Guard::current,&guard);
                if(!ack||!Guard::current(&guard))return 41;
                input.release_writer();
                guard.released=true;
                return Guard::current(&guard)&&ack->signal()?1:41;
            }
            const auto tick=GetTickCount64();
            if(tick>=cutoff)return 41;
            Sleep(static_cast<DWORD>((std::min)(cutoff-tick,std::uint64_t{20})));
        }
    }catch(...){}
    return 41;
}
std::uint32_t run_role6_admitted_candidate_before_main_once(AdmittedRole6DesktopStartup startup) noexcept {
    static std::atomic_flag once;
    if(once.test_and_set()||startup.admission().expected().offer.purpose!=disposable_desktop::Purpose::candidate)
        return 41;
    try {
        const auto& admitted=startup.admission();
        const auto& e=admitted.expected().offer;
        const auto& p=*admitted.pins();
        const auto& plan=e.binding.plan;
        if(!standard_interactive_token()||!admitted.still_current()||!startup.writer())return 41;
        const EnrollmentScope scope{plan.installation,plan.next_slot,plan.approved_release,plan.previous_profile,e.generation};
        const ReadyScope ready{plan.installation,plan.next_slot,plan.approved_release,plan.previous_profile,plan.consent_generation};
        struct Bound final : EnrollmentStartupAuthority {
            const VerifiedRole6DesktopAdmission& admission;
            const std::wstring root;
            HANDLE writer;
            bool released{};
            explicit Bound(const VerifiedRole6DesktopAdmission& held,HANDLE write_alias)
                :admission(held),root(kernel_path(held.pins()->scratch.value)),writer(write_alias){}
            bool authenticate_launcher(HANDLE native,const HeldInstallation& image,const EnrollmentScope& request,
                std::uint64_t until) noexcept override {
                const auto& o=admission.expected().offer;
                const auto& q=o.binding.plan;
                return current(this)&&until==o.effective
                    &&request==EnrollmentScope{q.installation,q.next_slot,q.approved_release,q.previous_profile,o.generation}
                    &&same_enable_object(native,admission.pins()->logical_launcher.value)
                    &&image.corroborate_inherited(native,Role::launcher,o.parent.session)==o.parent&&current(this);
            }
            static bool current(void* raw) noexcept {
                const auto& b=*static_cast<Bound*>(raw);
                const auto& p=*b.admission.pins();
                const auto& s=b.admission.expected().offer.binding;
                return b.admission.still_current()&&held(p.scratch.value,s.scratch_root,true)
                    &&held(p.profile.value,s.profile_record,false)&&held(p.excluded_root.value,s.installed_root,true)
                    &&held(p.excluded_profile.value,s.installed_profile_record,false)
                    &&HeldInstallation::digest_small_profile(p.profile.value)==s.plan.previous_profile
                    &&(b.released||writer_matches(b.writer,b.root))&&b.admission.still_current();
            }
        } bound(admitted,startup.writer());
        if(!Bound::current(&bound))return 41;
        PairedReadyEndpoints ports;
        auto enrolled=DesktopEnrollment::attach_role6_admitted(admitted,scope,bound,&ports);
        if(!enrolled||!ports.enable||!Bound::current(&bound))return 41;
        // The actual Enable endpoint is synchronize-only. In particular this
        // Desktop can neither set nor duplicate elevation of the event.
        const auto lib=GetModuleHandleW(L"ntdll.dll");
        const auto symbol=lib?GetProcAddress(lib,"NtQueryObject"):nullptr;
        using Query=NTSTATUS(NTAPI*)(HANDLE,OBJECT_INFORMATION_CLASS,PVOID,ULONG,PULONG);
        const auto query=std::bit_cast<Query>(symbol);
        PUBLIC_OBJECT_BASIC_INFORMATION access{};
        alignas(PUBLIC_OBJECT_TYPE_INFORMATION) std::array<std::byte,512> signal_type{};
        DWORD flags{};
        if(!query||!GetHandleInformation(ports.enable.value,&flags)||flags
            ||query(ports.enable.value,ObjectBasicInformation,&access,sizeof(access),nullptr)<0||access.GrantedAccess!=SYNCHRONIZE
            ||query(ports.enable.value,ObjectTypeInformation,signal_type.data(),static_cast<ULONG>(signal_type.size()),nullptr)<0)return 41;
        const auto type=reinterpret_cast<const PUBLIC_OBJECT_TYPE_INFORMATION*>(signal_type.data())->TypeName;
        const auto from=reinterpret_cast<UINT_PTR>(signal_type.data()),name=reinterpret_cast<UINT_PTR>(type.Buffer);
        constexpr std::wstring_view event_type=L"Event";
        if(type.Length!=event_type.size()*sizeof(wchar_t)||name<from||name-from>signal_type.size()-type.Length
            ||CompareStringOrdinal(type.Buffer,static_cast<int>(event_type.size()),event_type.data(),
                static_cast<int>(event_type.size()),FALSE)!=CSTR_EQUAL
            ||WaitForSingleObject(ports.enable.value,0)!=WAIT_TIMEOUT
            ||!enrolled->send_role6_admitted_ready_once(ports,admitted,ready,Bound::current,&bound))return 41;

        // Wait for the same paired Enable event under the original cutoff.
        // An event by itself is not sufficient: the issuer holds the journal
        // lock while signaling, so read back the exact Commit after release.
        bool enabled=false;
        while(Bound::current(&bound)) {
            const auto now=GetTickCount64();
            if(now>=e.effective)return 41;
            const DWORD slice=static_cast<DWORD>((std::min)(e.effective-now,std::uint64_t{10}));
            const auto result=WaitForSingleObject(ports.enable.value,slice);
            if(result==WAIT_TIMEOUT)continue;
            if(result!=WAIT_OBJECT_0||!Bound::current(&bound))return 41;
            if(corroborate_role6_committed_pair(*p.previous,*p.staged,plan,Bound::current,&bound)) {
                enabled=true;break;
            }
            const auto tick=GetTickCount64();
            if(tick>=e.effective)return 41;
            Sleep(static_cast<DWORD>((std::min)(e.effective-tick,std::uint64_t{10})));
        }
        if(!enabled||!Bound::current(&bound)
            ||!enrolled->send_role6_child_enable_ack_once(ports,admitted,Bound::current,&bound))return 41;
        auto quit=enrolled->take_prior_quit();
        if(!quit)return 41;
        // Even enabled, this private Desktop never enters the app or starts
        // hardware. It only holds its exact scratch writer until native Quit.
        while(Bound::current(&bound)) {
            if(quit->requested(e.effective,Bound::current,&bound)) {
                auto ack=quit->prepare_ack(e.effective,Bound::current,&bound);
                if(!ack||!Bound::current(&bound))return 41;
                startup.release_writer();
                bound.released=true;
                return Bound::current(&bound)&&ack->signal()?1:41;
            }
            const auto now=GetTickCount64();
            if(now>=e.effective)return 41;
            Sleep(static_cast<DWORD>((std::min)(e.effective-now,std::uint64_t{20})));
        }
    }catch(...){}
    return 41;
}
std::uint32_t run_role6_private_candidate_entry_once(const Role6DesktopAdmissionExpected& expected,
    std::shared_ptr<const Role6DesktopAdmissionPins> pins) noexcept {
    if(expected.offer.purpose!=disposable_desktop::Purpose::candidate)return 41;
    auto startup=take_role6_desktop_startup_once(expected,std::move(pins));
    return startup?run_role6_admitted_candidate_before_main_once(std::move(*startup)):41;
}
std::uint32_t run_role6_private_prior_entry_once(const Role6DesktopAdmissionExpected& expected,
    std::shared_ptr<const Role6DesktopAdmissionPins> pins) noexcept {
    if(expected.offer.purpose!=disposable_desktop::Purpose::predecessor)return 41;
    auto admitted=take_role6_desktop_startup_once(expected,std::move(pins));
    return admitted?run_role6_admitted_prior_before_main_once(std::move(*admitted)):41;
}
#endif

bool prepare_disposable_desktop_before_main(DisposableDesktopOffer input) noexcept {
    static std::atomic_flag attempted;
    if (attempted.test_and_set() || !standard_interactive_token() || !input.current
        || !input.lifecycle || !input.profile_writer || !input.exact_desktop_job || !input.generation)
        return false;
    const auto binding=input.capsule.binding();
    const auto scope=input.capsule.scope();
    const auto original=input.capsule.original_cutoff();
    const auto cutoff=input.native_startup_cutoff;
    struct Local {
        DisposableDesktopOffer& candidate;
        static bool current(void* data) noexcept {
            auto& input=static_cast<Local*>(data)->candidate;
            const auto& ids=input.capsule.binding();
            return input.capsule.still_current() && input.current(input.lifecycle.get()) && input.capsule.still_current()
                && held(input.scratch.value,ids.scratch_root,true)
                && held(input.profile.value,ids.profile_record,false)
                && held(input.installed_root.value,ids.installed_root,true)
                && held(input.installed_profile.value,ids.installed_profile_record,false)
                && held(input.candidate.held_directory(),ids.candidate,true)
                && HeldInstallation::digest_small_profile(input.profile.value)==ids.plan.previous_profile
                && input.capsule.still_current();
        }
    } local{input};
    if (!Local::current(&local) || !input.launcher.unchanged() || !input.candidate.unchanged()
        || HeldInstallation::digest_held_regular(input.launcher.image(Role::launcher))!=input.capsule.launcher_digest()
        || scope.original_cutoff!=original || !cutoff || cutoff>original
        || GetTickCount64()>=cutoff || same(binding.scratch_root,binding.installed_root)
        || same(binding.profile_record,binding.installed_profile_record)) return false;
    const auto& plan=binding.plan;
    const EnrollmentScope enrolled{plan.installation,plan.next_slot,plan.approved_release,
        plan.previous_profile,input.generation};
    const ReadyScope ready{plan.installation,plan.next_slot,plan.approved_release,
        plan.previous_profile,plan.consent_generation};
    HeldScratchEnrollment authenticate(input.capsule,enrolled,cutoff);
    PairedReadyEndpoints endpoints;
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_DISPOSABLE_PROVISIONER)
    if(!input.physical||!input.physical->tools)return false;
    const auto& peer=*input.physical;
    const DisposableEnrollmentOrigin origin{*peer.tools,peer.verifier.value,peer.process.value,peer.logical_launcher_job.value,peer.birth,input.capsule};
    auto enrollment=DesktopEnrollment::attach_disposable_authorized(input.launcher,input.candidate,enrolled,cutoff,
        Local::current,&local,authenticate,origin,&endpoints);
#else
    auto enrollment=DesktopEnrollment::attach_shipped_authorized(input.launcher,input.candidate,enrolled,cutoff,
        Local::current,&local,authenticate,endpoints);
#endif
    if (!enrollment || !Local::current(&local)) return false;
    std::unique_ptr<HeldScratchDesktopOwner> owner;
    try {
        const ChildIdentity issuer{scope.pid,scope.session,scope.creation};
        Handle own;
        const auto self=GetCurrentProcess();
        if (!DuplicateHandle(self,self,self,&own.value,PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,0))
            return false;
        const auto observed=input.candidate.corroborate_inherited(own.value,Role::desktop,scope.session);
        std::wstring profile_path;
        if (!observed) return false;
        owner=HeldScratchDesktopOwner::bind(input,enrollment->launcher_process(),issuer,*observed,enrolled,ready,cutoff);
        if (!owner || !owner->copy_held_profile_path(profile_path) || profile_path.empty() || profile_path.size()>=32768
            || profile_path.find(L'\0')!=std::wstring::npos) return false;
        Handle profile_dir{CreateFileW(profile_path.c_str(),FILE_READ_ATTRIBUTES,FILE_SHARE_READ|FILE_SHARE_WRITE,
            nullptr,OPEN_EXISTING,FILE_FLAG_BACKUP_SEMANTICS|FILE_FLAG_OPEN_REPARSE_POINT,nullptr)};
        if (!profile_dir || !held(profile_dir.value,binding.scratch_root,true) || !Local::current(&local)) return false;
    } catch (...) { return false; }
    if (!enrollment->send_disposable_ready_once(endpoints,input.capsule,ready,Local::current,&local)
        || !Local::current(&local)) return false;

    // OwnerEnable takes ownership of the image pins. The preflight guard
    // must not refer to those moved-from images while the actual gate waits.
    struct EnabledCurrent final {
        DisposableDesktopOffer& input;
        static bool current(void* data) noexcept {
            auto& input=static_cast<EnabledCurrent*>(data)->input;
            const auto& ids=input.capsule.binding();
            return input.capsule.still_current() && input.current(input.lifecycle.get())
                && held(input.scratch.value,ids.scratch_root,true)
                && held(input.profile.value,ids.profile_record,false)
                && held(input.installed_root.value,ids.installed_root,true)
                && held(input.installed_profile.value,ids.installed_profile_record,false)
                && HeldInstallation::digest_small_profile(input.profile.value)==ids.plan.previous_profile
                && input.capsule.still_current();
        }
    } waiting{input};
    HeldScratchEnable enable(authenticate,enrolled,ready,endpoints.enable.value,input.capsule);
    OwnerEnable gate(enable);
    auto enabled=gate.acquire(std::move(input.launcher),std::move(input.candidate),enrollment->launcher_process(),
        endpoints.enable.value,ready,cutoff,EnabledCurrent::current,&waiting);
    if (!enabled || !EnabledCurrent::current(&waiting)) return false;
    auto continuation=DesktopContinuation::join(std::move(*enabled),std::move(*enrollment),std::move(owner));
    if (!continuation || !EnabledCurrent::current(&waiting)) return false;
    return publish_disposable_desktop(std::move(*continuation),std::move(input.capsule),std::move(input.scratch),
        std::move(input.profile),std::move(input.installed_root),std::move(input.installed_profile),
        std::move(input.lifecycle),input.current);
}
}

extern "C" std::uint32_t ps_update_disposable_desktop_lifecycle() noexcept {
    using namespace pressense::bootstrap;
    static std::atomic_flag entry;
    if (entry.test_and_set()) return 41;
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_DESKTOP_PREMAIN)
    // This dedicated private PE is terminal-only even on missing policy
    // or refusal; it must never initialize the installed application.
    auto held=acquire_independently_verified_role6_v2_desktop_startup_once();
    if(!held||!held->admission().still_current()||!held->writer())return 41;
    switch(held->admission().expected().offer.purpose) {
        case disposable_desktop::Purpose::candidate:
            return run_role6_admitted_candidate_before_main_once(std::move(*held))==1?1:41;
        case disposable_desktop::Purpose::predecessor:
            return run_role6_admitted_prior_before_main_once(std::move(*held))==1?1:41;
        default: return 41;
    }
#else
    if (auto prior=acquire_disposable_prior_desktop_offer()) return serve_disposable_prior(std::move(*prior));
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
    if(configured_role6_prior_attempt_observed())return 41;
#endif
    if (auto supplied=acquire_disposable_desktop_offer()) {
        // Once a protected supplier claims this route, an incomplete or
        // expired bundle may not enter the normal app.
        if (!prepare_disposable_desktop_before_main(std::move(*supplied))) return 41;
    }
    AcquireSRWLockExclusive(&lock);
    const auto selected=state;
    state=State::closed;
    auto scratch=std::move(pending);
    ReleaseSRWLockExclusive(&lock);
    if (selected==State::none) return 0;
    if (selected!=State::ready || !scratch || !scratch->current() || !scratch->owner.consume_enable()
        || !scratch->current()) return 41;
    while(scratch->current()) {
        if(scratch->owner.quit_requested()) {
            auto ack=scratch->owner.prepare_quit_ack();
            if(!ack || !scratch->current()) return 41;
            // The native writer/profile and all Desktop owner leases must
            // already be gone when the actual OS Quit ACK is emitted.
            scratch.reset();
            return ack->signal()?1:41;
        }
        Sleep(10);
    }
    return 41;
#endif
}
