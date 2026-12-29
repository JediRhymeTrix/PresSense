#include "update_stock_psi1_writer_windows.hpp"
#include "update_stock_cross_token_windows.hpp"
#include "update_stock_psi1_record_wire_windows.hpp"
#include "update_stock_psi1_prepared_record_windows.hpp"
#include "update_owner_enable_windows.hpp"
#include <atomic>
#include <cstring>
#include <algorithm>
#include <winternl.h>

extern "C" bool ps_update_verifier_plain_fixed_ntfs(HANDLE,wchar_t) noexcept;

namespace pressense::bootstrap {
namespace {
bool admin_actual() noexcept {
    Handle impersonation,token;
    if(OpenThreadToken(GetCurrentThread(),TOKEN_QUERY,TRUE,&impersonation.value)||GetLastError()!=ERROR_NO_TOKEN||
        !OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&token.value))return false;
    alignas(DWORD) std::array<unsigned char,SECURITY_MAX_SID_SIZE> system{},admin{};
    DWORD size=static_cast<DWORD>(system.size());
    BOOL member{};
    if(!CreateWellKnownSid(WinLocalSystemSid,nullptr,system.data(),&size))return false;
    alignas(TOKEN_USER) std::array<unsigned char,sizeof(TOKEN_USER)+SECURITY_MAX_SID_SIZE> user{};
    DWORD user_length{};
    if(!GetTokenInformation(token.value,TokenUser,user.data(),static_cast<DWORD>(user.size()),&user_length)
        ||user_length<sizeof(TOKEN_USER))return false;
    const auto sid=reinterpret_cast<const TOKEN_USER*>(user.data())->User.Sid;
    if(sid&&IsValidSid(sid)&&EqualSid(sid,system.data()))return true;
    alignas(TOKEN_MANDATORY_LABEL) std::array<unsigned char,128> label{};
    DWORD label_size{};
    if(!GetTokenInformation(token.value,TokenIntegrityLevel,label.data(),static_cast<DWORD>(label.size()),&label_size)
        ||label_size<sizeof(TOKEN_MANDATORY_LABEL))return false;
    const auto il=reinterpret_cast<const TOKEN_MANDATORY_LABEL*>(label.data())->Label.Sid;
    SID_IDENTIFIER_AUTHORITY mandatory=SECURITY_MANDATORY_LABEL_AUTHORITY;
    if(!il||!IsValidSid(il)||*GetSidSubAuthorityCount(il)!=1||
        *GetSidSubAuthority(il,0)!=SECURITY_MANDATORY_HIGH_RID||
        std::memcmp(GetSidIdentifierAuthority(il),&mandatory,sizeof(mandatory))!=0)return false;
    TOKEN_ELEVATION elevation{};
    DWORD got{};
    size=static_cast<DWORD>(admin.size());
    return GetTokenInformation(token.value,TokenElevation,&elevation,sizeof(elevation),&got)
        && got==sizeof(elevation)&&elevation.TokenIsElevated
        && CreateWellKnownSid(WinBuiltinAdministratorsSid,nullptr,admin.data(),&size)
        && CheckTokenMembership(nullptr,admin.data(),&member)&&member;
}
bool same_file_id(HANDLE file,const FILE_ID_INFO& expected) noexcept {
    FILE_ID_INFO actual{};
    return expected.VolumeSerialNumber
        &&std::any_of(std::begin(expected.FileId.Identifier),std::end(expected.FileId.Identifier),[](auto v){return v!=0;})
        &&GetFileInformationByHandleEx(file,FileIdInfo,&actual,sizeof(actual))
        &&actual.VolumeSerialNumber==expected.VolumeSerialNumber
        &&std::memcmp(actual.FileId.Identifier,expected.FileId.Identifier,sizeof(actual.FileId.Identifier))==0;
}
bool stable_ntfs_leaf(HANDLE file,bool empty) noexcept {
    FILE_STANDARD_INFO st{};
    FILE_ATTRIBUTE_TAG_INFO attrs{};
    std::array<wchar_t,32768> path{};
    const auto n=GetFinalPathNameByHandleW(file,path.data(),static_cast<DWORD>(path.size()),FILE_NAME_NORMALIZED|VOLUME_NAME_DOS);
    return n>6&&n<path.size()&&path[0]==wchar_t{0x5c}&&path[1]==wchar_t{0x5c}&&path[2]==L'?'&&path[3]==wchar_t{0x5c}
        &&path[4]>=L'A'&&path[4]<=L'Z'&&path[5]==L':'&&ps_update_verifier_plain_fixed_ntfs(file,path[4])
        &&GetFileType(file)==FILE_TYPE_DISK
        &&GetFileInformationByHandleEx(file,FileAttributeTagInfo,&attrs,sizeof(attrs))
        &&!(attrs.FileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)
        &&GetFileInformationByHandleEx(file,FileStandardInfo,&st,sizeof(st))&&!st.Directory&&!st.DeletePending
        &&st.NumberOfLinks==1&&(!empty||st.EndOfFile.QuadPart==0);
}
bool bound_protected_parent(const HeldReviewedStockNamespace& name,HANDLE file,std::wstring* leaf=nullptr) noexcept {
    const auto dir=name.directory.value;
    FILE_ATTRIBUTE_TAG_INFO attrs{};
    FILE_STANDARD_INFO st{};
    FILE_ID_INFO record{};
    if(!name.directory||GetFileType(dir)!=FILE_TYPE_DISK||!same_file_id(dir,name.directory_id)
        ||!GetFileInformationByHandleEx(dir,FileAttributeTagInfo,&attrs,sizeof(attrs))
        ||(attrs.FileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)
        ||!GetFileInformationByHandleEx(dir,FileStandardInfo,&st,sizeof(st))||!st.Directory||st.DeletePending
        ||!GetFileInformationByHandleEx(file,FileIdInfo,&record,sizeof(record))
        ||record.VolumeSerialNumber!=name.directory_id.VolumeSerialNumber||!stock_admin_protected_record(dir))
        return false;
    try {
        const auto final_path=[](HANDLE item) {
            std::wstring path(32768,wchar_t{});
            const auto n=GetFinalPathNameByHandleW(item,path.data(),static_cast<DWORD>(path.size()),
                VOLUME_NAME_GUID|FILE_NAME_NORMALIZED);
            if(!n||n>=path.size())return std::wstring{};
            path.resize(n);
            return path;
        };
        const auto parent=final_path(dir);
        const auto child=final_path(file);
        const auto split=child.find_last_of(wchar_t{0x5c});
        if(parent.empty()||split!=parent.size()
            ||CompareStringOrdinal(parent.data(),static_cast<int>(parent.size()),child.data(),
                static_cast<int>(split),TRUE)!=CSTR_EQUAL||!same_file_id(dir,name.directory_id))return false;
        const auto name_only=child.substr(split+1);
        if(name_only.empty()||name_only==L"."||name_only==L".."||name_only.size()>255||
            name_only.back()==L'.'||name_only.back()==L' '||
            std::any_of(name_only.begin(),name_only.end(),[](wchar_t c){
                return c<32||c==wchar_t{0x5c}||c==L'/'||c==L':'||c==L'*'||c==L'?';
            }))return false;
        if(leaf)*leaf=name_only;
        return true;
    }catch(...){return false;}
}
std::int64_t utc() noexcept {
    FILETIME time{};
    GetSystemTimePreciseAsFileTime(&time);
    ULARGE_INTEGER x{};
    x.LowPart=time.dwLowDateTime;x.HighPart=time.dwHighDateTime;
    constexpr auto offset=116444736000000000ULL;
    return x.QuadPart>offset?static_cast<std::int64_t>((x.QuadPart-offset)/10000000ULL):0;
}
}
std::optional<PublishedStockPsi1> write_reviewed_stock_psi1_once(ProtectedStockOriginInput&& candidate,
    HANDLE exact_issuer,HANDLE exact_original_job,ReviewedStockRecordAward& award) noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set()||!admin_actual())return {};
    try {
        auto x=std::move(candidate);
        const auto now=GetTickCount64(), cutoff=x.approved.subject.release.original_cutoff;
        const auto authenticated=[&](HANDLE actual_record) noexcept {
            const auto tick=GetTickCount64();
            const auto wall=utc();
            return tick>=now&&tick<cutoff&&cutoff-tick<=5000&&wall>=x.issued&&wall<x.expires
                &&wall<x.approved.expires_at&&x.current&&x.original&&x.current(x.original.get())
                &&WaitForSingleObject(x.original_cancel.value,0)==WAIT_TIMEOUT
                &&award.current_exact(x,actual_record,exact_issuer,exact_original_job)
                &&GetTickCount64()<cutoff;
        };
        const auto& profile=x.approved;
        const auto& release=profile.subject.release;
        BOOL belongs{};
        auto parent=award.take_reviewed_record_namespace();
        std::wstring exact_leaf;
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION job{};
        if(!parent||!x.record||!x.issuer_tools||!x.issuer_image||!x.verifier_image||!x.issuer_process||!x.original_cancel
            ||x.issued<=0||x.issued>=x.expires||x.expires>profile.expires_at||profile.signed_at<=0
            ||profile.signed_at>x.issued||x.reviewed_record!=Digest{}||x.issuer_digest==Digest{}||x.verifier_digest==Digest{}
            ||x.issuer_digest==x.verifier_digest||x.immutable_index==Digest{}||x.immutable_first_archive==Digest{}
            ||x.immutable_first_archive==release.artifact||!x.first_archive_asset_id||!x.issuer.pid||!x.issuer.session
            ||!x.issuer.creation||profile.statement_digest==Digest{}||profile.consent_nonce==Digest{}
            ||profile.issuer_workflow==std::array<unsigned char,20>{}||profile.core_inventory_digest!=release.catalog
            ||release.channel!=2||release.flavor!=1||!managed_install_scope_shape(release)||!profile.subject.enrollment.generation
            ||!authenticated(x.record.value)||!same_enable_object(exact_issuer,x.issuer_process.value)
            ||!IsProcessInJob(exact_issuer,exact_original_job,&belongs)||!belongs
            ||!QueryInformationJobObject(exact_original_job,JobObjectExtendedLimitInformation,&job,sizeof(job),nullptr)
            ||job.BasicLimitInformation.LimitFlags!=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            ||!corroborate_approved_cross_token_process(exact_issuer,*x.issuer_tools,x.issuer,true)
            ||!same_file_id(x.issuer_image.value,x.issuer_file)||!same_file_id(x.verifier_image.value,x.verifier_file)
            ||!same_file_id(x.issuer_tools->image(Role::launcher),x.issuer_file)
            ||x.issuer_tools->pinned_inventory()[static_cast<unsigned>(Role::launcher)]!=x.issuer_digest
            ||HeldInstallation::digest_held_regular(x.verifier_image.value)!=x.verifier_digest
            ||!stable_ntfs_leaf(x.record.value,true)||!same_file_id(x.record.value,x.record_id)
            ||!bound_protected_parent(*parent,x.record.value,&exact_leaf)||exact_leaf!=stock_first_psi1_leaf
            ||!stock_admin_protected_record(x.record.value)
            ||!authenticated(x.record.value))return {};
        const auto bytes=encode_stock_origin_psi1(x);
        LARGE_INTEGER zero{};
        DWORD count{};
        if(bytes.empty()||bytes.size()>4096||!SetFilePointerEx(x.record.value,zero,nullptr,FILE_BEGIN)
            ||!WriteFile(x.record.value,bytes.data(),static_cast<DWORD>(bytes.size()),&count,nullptr)
            ||count!=bytes.size()||!FlushFileBuffers(x.record.value)||!authenticated(x.record.value))return {};
        const auto writer_digest=HeldInstallation::digest_held_regular(x.record.value);
        if(!writer_digest||!authenticated(x.record.value))return {};
        // Only a fresh open of this particular name link enforces denial of
        // delete sharing for pathname access too. A duplicate of the old
        // writer or an open-by-ID does not establish that same invariant.
        x.record={};
        if(!x.current(x.original.get())||GetTickCount64()>=cutoff
            ||WaitForSingleObject(x.original_cancel.value,0)!=WAIT_TIMEOUT)return {};
        auto read=stock_psi1_detail::open_readonly_leaf(parent->directory.value);
        if(!read||!stable_ntfs_leaf(read.value,false)||!same_file_id(read.value,x.record_id)
            ||!bound_protected_parent(*parent,read.value)||!stock_admin_protected_record(read.value)
            ||!authenticated(read.value))return {};
        LARGE_INTEGER size{};
        std::vector<unsigned char> exact(bytes.size());
        if(!GetFileSizeEx(read.value,&size)||size.QuadPart!=static_cast<LONGLONG>(bytes.size())
            ||!SetFilePointerEx(read.value,zero,nullptr,FILE_BEGIN)
            ||!ReadFile(read.value,exact.data(),static_cast<DWORD>(exact.size()),&count,nullptr)
            ||count!=exact.size()||exact!=bytes)return {};
        const auto digest=HeldInstallation::digest_held_regular(read.value);
        if(!digest||digest!=writer_digest||!authenticated(read.value)
            ||!corroborate_approved_cross_token_process(exact_issuer,*x.issuer_tools,x.issuer,true))return {};
        return PublishedStockPsi1{std::move(read),x.record_id,*digest};
    }catch(...){return {};}
}
}
