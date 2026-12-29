#include "update_disposable_startup_transport_windows.hpp"
#include "update_owner_enable_windows.hpp"
#include "update_disposable_desktop_offer_wire_windows.hpp"

namespace pressense::bootstrap {
namespace {
bool current(std::uint64_t cap,EnrollmentCurrent check,void* scope) noexcept {
    return cap && check && scope && GetTickCount64()<cap && check(scope) && GetTickCount64()<cap;
}
}
bool send_disposable_startup_once(Handle writer,const disposable_ingress::Scope& proposed,
    std::uint64_t cap,EnrollmentCurrent check,void* lease) noexcept {
    const auto scope=proposed;
    const auto frame=disposable_ingress::scope_record(scope);
    DWORD flags=PIPE_NOWAIT, sent{};
    if (!writer || GetFileType(writer.value)!=FILE_TYPE_PIPE || !current(cap,check,lease)
        || !disposable_ingress::matches(frame,scope,cap,GetTickCount64())
        || !SetNamedPipeHandleState(writer.value,&flags,nullptr,nullptr)
        || !WriteFile(writer.value,frame.data(),static_cast<DWORD>(frame.size()),&sent,nullptr)
        || sent!=frame.size()) return false;
    return current(cap,check,lease);
}

bool receive_disposable_startup_once(Handle reader,const disposable_ingress::Scope& proposed,
    std::uint64_t cap,EnrollmentCurrent check,void* lease) noexcept {
    const auto scope=proposed;
    if (!reader || GetFileType(reader.value)!=FILE_TYPE_PIPE) return false;
    std::array<unsigned char,disposable_ingress::size> frame{};
    std::size_t offset{};
    while (current(cap,check,lease)) {
        DWORD pending{};
        if (!PeekNamedPipe(reader.value,nullptr,0,nullptr,&pending,nullptr))
            return GetLastError()==ERROR_BROKEN_PIPE && offset==frame.size()
                && disposable_ingress::matches(frame,scope,cap,GetTickCount64()) && current(cap,check,lease);
        if (pending>frame.size()-offset) return false;
        if (!pending) { Sleep(3); continue; }
        DWORD count{};
        if (!ReadFile(reader.value,frame.data()+offset,pending,&count,nullptr) || !count || count>pending)
            return false;
        offset+=count;
    }
    return false;
}

namespace {
constexpr auto entries=static_cast<std::size_t>(DisposableStageRole::count);
constexpr std::array<unsigned char,4> stage_magic{'D','H','R','1'};
constexpr std::size_t descriptor_offset=disposable_ingress::size+stage_magic.size();
constexpr std::size_t frame_bytes=descriptor_offset+8*entries;
constexpr DWORD stage_access(std::size_t index) noexcept {
    const auto role=static_cast<DisposableStageRole>(index);
    const bool directory=role==DisposableStageRole::scratch || role==DisposableStageRole::previous
        || role==DisposableStageRole::candidate || role==DisposableStageRole::installed_root;
    return (directory?FILE_LIST_DIRECTORY:FILE_READ_DATA)|FILE_READ_ATTRIBUTES|SYNCHRONIZE;
}
bool same_id(HANDLE actual,const FILE_ID_INFO& expected) noexcept {
    FILE_ID_INFO actual_id{};
    return actual && expected.VolumeSerialNumber && GetFileType(actual)==FILE_TYPE_DISK
        && GetFileInformationByHandleEx(actual,FileIdInfo,&actual_id,sizeof(actual_id))
        && actual_id.VolumeSerialNumber==expected.VolumeSerialNumber
        && std::equal(std::begin(actual_id.FileId.Identifier),std::end(actual_id.FileId.Identifier),
            std::begin(expected.FileId.Identifier));
}
}

bool matches_disposable_stage(const DisposableStageHandles& held,
    const std::array<HANDLE,entries>& expected) noexcept {
    for (std::size_t i=0;i<entries;++i) {
        FILE_ID_INFO id{};
        if (!GetFileInformationByHandleEx(expected[i],FileIdInfo,&id,sizeof(id))
            || !same_id(held.roles[i].value,id)) return false;
    }
    return true;
}

bool send_disposable_held_startup_once(Handle writer,HANDLE recipient,const ApprovedDisposableCapsule& approved,
    const DisposableStageHandles& stage,HANDLE exact_verifier,EnrollmentCurrent check,void* lease) noexcept {
    const auto scope=approved.scope();
    const auto& binding=approved.binding();
    const auto cap=approved.original_cutoff();
    FILETIME born{},ended{},kernel{},user{};
    DWORD session{};
    if (!writer || !recipient || !approved.still_current() || !check || !lease
        || GetProcessId(recipient)!=scope.pid || !ProcessIdToSessionId(scope.pid,&session) || session!=scope.session
        || !GetProcessTimes(recipient,&born,&ended,&kernel,&user)
        || ((std::uint64_t{born.dwHighDateTime}<<32)|born.dwLowDateTime)!=scope.creation
        || WaitForSingleObject(recipient,0)!=WAIT_TIMEOUT) return false;
    const auto self=GetCurrentProcess();
    DisposableStageHandles frozen;
    for (std::size_t i=0;i<entries;++i)
        if (!DuplicateHandle(self,stage.roles[i].value,self,&frozen.roles[i].value,stage_access(i),FALSE,0))
            return false;
    if (!same_enable_object(frozen.get(DisposableStageRole::verifier),exact_verifier)) return false;
    const std::array ids{binding.scratch_root,binding.previous,binding.candidate,binding.profile_record,
        binding.installed_root,binding.installed_profile_record};
    for (std::size_t i=0;i<ids.size();++i) if(!same_id(frozen.roles[i].value,ids[i])) return false;
    if (HeldInstallation::digest_held_regular(frozen.get(DisposableStageRole::launcher))!=approved.launcher_digest()
        || HeldInstallation::digest_held_regular(frozen.get(DisposableStageRole::catalog))!=scope.catalog
        || HeldInstallation::digest_small_profile(frozen.get(DisposableStageRole::profile))!=scope.profile) return false;

    const auto audience=disposable_ingress::scope_record(scope);
    std::array<unsigned char,frame_bytes> bytes{};
    std::copy(audience.begin(),audience.end(),bytes.begin());
    std::copy(stage_magic.begin(),stage_magic.end(),bytes.begin()+disposable_ingress::size);
    for (std::size_t i=0;i<entries;++i) {
        // The original parked handle came from this issuer's CreateProcess,
        // not a PID from the wire. Never close remote aliases on failure;
        // issuer retains the exact Job until positively reaped.
        HANDLE remote{};
        if (!approved.still_current() || !current(cap,check,lease)
            || !DuplicateHandle(self,frozen.roles[i].value,recipient,&remote,stage_access(i),FALSE,0)) return false;
        const auto token=static_cast<std::uint64_t>(reinterpret_cast<UINT_PTR>(remote));
        for (unsigned offset=0;offset<8;++offset)
            bytes[descriptor_offset+8*i+offset]=static_cast<unsigned char>(token>>(8*offset));
    }
    DWORD mode=PIPE_NOWAIT, written{};
    return approved.still_current() && current(cap,check,lease)
        && SetNamedPipeHandleState(writer.value,&mode,nullptr,nullptr)
        && WriteFile(writer.value,bytes.data(),static_cast<DWORD>(bytes.size()),&written,nullptr)
        && written==bytes.size() && approved.still_current() && current(cap,check,lease);
}

std::optional<ReceivedDisposableStartup> receive_disposable_held_startup_once(
    Handle reader,HANDLE issuer,std::uint64_t cap) noexcept {
    if (!reader || !issuer || GetFileType(reader.value)!=FILE_TYPE_PIPE) return {};
    const auto initial=GetTickCount64();
    if (!cap || cap<=initial || cap-initial>3000) return {};
    std::array<unsigned char,frame_bytes> bytes{};
    std::size_t offset{};
    while(GetTickCount64()<cap && WaitForSingleObject(issuer,0)==WAIT_TIMEOUT) {
        DWORD pending{};
        if(!PeekNamedPipe(reader.value,nullptr,0,nullptr,&pending,nullptr)) {
            if (GetLastError()!=ERROR_BROKEN_PIPE || offset!=bytes.size()) return {};
            if (!std::equal(stage_magic.begin(),stage_magic.end(),bytes.begin()+disposable_ingress::size)) return {};
            ReceivedDisposableStartup result{};
            std::copy_n(bytes.begin(),result.scope.size(),result.scope.begin());
            const auto self=GetCurrentProcess();
            const std::span<const unsigned char> view(bytes);
            for(std::size_t i=0;i<entries;++i) {
                const auto encoded=disposable_ingress::le<std::uint64_t>(view.subspan(descriptor_offset+8*i,8));
                const auto raw=reinterpret_cast<HANDLE>(static_cast<UINT_PTR>(encoded));
                if(!encoded || reinterpret_cast<INT_PTR>(raw)<0 || GetFileType(raw)!=FILE_TYPE_DISK
                    || !DuplicateHandle(self,raw,self,&result.stage.roles[i].value,stage_access(i),FALSE,0)) return {};
            }
            if (GetTickCount64()>=cap || WaitForSingleObject(issuer,0)!=WAIT_TIMEOUT) return {};
            return result;
        }
        if (pending>bytes.size()-offset) return {};
        if (!pending) { Sleep(3); continue; }
        DWORD got{};
        if(!ReadFile(reader.value,bytes.data()+offset,pending,&got,nullptr) || !got || got>pending) return {};
        offset+=got;
    }
    return {};
}

namespace disposable_desktop {
namespace {
using Shipment=std::array<unsigned char,Frame{}.size()+8>;

std::optional<std::uint64_t> logon(HANDLE process) noexcept {
    Handle token;
    TOKEN_STATISTICS stats{};
    DWORD got{};
    if (!OpenProcessToken(process,TOKEN_QUERY,&token.value)
        || !GetTokenInformation(token.value,TokenStatistics,&stats,sizeof(stats),&got) || got!=sizeof(stats))
        return {};
    return (std::uint64_t{static_cast<DWORD>(stats.AuthenticationId.HighPart)}<<32)|stats.AuthenticationId.LowPart;
}

bool exact_pair(HANDLE parent,HANDLE child,HANDLE job,const HeldInstallation& parent_image,
    const HeldInstallation& child_image,const OfferScope& scope,bool parked) noexcept {
    const auto expected_child=parked?child_image.corroborate_parked(child,Role::desktop,scope.child.session)
        :child_image.corroborate_inherited(child,Role::desktop,scope.child.session);
    const auto& slot=scope.purpose==Purpose::predecessor?scope.binding.previous:scope.binding.candidate;
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION counters{};
    BOOL inside=FALSE,parent_inside=TRUE;
    return GetTickCount64()<scope.effective && expected_child==scope.child
        && parent_image.corroborate_inherited(parent,Role::launcher,scope.parent.session)==scope.parent
        && same_id(parent_image.held_directory(),scope.binding.previous) && same_id(child_image.held_directory(),slot)
        && logon(parent)==scope.logon && logon(child)==scope.logon
        && IsProcessInJob(parent,job,&parent_inside) && !parent_inside && IsProcessInJob(child,job,&inside) && inside
        && QueryInformationJobObject(job,JobObjectExtendedLimitInformation,&policy,sizeof(policy),nullptr)
        && policy.BasicLimitInformation.LimitFlags==(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_ACTIVE_PROCESS)
        && policy.BasicLimitInformation.ActiveProcessLimit==1
        && QueryInformationJobObject(job,JobObjectBasicAccountingInformation,&counters,sizeof(counters),nullptr)
        && counters.TotalProcesses==1 && counters.ActiveProcesses==1 && GetTickCount64()<scope.effective;
}

bool binding_equal(const DisposableWriterBinding& left,const DisposableWriterBinding& right) noexcept {
    const auto same=[](const FILE_ID_INFO& a,const FILE_ID_INFO& b) noexcept {
        return a.VolumeSerialNumber==b.VolumeSerialNumber &&
            std::equal(std::begin(a.FileId.Identifier),std::end(a.FileId.Identifier),std::begin(b.FileId.Identifier));
    };
    return left.plan==right.plan && same(left.scratch_root,right.scratch_root) && same(left.previous,right.previous)
        && same(left.candidate,right.candidate) && same(left.profile_record,right.profile_record)
        && same(left.installed_root,right.installed_root) && same(left.installed_profile_record,right.installed_profile_record);
}

bool parent_pipe(HANDLE h,DWORD parent) noexcept {
    ULONG actual{};
    return h && GetFileType(h)==FILE_TYPE_PIPE && GetNamedPipeServerProcessId(h,&actual) && actual==parent;
}
}

bool send_writer_offer_once(Handle pipe,Handle& writer,HANDLE issuer,ChildIdentity issued_by,HANDLE parent,HANDLE parked,HANDLE job,
    const HeldInstallation& parent_image,const HeldInstallation& child_image,
    const ApprovedDisposableCapsule& approved,const OfferScope& scope,EnrollmentCurrent check,void* lease) noexcept {
    const auto expected=encode_offer(scope);
    const auto& marker=approved.scope();
    const auto& ids=approved.binding();
    if (!expected || !approved.still_current() || !current(scope.effective,check,lease) || !issuer || issued_by.pid!=GetCurrentProcessId() || issued_by.pid==scope.parent.pid
        || issued_by.pid==scope.child.pid || GetProcessId(issuer)!=issued_by.pid || logon(issuer)!=scope.logon
        || scope.parent!=ChildIdentity{marker.pid,marker.session,marker.creation}
        || scope.grant!=approved.signed_material_digests()[0] || scope.bundle!=approved.signed_material_digests()[1]
        || scope.original!=approved.original_cutoff() || scope.effective>approved.effective_cutoff()
        || !binding_equal(scope.binding,ids)
        || !same_id(parent_image.held_directory(),ids.previous)
        || !same_id(child_image.held_directory(),scope.purpose==Purpose::predecessor?ids.previous:ids.candidate)
        || HeldInstallation::digest_held_regular(parent_image.image(Role::launcher))!=approved.launcher_digest()
        || !parent_pipe(pipe.value,issued_by.pid) || !same_id(writer.value,scope.writer)
        || !exact_pair(parent,parked,job,parent_image,child_image,scope,true)) return false;

    // The only receiver is the retained process created suspended by
    // Enrollment. The source has no authority to reopen a writer path.
    Shipment record{};
    std::copy(expected->begin(),expected->end(),record.begin());
    HANDLE alias{};
    if (!current(scope.effective,check,lease) ||
        !DuplicateHandle(GetCurrentProcess(),writer.value,parked,&alias,FILE_READ_ATTRIBUTES|SYNCHRONIZE,FALSE,0))
        return false;
    const auto value=static_cast<std::uint64_t>(reinterpret_cast<UINT_PTR>(alias));
    for(unsigned i=0;i<8;++i) record[expected->size()+i]=static_cast<unsigned char>(value>>(i*8));
    DWORD mode=PIPE_NOWAIT,sent{};
    if (!approved.still_current() || !current(scope.effective,check,lease)
        || !exact_pair(parent,parked,job,parent_image,child_image,scope,true)
        || !SetNamedPipeHandleState(pipe.value,&mode,nullptr,nullptr)
        || !WriteFile(pipe.value,record.data(),static_cast<DWORD>(record.size()),&sent,nullptr)
        || sent!=record.size()) return false;
    writer={};
    return approved.still_current() && current(scope.effective,check,lease)
        && exact_pair(parent,parked,job,parent_image,child_image,scope,true);
}

std::optional<Handle> receive_writer_offer_once(Handle pipe,HANDLE issuer,ChildIdentity issued_by,
    const HeldInstallation& issuer_tools,HANDLE verifier,HANDLE parent,HANDLE self,HANDLE job,
    const HeldInstallation& parent_image,const HeldInstallation& child_image,const OfferScope& scope) noexcept {
    const auto expected=encode_offer(scope);
    const auto issuer_current=[&]() noexcept {
        return issued_by.pid!=scope.parent.pid && issued_by.pid!=scope.child.pid
            && issued_by.session==scope.child.session && logon(issuer)==scope.logon
            && issuer_tools.corroborate_inherited(issuer,Role::launcher,issued_by.session)==issued_by
            && measured_disposable_first_images(issuer_tools,verifier) && GetTickCount64()<scope.effective;
    };
    if(!expected || GetCurrentProcessId()!=scope.child.pid || !issuer_current() || !parent_pipe(pipe.value,issued_by.pid)
        || !exact_pair(parent,self,job,parent_image,child_image,scope,false)) return {};
    Shipment record{};
    std::size_t offset{};
    while (GetTickCount64()<scope.effective && WaitForSingleObject(parent,0)==WAIT_TIMEOUT
        && WaitForSingleObject(issuer,0)==WAIT_TIMEOUT) {
        DWORD pending{};
        if (!PeekNamedPipe(pipe.value,nullptr,0,nullptr,&pending,nullptr)) {
            if(GetLastError()!=ERROR_BROKEN_PIPE || offset!=record.size() ||
                !std::equal(expected->begin(),expected->end(),record.begin())) return {};
            const auto value=disposable_ingress::le<std::uint64_t>(std::span(record).last(8));
            const auto handle=reinterpret_cast<HANDLE>(static_cast<UINT_PTR>(value));
            DWORD flags{};
            if(!value || reinterpret_cast<INT_PTR>(handle)<0 || !GetHandleInformation(handle,&flags)
                || (flags&HANDLE_FLAG_INHERIT) || !same_id(handle,scope.writer) || !issuer_current()
                || !exact_pair(parent,self,job,parent_image,child_image,scope,false)) return {};
            // This alias was created by the held independently pinned issuer and
            // only claimed after strict record+EOF and native identity.
            return Handle{handle};
        }
        if (pending>record.size()-offset) return {};
        if (!pending) { Sleep(3); continue; }
        DWORD read{};
        if (!ReadFile(pipe.value,record.data()+offset,pending,&read,nullptr) || !read || read>pending) return {};
        offset+=read;
    }
    return {};
}
}
}
