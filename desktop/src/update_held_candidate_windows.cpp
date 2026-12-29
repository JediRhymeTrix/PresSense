#include "update_held_candidate_windows.hpp"
#include <algorithm>
#include <limits>
#include <utility>

namespace pressense::bootstrap {
namespace {
bool current(std::uint64_t cutoff, CandidateCurrent c, void* p) noexcept {
    const auto before=[&] {
        const auto now=GetTickCount64();
        return now<cutoff && cutoff-now<=5000;
    };
    return c && before() && c(p) && before();
}
bool same_file(HANDLE observed,HANDLE expected,bool directory) noexcept {
    FILE_ID_INFO a{},b{};
    FILE_ATTRIBUTE_TAG_INFO traits{};
    FILE_STANDARD_INFO standard{};
    return observed && observed!=INVALID_HANDLE_VALUE && expected && expected!=INVALID_HANDLE_VALUE &&
        GetFileType(observed)==FILE_TYPE_DISK &&
        GetFileInformationByHandleEx(observed,FileIdInfo,&a,sizeof(a)) &&
        GetFileInformationByHandleEx(expected,FileIdInfo,&b,sizeof(b)) &&
        a.VolumeSerialNumber==b.VolumeSerialNumber &&
        std::equal(std::begin(a.FileId.Identifier),std::end(a.FileId.Identifier),std::begin(b.FileId.Identifier)) &&
        GetFileInformationByHandleEx(observed,FileAttributeTagInfo,&traits,sizeof(traits)) &&
        !(traits.FileAttributes&FILE_ATTRIBUTE_REPARSE_POINT) &&
        GetFileInformationByHandleEx(observed,FileStandardInfo,&standard,sizeof(standard)) &&
        !standard.DeletePending && (standard.Directory!=FALSE)==directory &&
        (directory || standard.NumberOfLinks==1);
}
HANDLE role(const HeldInstallation& exact,size_t n) noexcept {
    return n ? exact.image(static_cast<Role>(n-1)) : exact.held_directory();
}
Handle duplicate_read(HANDLE from,HANDLE input) noexcept {
    Handle next;
    // No source write/execute rights are reproduced. FILE_LIST_DIRECTORY
    // on a directory has the same bit as FILE_READ_DATA on an ordinary file.
    constexpr DWORD access=FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE;
    if(!DuplicateHandle(from,input,GetCurrentProcess(),&next.value,access,FALSE,0)) return {};
    return next;
}
bool live_owner(const HeldInstallation& held,HANDLE actual,HANDLE job,const ChildIdentity& identity) noexcept {
    BOOL member{};
    const auto reopened=held.corroborate_inherited(actual,Role::desktop,identity.session);
    return reopened && *reopened==identity && IsProcessInJob(actual,job,&member) && member;
}
}
std::optional<HeldCandidatePins> HeldCandidatePins::borrow_local(const HeldInstallation& exact,
    const BorrowedCandidateHandles& borrowed,std::uint64_t cutoff,CandidateCurrent check,void* p) noexcept {
    const auto values=borrowed;
    HeldCandidatePins received;
    for(size_t i=0;i<values.size();++i){
        if(!current(cutoff,check,p) || !values[i] || values[i]==INVALID_HANDLE_VALUE ||
            std::find(values.begin(),values.begin()+i,values[i])!=values.begin()+i) return {};
        received.files_[i]=duplicate_read(GetCurrentProcess(),values[i]);
        if(!same_file(received.files_[i].value,role(exact,i),i==0))return {};
    }
    return received.matches(exact,cutoff,check,p)?std::optional<HeldCandidatePins>{std::move(received)}:std::nullopt;
}
std::optional<HeldCandidatePins> HeldCandidatePins::from_pinned(const HeldInstallation& exact,
    std::uint64_t cutoff,CandidateCurrent check,void* p) noexcept {
    BorrowedCandidateHandles handles{};
    for(size_t i=0;i<handles.size();++i)handles[i]=role(exact,i);
    return borrow_local(exact,handles,cutoff,check,p);
}
bool HeldCandidatePins::matches(const HeldInstallation& exact,std::uint64_t cutoff,
    CandidateCurrent check,void* p)const noexcept {
    if(!current(cutoff,check,p)||!exact.unchanged())return false;
    for(size_t i=0;i<files_.size();++i)
        if(!same_file(files_[i].value,role(exact,i),i==0)||!current(cutoff,check,p))return false;
    return exact.unchanged()&&current(cutoff,check,p);
}
CandidateHandleWire HeldCandidatePins::owner_values()const noexcept {
    CandidateHandleWire result{};
    for(size_t i=0;i<files_.size();++i)
        if(files_[i]) result[i]=reinterpret_cast<std::uintptr_t>(files_[i].value);
    return result;
}
std::optional<HeldCandidatePins> HeldCandidatePins::pull(const HeldInstallation& previous,const HeldInstallation& exact,
    HANDLE owner,HANDLE job,const ChildIdentity& identity,const CandidateHandleWire& supplied,
    std::uint64_t cutoff,CandidateCurrent check,void* p) noexcept {
    const auto values=supplied;
    if(!current(cutoff,check,p)||!live_owner(previous,owner,job,identity))return {};
    HeldCandidatePins received;
    for(size_t i=0;i<values.size();++i){
        if(!current(cutoff,check,p)||!values[i]||values[i]>= (std::numeric_limits<std::uintptr_t>::max)()||
            std::find(values.begin(),values.begin()+i,values[i])!=values.begin()+i)return {};
        received.files_[i]=duplicate_read(owner,reinterpret_cast<HANDLE>(static_cast<std::uintptr_t>(values[i])));
        if(!same_file(received.files_[i].value,role(exact,i),i==0))return {};
    }
    return received.matches(exact,cutoff,check,p)&&live_owner(previous,owner,job,identity)&&current(cutoff,check,p)
        ?std::optional<HeldCandidatePins>{std::move(received)}:std::nullopt;
}
}
