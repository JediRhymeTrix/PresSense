#include "update_exact_alpha_reader_windows.hpp"
#include <algorithm>
#include <utility>

extern "C" bool ps_update_verifier_create(const wchar_t*,const wchar_t*,wchar_t,unsigned,HANDLE,HANDLE,
    bool(*)(void*),void*,HANDLE*,HANDLE*,HANDLE*,HANDLE*,HANDLE*) noexcept;

namespace pressense::bootstrap {
std::optional<AlphaVerifierRun> AlphaVerifierRun::park(const wchar_t* image,const wchar_t* cwd,
    wchar_t volume,HANDLE owner,HANDLE verifier,EnrollmentCurrent check,void* ctx) noexcept {
    AlphaVerifierRun out;
    if(!ps_update_verifier_create(image,cwd,volume,4,owner,verifier,check,ctx,
        &out.process.value,&out.thread_.value,&out.job.value,&out.input_.value,&out.output.value)) return {};
    out.scoped_role_=4;
    return out;
}
bool AlphaVerifierRun::resume_once() noexcept {
    return !std::exchange(resumed_,true) && thread_ && ResumeThread(thread_.value)==1;
}
bool AlphaVerifierRun::submit_initial_once(std::span<const unsigned char> raw,
    std::uint64_t cutoff,EnrollmentCurrent check,void* original) noexcept {
    const auto live=[&]() noexcept {
        return cutoff&&check&&original&&GetTickCount64()<cutoff&&check(original)&&GetTickCount64()<cutoff;
    };
    // Equal to the protected Go FIRST input ceiling, not an unbounded writer.
    if(std::exchange(exchanged_,true)||scoped_role_!=4||resumed_||!input_||!output||!process||!job||
        raw.empty()||raw.size()>7u*256u*1024u||!live())return false;
    DWORD mode=PIPE_NOWAIT;
    if(!SetNamedPipeHandleState(input_.value,&mode,nullptr,nullptr)||!live()||!resume_once())return false;
    while(!raw.empty()){
        if(!live()||WaitForSingleObject(process.value,0)!=WAIT_TIMEOUT)return false;
        const auto amount=static_cast<DWORD>((std::min)(raw.size(),std::size_t{4096}));
        DWORD done{};
        if(!WriteFile(input_.value,raw.data(),amount,&done,nullptr)&&GetLastError()!=ERROR_NO_DATA)return false;
        if(done>amount)return false;
        if(!done){Sleep(1);continue;}
        raw=raw.subspan(done);
    }
    close_input();
    return live();
}

namespace {
bool same_file(HANDLE a,HANDLE b) noexcept {
    FILE_ID_INFO x{},y{};
    FILE_ATTRIBUTE_TAG_INFO tag{};
    return GetFileInformationByHandleEx(a,FileAttributeTagInfo,&tag,sizeof(tag)) &&
        !(tag.FileAttributes & (FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_REPARSE_POINT)) &&
        GetFileInformationByHandleEx(a,FileIdInfo,&x,sizeof(x)) &&
        GetFileInformationByHandleEx(b,FileIdInfo,&y,sizeof(y)) &&
        x.VolumeSerialNumber==y.VolumeSerialNumber &&
        std::equal(std::begin(x.FileId.Identifier),std::end(x.FileId.Identifier),std::begin(y.FileId.Identifier));
}
bool mapped_image(HANDLE process,HANDLE image,bool exact_case=false) noexcept {
    std::array<wchar_t,32768> mapped{}, name{};
    auto count=static_cast<DWORD>(mapped.size());
    const auto n=GetFinalPathNameByHandleW(image,name.data(),static_cast<DWORD>(name.size()),VOLUME_NAME_NT);
    return n && n<name.size() && QueryFullProcessImageNameW(process,PROCESS_NAME_NATIVE,mapped.data(),&count) &&
        n==count && CompareStringOrdinal(name.data(),static_cast<int>(n),mapped.data(),static_cast<int>(count),exact_case ? FALSE : TRUE)==CSTR_EQUAL;
}
bool exact_process(HANDLE h,const ChildIdentity& id) noexcept {
    FILETIME birth{},exit{},kernel{},user{};
    DWORD session{};
    return WaitForSingleObject(h,0)==WAIT_TIMEOUT && GetProcessId(h)==id.pid && id.pid &&
        ProcessIdToSessionId(id.pid,&session) && session==id.session &&
        GetProcessTimes(h,&birth,&exit,&kernel,&user) &&
        ((static_cast<std::uint64_t>(birth.dwHighDateTime)<<32)|birth.dwLowDateTime)==id.creation;
}
bool exact_accounting(HANDLE job,DWORD active) noexcept {
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION a{};
    return QueryInformationJobObject(job,JobObjectBasicAccountingInformation,&a,sizeof(a),nullptr) &&
        a.ActiveProcesses==active && a.TotalProcesses==1;
}
}
std::optional<AlphaVerifierRun> AlphaVerifierRun::park_disposable(const wchar_t* image,const wchar_t* cwd,
    wchar_t volume,HANDLE owner,HANDLE verifier,EnrollmentCurrent check,void* ctx) noexcept {
    AlphaVerifierRun out;
    if(!ps_update_verifier_create(image,cwd,volume,6,owner,verifier,check,ctx,
        &out.process.value,&out.thread_.value,&out.job.value,&out.input_.value,&out.output.value)) return {};
    out.scoped_role_=6;
    return out;
}

std::optional<AlphaVerifierRun> AlphaVerifierRun::park_predecessor(const wchar_t* image,const wchar_t* cwd,
    wchar_t volume,HANDLE owner,HANDLE verifier,EnrollmentCurrent check,void* ctx) noexcept {
#if !defined(PRESSENSE_NATIVE_PREDECESSOR_COMMITMENT_ROLE7)
    (void)image;(void)cwd;(void)volume;(void)owner;(void)verifier;(void)check;(void)ctx;
    return {};
#else
    AlphaVerifierRun out;
    if(!ps_update_verifier_create(image,cwd,volume,7,owner,verifier,check,ctx,
        &out.process.value,&out.thread_.value,&out.job.value,&out.input_.value,&out.output.value)) return {};
    out.scoped_role_=7;
    return out;
#endif
}
std::optional<AlphaVerifierRun> AlphaVerifierRun::park_predecessor_setup(const wchar_t* image,const wchar_t* cwd,
    wchar_t volume,HANDLE owner,HANDLE verifier,EnrollmentCurrent check,void* ctx) noexcept {
#if !defined(PRESSENSE_NATIVE_PREDECESSOR_SETUP_ROLE8)
    (void)image;(void)cwd;(void)volume;(void)owner;(void)verifier;(void)check;(void)ctx;
    return {};
#else
    AlphaVerifierRun out;
    if(!ps_update_verifier_create(image,cwd,volume,8,owner,verifier,check,ctx,
        &out.process.value,&out.thread_.value,&out.job.value,&out.input_.value,&out.output.value)) return {};
    out.scoped_role_=8;
    return out;
#endif
}
std::optional<std::string> AlphaVerifierRun::exchange_predecessor_setup(std::span<const unsigned char> input,HANDLE image,
    HANDLE issuer,ChildIdentity exact_issuer,std::uint64_t cutoff,EnrollmentCurrent check,void* context) noexcept {
    return exchange_supervised(8,input,image,issuer,exact_issuer,cutoff,check,context);
}
std::optional<std::string> AlphaVerifierRun::exchange_disposable(std::span<const unsigned char> input,HANDLE image,
    HANDLE issuer,ChildIdentity exact_issuer,std::uint64_t cutoff,EnrollmentCurrent check,void* context) noexcept {
    return exchange_supervised(6,input,image,issuer,exact_issuer,cutoff,check,context);
}
std::optional<std::string> AlphaVerifierRun::exchange_predecessor(std::span<const unsigned char> input,HANDLE image,
    HANDLE issuer,ChildIdentity exact_issuer,std::uint64_t cutoff,EnrollmentCurrent check,void* context) noexcept {
    return exchange_supervised(7,input,image,issuer,exact_issuer,cutoff,check,context);
}
std::optional<std::string> AlphaVerifierRun::exchange_disposable_v2(std::span<const unsigned char> input,HANDLE image,
    HANDLE issuer,ChildIdentity exact_issuer,std::uint64_t cutoff,EnrollmentCurrent check,void* context) noexcept {
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_LOCAL_COMMITMENT)
    return exchange_supervised(9,input,image,issuer,exact_issuer,cutoff,check,context);
#else
    (void)input;(void)image;(void)issuer;(void)exact_issuer;(void)cutoff;(void)check;(void)context;return {};
#endif
}
std::optional<std::string> AlphaVerifierRun::exchange_supervised(unsigned role,std::span<const unsigned char> input,
    HANDLE image,HANDLE issuer,ChildIdentity exact_issuer,std::uint64_t cutoff,EnrollmentCurrent check,void* context) noexcept {
    // The scope caller keeps actual issuer, role image and its exclusions held.
    // No input string selects the executable or its command role.
    const auto live=[&]() noexcept {
        return cutoff && check && context && GetTickCount64()<cutoff && check(context)
            && exact_process(issuer,exact_issuer) && GetTickCount64()<cutoff;
    };
    if(std::exchange(exchanged_,true) || scoped_role_!=role || resumed_ || !input_ || !output || !process || !job
        || input.empty() || input.size()>(role==9?288u:256u)*1024u || !live() || !mapped_image(process.value,image,true)
        || GetFileType(input_.value)!=FILE_TYPE_PIPE || GetFileType(output.value)!=FILE_TYPE_PIPE) return {};
    if (role==7 || role==8 || role==9) {
        ULONG input_parent{},output_parent{};
        // Both ends are the private anonymous pipes created by this native
        // controller. The Go role checks the same peer from its child end.
        if (!GetNamedPipeServerProcessId(input_.value,&input_parent)
            || !GetNamedPipeServerProcessId(output.value,&output_parent)
            || input_parent!=GetCurrentProcessId() || output_parent!=input_parent) return {};
    }
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limit{};
    BOOL member{};
    constexpr DWORD flags=JOB_OBJECT_LIMIT_ACTIVE_PROCESS|JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if(!QueryInformationJobObject(job.value,JobObjectExtendedLimitInformation,&limit,sizeof(limit),nullptr)
        || limit.BasicLimitInformation.LimitFlags!=flags || limit.BasicLimitInformation.ActiveProcessLimit!=1
        || !IsProcessInJob(process.value,job.value,&member) || !member || !exact_accounting(job.value,1)) return {};
    DWORD mode=PIPE_NOWAIT;
    if(!SetNamedPipeHandleState(input_.value,&mode,nullptr,nullptr) || !live() || !resume_once()) return {};
    while(!input.empty()) {
        if(!live()) return {};
        DWORD done{};
        const auto amount=static_cast<DWORD>((std::min)(input.size(),std::size_t{4096}));
        if(!WriteFile(input_.value,input.data(),amount,&done,nullptr) && GetLastError()!=ERROR_NO_DATA) return {};
        if(done>amount) return {};
        if(!done) { Sleep(1); continue; }
        input=input.subspan(done);
    }
    close_input();
    std::array<char,4096> out{};
    std::size_t written{};
    bool eof=false;
    while(live()) {
        DWORD bytes{};
        if(!PeekNamedPipe(output.value,nullptr,0,nullptr,&bytes,nullptr)) {
            if(GetLastError()!=ERROR_BROKEN_PIPE) return {};
            eof=true;
            break;
        }
        if(bytes>out.size()-written) return {};
        if(!bytes) { Sleep(1); continue; }
        DWORD got{};
        if(!ReadFile(output.value,out.data()+written,bytes,&got,nullptr) || !got || got>bytes) return {};
        written+=got;
    }
    while(eof && live() &&
        (WaitForSingleObject(process.value,0)==WAIT_TIMEOUT || !exact_accounting(job.value,0))) Sleep(1);
    DWORD exit{};
    if(!eof || !written || !live() || WaitForSingleObject(process.value,0)!=WAIT_OBJECT_0
        || !GetExitCodeProcess(process.value,&exit) || exit || !exact_accounting(job.value,0)) return {};
    try { return std::string(out.data(),written); } catch(...) { return {}; }
}

ExactSupervisedAlphaReader::ExactSupervisedAlphaReader(Handle&& image,ChildIdentity issuer,
    AlphaVerifierRun&& run,AlphaVerifiedDecoder& decoder) noexcept :
    image_(std::move(image)),issuer_(issuer),run_(std::move(run)),decoder_(decoder) {}

std::optional<VerifiedIssuerProfile> ExactSupervisedAlphaReader::verify(HANDLE issuer,HANDLE supplied,
    const Digest& challenge,std::uint64_t cutoff) noexcept {
    if (std::exchange(used_,true) || !cutoff || GetTickCount64()>=cutoff ||
        !image_ || !run_.resumed_ || run_.input_ || !run_.process || !run_.job || !run_.output || !exact_process(issuer,issuer_) ||
        !same_file(image_.value,supplied) || !mapped_image(run_.process.value,image_.value) ||
        GetFileType(run_.output.value)!=FILE_TYPE_PIPE) return {};
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limit{};
    if (!QueryInformationJobObject(run_.job.value,JobObjectExtendedLimitInformation,&limit,sizeof(limit),nullptr) ||
        (limit.BasicLimitInformation.LimitFlags & (JOB_OBJECT_LIMIT_ACTIVE_PROCESS|JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)) !=
            (JOB_OBJECT_LIMIT_ACTIVE_PROCESS|JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) ||
        limit.BasicLimitInformation.ActiveProcessLimit!=1) return {};
    BOOL member{};
    if (!IsProcessInJob(run_.process.value,run_.job.value,&member) || !member ||
        !exact_accounting(run_.job.value,1) || GetTickCount64()>=cutoff) return {};
    std::array<unsigned char,4097> buffer{};
    size_t total{};
    bool eof=false;
    while(GetTickCount64()<cutoff) {
        DWORD ready{};
        if (!PeekNamedPipe(run_.output.value,nullptr,0,nullptr,&ready,nullptr)) {
            if (GetLastError()!=ERROR_BROKEN_PIPE) return {};
            eof=true;
            break;
        }
        if (ready) {
            DWORD got{};
            const auto request=(std::min)(ready,static_cast<DWORD>(buffer.size()-total));
            if (!request || !ReadFile(run_.output.value,buffer.data()+total,request,&got,nullptr) || !got) return {};
            total+=got;
            if (total>4096) return {};
        } else {
            Sleep(1);
        }
    }
    while(eof && GetTickCount64()<cutoff &&
        (WaitForSingleObject(run_.process.value,0)==WAIT_TIMEOUT || !exact_accounting(run_.job.value,0))) Sleep(1);
    DWORD exit{};
    if (!eof || !total || GetTickCount64()>=cutoff || WaitForSingleObject(run_.process.value,0)!=WAIT_OBJECT_0 ||
        !GetExitCodeProcess(run_.process.value,&exit) || exit || !exact_accounting(run_.job.value,0) ||
        !exact_process(issuer,issuer_)) return {};
    auto proof=decoder_.decode_verified({buffer.data(),total},challenge);
    if (!proof || proof->consent_nonce!=challenge || GetTickCount64()>=cutoff || !exact_process(issuer,issuer_)) return {};
    return proof;
}
}
