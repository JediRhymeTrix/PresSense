#pragma once
#include "update_bootstrap_windows.hpp"
#include <cstring>
#include <algorithm>

namespace pressense::bootstrap {
// Off-wire checks only: actual preopened handle and already read-held approved
// image. This does not turn a PID or a cross-token path into authority.
inline bool corroborate_approved_cross_token_process(HANDLE actual,const HeldInstallation& approved,
    const ChildIdentity& expected,bool must_be_live) noexcept {
    if(!actual||!expected.pid||!expected.creation||GetProcessId(actual)!=expected.pid||
        !approved.pinned_after_||expected.creation<approved.pinned_after_||
        !approved.unchanged()||(must_be_live&&WaitForSingleObject(actual,0)!=WAIT_TIMEOUT))return false;
    DWORD session{};
    FILETIME creation{},exit{},kernel{},user{};
    if((must_be_live&&(!ProcessIdToSessionId(expected.pid,&session)||session!=expected.session))||
        !GetProcessTimes(actual,&creation,&exit,&kernel,&user)||
        ((static_cast<std::uint64_t>(creation.dwHighDateTime)<<32)|creation.dwLowDateTime)!=expected.creation)
        return false;
    if(!must_be_live)return approved.unchanged();
    try {
        std::wstring mapped(32768,wchar_t{}),held(32768,wchar_t{});
        auto count=static_cast<DWORD>(mapped.size());
        const auto h=approved.image(Role::launcher);
        FILE_ID_INFO id{};
        if(!GetFileInformationByHandleEx(h,FileIdInfo,&id,sizeof(id))||!id.VolumeSerialNumber||
            std::all_of(std::begin(id.FileId.Identifier),std::end(id.FileId.Identifier),[](auto v){return v==0;})||
            !QueryFullProcessImageNameW(actual,PROCESS_NAME_NATIVE,mapped.data(),&count))return false;
        const auto n=GetFinalPathNameByHandleW(h,held.data(),static_cast<DWORD>(held.size()),VOLUME_NAME_NT|FILE_NAME_NORMALIZED);
        return n&&n<held.size()&&n==count&&CompareStringOrdinal(mapped.c_str(),static_cast<int>(count),
            held.c_str(),static_cast<int>(n),TRUE)==CSTR_EQUAL&&approved.unchanged()&&
            WaitForSingleObject(actual,0)==WAIT_TIMEOUT;
    }catch(...){return false;}
}
}
