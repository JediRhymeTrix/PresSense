#include "update_stock_first_origin_windows.hpp"
#include "update_stock_psi1_record_wire_windows.hpp"
#include "update_native_first_issuer_pins.hpp"
#include "update_owner_enable_windows.hpp"
#include "update_standard_interactive_windows.hpp"

#include <aclapi.h>
#include <winternl.h>
#include <algorithm>
#include <atomic>
#include <cstring>
#include <utility>
#include <vector>

namespace pressense::bootstrap {
namespace {
#ifdef PRESSENSE_STOCK_FIRST_VERIFIER_SHA256
constexpr std::string_view verifier_pin=PRESSENSE_STOCK_FIRST_VERIFIER_SHA256;
static_assert(first_issuer_pins::canonical_pin(verifier_pin));
#else
constexpr std::string_view verifier_pin;
#endif
constexpr DWORD file_read=FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE;
std::int64_t utc_now() noexcept {
    FILETIME t{};GetSystemTimePreciseAsFileTime(&t);
    const auto ticks=(static_cast<std::uint64_t>(t.dwHighDateTime)<<32)|t.dwLowDateTime;
    constexpr std::uint64_t unix_epoch=116444736000000000ull;
    return ticks>=unix_epoch?static_cast<std::int64_t>((ticks-unix_epoch)/10000000ull):0;
}
bool file_is(HANDLE file,const FILE_ID_INFO& expected) noexcept {
    FILE_ID_INFO got{};
    return file&&GetFileType(file)==FILE_TYPE_DISK&&expected.VolumeSerialNumber&&
        GetFileInformationByHandleEx(file,FileIdInfo,&got,sizeof(got))&&got.VolumeSerialNumber==expected.VolumeSerialNumber&&
        std::any_of(std::begin(expected.FileId.Identifier),std::end(expected.FileId.Identifier),[](auto c){return c!=0;})&&
        std::memcmp(got.FileId.Identifier,expected.FileId.Identifier,sizeof(got.FileId.Identifier))==0;
}
Handle hold_file(HANDLE borrowed,const FILE_ID_INFO& expected,DWORD access) noexcept {
    if(!file_is(borrowed,expected))return {};
    Handle out{ReOpenFile(borrowed,access,FILE_SHARE_READ,FILE_FLAG_OPEN_REPARSE_POINT)};
    FILE_ATTRIBUTE_TAG_INFO tags{}; FILE_STANDARD_INFO info{}; wchar_t volume[16]{};
    if(!out||!file_is(out.value,expected)||
        !GetVolumeInformationByHandleW(out.value,nullptr,0,nullptr,nullptr,nullptr,volume,static_cast<DWORD>(std::size(volume)))||
        std::wstring_view(volume)!=L"NTFS"||
        !GetFileInformationByHandleEx(out.value,FileAttributeTagInfo,&tags,sizeof(tags))||
        (tags.FileAttributes&(FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_REPARSE_POINT))||
        !GetFileInformationByHandleEx(out.value,FileStandardInfo,&info,sizeof(info))||info.DeletePending||
        info.NumberOfLinks!=1||info.EndOfFile.QuadPart<=0||info.EndOfFile.QuadPart>256ll*1024*1024)return {};
    return out;
}
Handle retain_cancel(HANDLE original) noexcept {
    using Query=NTSTATUS(NTAPI*)(HANDLE,OBJECT_INFORMATION_CLASS,PVOID,ULONG,PULONG);
    const auto module=GetModuleHandleW(L"ntdll.dll"); if(!module)return {};
    const auto symbol=GetProcAddress(module,"NtQueryObject"); Query query{};
    static_assert(sizeof(query)==sizeof(symbol)); std::memcpy(&query,&symbol,sizeof(query));
    alignas(PUBLIC_OBJECT_TYPE_INFORMATION) std::array<unsigned char,256> data{};
    if(!original||!query||query(original,ObjectTypeInformation,data.data(),static_cast<ULONG>(data.size()),nullptr)<0)return {};
    const auto& tag=reinterpret_cast<const PUBLIC_OBJECT_TYPE_INFORMATION*>(data.data())->TypeName;
    Handle held;
    const auto self=GetCurrentProcess();
    if(!tag.Buffer||tag.Length!=5*sizeof(wchar_t)||std::wstring_view(tag.Buffer,5)!=L"Event"||
        !DuplicateHandle(self,original,self,&held.value,SYNCHRONIZE,FALSE,0)||
        !same_enable_object(original,held.value)||WaitForSingleObject(held.value,0)!=WAIT_TIMEOUT)return {};
    return held;
}
bool same_profile(const VerifiedIssuerProfile& a,const VerifiedIssuerProfile& b) noexcept {
    return a.subject==b.subject&&a.issuer_workflow==b.issuer_workflow&&
        a.statement_digest==b.statement_digest&&a.core_inventory_digest==b.core_inventory_digest&&
        a.consent_nonce==b.consent_nonce&&a.signed_at==b.signed_at&&a.expires_at==b.expires_at;
}
bool exact_record(const ProtectedStockOriginInput& supplied,HANDLE owned) {
    const auto exact=encode_stock_origin_psi1(supplied);
    LARGE_INTEGER length{},zero{};
    if(!GetFileSizeEx(owned,&length)||length.QuadPart!=static_cast<LONGLONG>(exact.size())||
        !SetFilePointerEx(owned,zero,nullptr,FILE_BEGIN))return false;
    std::vector<unsigned char> raw(exact.size()); DWORD got{};
    return ReadFile(owned,raw.data(),static_cast<DWORD>(raw.size()),&got,nullptr)&&
        got==raw.size()&&exact==raw&&HeldInstallation::digest_held_regular(owned)==supplied.reviewed_record;
}
}
StockFirstOrigin::StockFirstOrigin(ProtectedStockOriginInput&& in,std::uint64_t tick,std::int64_t utc) noexcept
    :input_(std::move(in)),last_tick_(tick),last_utc_(utc){}
bool StockFirstOrigin::sample() noexcept {
    const auto tick=GetTickCount64(); const auto utc=utc_now();
    auto& in=input_;
    if(fenced_||!in.current||!in.original||!in.issuer_tools||tick<last_tick_||
        tick>=in.approved.subject.release.original_cutoff||utc<last_utc_||
        utc>=in.expires||utc>=in.approved.expires_at||
        !in.current(in.original.get())||WaitForSingleObject(in.original_cancel.value,0)!=WAIT_TIMEOUT||
        !in.issuer_tools->unchanged()||
        in.issuer_tools->corroborate_inherited(in.issuer_process.value,Role::launcher,in.issuer.session)!=in.issuer||
        !stock_admin_protected_record(in.record.value)){
        fenced_=true;return false;
    }
    const auto end_utc=utc_now();const auto end=GetTickCount64();
    if(end<tick||end>=in.approved.subject.release.original_cutoff||end_utc<utc||
        end_utc>=in.expires||end_utc>=in.approved.expires_at||
        WaitForSingleObject(in.original_cancel.value,0)!=WAIT_TIMEOUT){
        fenced_=true;return false;
    }
    last_tick_=end;last_utc_=end_utc;return true;
}
std::optional<StockFirstOrigin> StockFirstOrigin::open_once() noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set()||!first_issuer_pins::canonical_pin(verifier_pin)||!standard_interactive_token())return {};
    try{
        auto proposed=take_independent_stock_origin_once();
        if(!proposed)return {};
        auto& in=*proposed;
        const auto tick=GetTickCount64();const auto utc=utc_now();const auto& p=in.approved;
        const auto& r=p.subject.release;
        if(!in.current||!in.original||!in.issuer_tools||!in.issuer_process||!in.original_cancel||
            in.reviewed_record==Digest{}||in.issuer_digest==Digest{}||in.verifier_digest==Digest{}||
            in.issuer_digest==in.verifier_digest||in.immutable_index==Digest{}||in.immutable_first_archive==Digest{}||
            in.immutable_first_archive==r.artifact||!in.first_archive_asset_id||!in.issuer.pid||!in.issuer.session||
            !in.issuer.creation||in.issuer.pid!=GetCurrentProcessId()||p.statement_digest==Digest{}||
            p.consent_nonce==Digest{}||p.issuer_workflow==std::array<unsigned char,20>{}||
            p.core_inventory_digest!=r.catalog||r.channel!=2||r.flavor!=1||!managed_install_scope_shape(r)||
            !p.subject.enrollment.generation||!tick||r.original_cutoff<=tick||r.original_cutoff-tick>5000||
            in.issued<=0||utc<in.issued||utc>=in.expires||p.signed_at<=0||p.signed_at>utc||
            utc>=p.expires_at||in.expires>p.expires_at)return {};
        const auto self=GetCurrentProcess();
        auto cancel=retain_cancel(in.original_cancel.value);
        Handle process;
        if(!cancel||!DuplicateHandle(self,in.issuer_process.value,self,&process.value,
            PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,0))return {};
        auto row=hold_file(in.record.value,in.record_id,file_read|READ_CONTROL);
        auto issuer=hold_file(in.issuer_image.value,in.issuer_file,file_read);
        auto verifier=hold_file(in.verifier_image.value,in.verifier_file,file_read);
        if(!row||!issuer||!verifier||!stock_admin_protected_record(row.value)||
            !file_is(in.issuer_tools->image(Role::launcher),in.issuer_file)||
            HeldInstallation::digest_held_regular(issuer.value)!=in.issuer_digest||
            HeldInstallation::digest_held_regular(verifier.value)!=in.verifier_digest||
            !first_issuer_pins::exact_pin(verifier_pin,in.verifier_digest)||!exact_record(in,row.value))return {};
        in.record=std::move(row);in.issuer_image=std::move(issuer);in.verifier_image=std::move(verifier);
        in.issuer_process=std::move(process);in.original_cancel=std::move(cancel);
        StockFirstOrigin admission(std::move(in),tick,utc);
        if(!admission.sample())return {};
        return admission;
    }catch(...){return {};}
}
bool StockFirstOrigin::confirms(HANDLE actual,const HeldInstallation& tools,HANDLE verifier,
    const VerifiedIssuerProfile& expected,EnrollmentCurrent original_current,
    const std::shared_ptr<void>& original) noexcept {
    auto& in=input_;
    if(!original||!in.original||in.current!=original_current||in.original.get()!=original.get()||
        in.original.owner_before(original)||original.owner_before(in.original)||
        !sample()||!same_profile(in.approved,expected)||!file_is(verifier,in.verifier_file)||
        !file_is(tools.image(Role::launcher),in.issuer_file)||
        tools.pinned_inventory()!=in.issuer_tools->pinned_inventory()||
        tools.corroborate_inherited(actual,Role::launcher,in.issuer.session)!=in.issuer||!sample()){
        fenced_=true;return false;
    }
    confirmed_=true;
    return true;
}
std::optional<FirstRole4ArchiveBinding> StockFirstOrigin::confirmed_archive() noexcept {
    if(!confirmed_||!sample())return {};
    return FirstRole4ArchiveBinding{input_.immutable_index,input_.immutable_first_archive,input_.first_archive_asset_id};
}
}
