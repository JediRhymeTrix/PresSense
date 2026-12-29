#pragma once
#include "update_stock_psi1_record_wire_windows.hpp"
#include "update_stock_bootstrap_endpoint_windows.hpp"
#include <algorithm>
#include <array>
#include <cstring>
#include <string_view>
#include <winternl.h>

extern "C" bool ps_update_verifier_plain_fixed_ntfs(HANDLE,wchar_t) noexcept;

namespace pressense::bootstrap {
inline constexpr wchar_t stock_first_psi1_leaf[]=L"stock-first-origin.psi1";

inline constexpr DWORD stock_first_psi1_namespace_rights=FILE_TRAVERSE|FILE_READ_ATTRIBUTES|READ_CONTROL|SYNCHRONIZE;
struct PreparedStockPsi1Namespace final {
    Handle directory;
    FILE_ID_INFO directory_id{};
};

namespace stock_psi1_detail {
// The shared writer-readback and child primitive opens exactly the fixed leaf.
inline Handle open_readonly_leaf(HANDLE dir) noexcept {
    using Open=NTSTATUS(NTAPI*)(PHANDLE,ACCESS_MASK,POBJECT_ATTRIBUTES,PIO_STATUS_BLOCK,
        PLARGE_INTEGER,ULONG,ULONG,ULONG,ULONG,PVOID,ULONG);
    const auto lib=GetModuleHandleW(L"ntdll.dll");
    const auto symbol=lib?GetProcAddress(lib,"NtCreateFile"):nullptr;
    Open open{};
    static_assert(sizeof(open)==sizeof(symbol));
    std::memcpy(&open,&symbol,sizeof(open));
    if(!open)return {};
    auto leaf=std::to_array(stock_first_psi1_leaf);
    constexpr auto n=static_cast<USHORT>((std::size(stock_first_psi1_leaf)-1u)*sizeof(wchar_t));
    UNICODE_STRING name{n,n,leaf.data()};
    OBJECT_ATTRIBUTES attrs{};
    attrs.Length=sizeof(attrs);
    attrs.RootDirectory=dir;
    attrs.ObjectName=&name;
    attrs.Attributes=OBJ_CASE_INSENSITIVE|0x1000; // OBJ_DONT_REPARSE
    IO_STATUS_BLOCK status{};
    Handle file;
    constexpr ACCESS_MASK access=FILE_READ_DATA|FILE_READ_ATTRIBUTES|READ_CONTROL|SYNCHRONIZE;
    constexpr ULONG options=0x20|0x40|0x00200000; // synchronous, regular, reparse-safe
    if(open(&file.value,access,&attrs,&status,nullptr,0,FILE_SHARE_READ,1,options,nullptr,0)!=0||
        status.Information!=1||!file)return {};
    return file;
}
}

// This consumes only the independently supplied protected namespace and
// original CREATE_NEW record identity. There is no caller name, process lookup,
// record creation, writer authority, or filesystem search in the child.
inline Handle reopen_prepared_stock_psi1(const PreparedStockPsi1Namespace& p,
        const FILE_ID_INFO& record_id,const Digest& original_digest) noexcept {
    const auto same_file=[](HANDLE handle,const FILE_ID_INFO& expected) noexcept {
        FILE_ID_INFO actual{};
        return handle&&expected.VolumeSerialNumber&&
            std::any_of(std::begin(expected.FileId.Identifier),std::end(expected.FileId.Identifier),[](auto v){return v!=0;})&&
            GetFileInformationByHandleEx(handle,FileIdInfo,&actual,sizeof(actual))&&
            actual.VolumeSerialNumber==expected.VolumeSerialNumber&&
            std::memcmp(actual.FileId.Identifier,expected.FileId.Identifier,sizeof(actual.FileId.Identifier))==0;
    };
    const auto plain_fixed=[](HANDLE h) noexcept {
        std::array<wchar_t,32768> path{};
        const auto n=GetFinalPathNameByHandleW(h,path.data(),static_cast<DWORD>(path.size()),
                                               FILE_NAME_NORMALIZED|VOLUME_NAME_DOS);
        return n>6&&n<path.size()&&path[0]==wchar_t{0x5c}&&path[1]==wchar_t{0x5c}
            &&path[2]==L'?'&&path[3]==wchar_t{0x5c}&&path[4]>=L'A'&&path[4]<=L'Z'&&path[5]==L':'
            &&ps_update_verifier_plain_fixed_ntfs(h,path[4]);
    };
    const auto dir=p.directory.value;
    FILE_ATTRIBUTE_TAG_INFO d_attrs{};
    FILE_STANDARD_INFO d_info{};
    wchar_t disk[16]{};
    if(original_digest==Digest{}||p.directory_id.VolumeSerialNumber!=record_id.VolumeSerialNumber||
        !stock_bootstrap_access(dir,stock_first_psi1_namespace_rights)||!same_file(dir,p.directory_id)||
        !stock_admin_protected_record(dir)||!plain_fixed(dir)||
        !GetVolumeInformationByHandleW(dir,nullptr,0,nullptr,nullptr,nullptr,disk,static_cast<DWORD>(std::size(disk)))||
        std::wstring_view(disk)!=L"NTFS"||
        !GetFileInformationByHandleEx(dir,FileAttributeTagInfo,&d_attrs,sizeof(d_attrs))||
        (d_attrs.FileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)||
        !GetFileInformationByHandleEx(dir,FileStandardInfo,&d_info,sizeof(d_info))||!d_info.Directory||d_info.DeletePending)
        return {};
    auto file=stock_psi1_detail::open_readonly_leaf(dir);
    if(!file||!same_file(dir,p.directory_id)||!same_file(file.value,record_id))return {};
    FILE_ATTRIBUTE_TAG_INFO f_attrs{};
    FILE_STANDARD_INFO f_info{};
    if(!GetFileInformationByHandleEx(file.value,FileAttributeTagInfo,&f_attrs,sizeof(f_attrs))||
        (f_attrs.FileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)||
        !GetFileInformationByHandleEx(file.value,FileStandardInfo,&f_info,sizeof(f_info))||
        f_info.Directory||f_info.DeletePending||f_info.NumberOfLinks!=1||
        f_info.EndOfFile.QuadPart<=0||f_info.EndOfFile.QuadPart>4096||
        !stock_admin_protected_record(file.value)||!plain_fixed(file.value)||
        HeldInstallation::digest_held_regular(file.value)!=original_digest||
        !same_file(dir,p.directory_id)||!same_file(file.value,record_id))return {};
    return file;
}
}
