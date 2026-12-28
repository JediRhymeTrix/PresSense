#include "update_prior_owner_windows.hpp"
#include <algorithm>
#include <array>

extern "C" bool ps_update_verifier_plain_fixed_ntfs(HANDLE, wchar_t) noexcept;
namespace pressense::bootstrap {
namespace {
constexpr auto kOpenReparse = FILE_FLAG_OPEN_REPARSE_POINT;
bool access_duplicate(HANDLE original, Handle& child, DWORD access) {
    const auto self = GetCurrentProcess();
    return DuplicateHandle(self, original, self, &child.value, access, TRUE, 0) != FALSE;
}
bool plain(HANDLE h, bool dir) {
    FILE_ATTRIBUTE_TAG_INFO attributes{};
    FILE_STANDARD_INFO file{};
    return h && h != INVALID_HANDLE_VALUE &&
        GetFileInformationByHandleEx(h, FileAttributeTagInfo, &attributes, sizeof(attributes)) &&
        !(attributes.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) &&
        GetFileInformationByHandleEx(h, FileStandardInfo, &file, sizeof(file)) &&
        (file.Directory != FALSE) == dir && !file.DeletePending && (dir || file.NumberOfLinks == 1);
}
bool same_id(HANDLE a, HANDLE b) {
    FILE_ID_INFO x{}, y{};
    return GetFileInformationByHandleEx(a, FileIdInfo, &x, sizeof(x)) &&
           GetFileInformationByHandleEx(b, FileIdInfo, &y, sizeof(y)) &&
           x.VolumeSerialNumber == y.VolumeSerialNumber &&
           std::equal(std::begin(x.FileId.Identifier), std::end(x.FileId.Identifier), std::begin(y.FileId.Identifier));
}
std::wstring guid_path(HANDLE h) {
    std::wstring out(32768, L'\0');
    const auto used = GetFinalPathNameByHandleW(h, out.data(), static_cast<DWORD>(out.size()),
                                               FILE_NAME_NORMALIZED | VOLUME_NAME_GUID);
    if (!used || used >= out.size()) return {};
    out.resize(used);
    return out;
}
bool equal_path(const std::wstring& a, const std::wstring& b) {
    return !a.empty() && !b.empty() && CompareStringOrdinal(a.c_str(), -1, b.c_str(), -1, TRUE) == CSTR_EQUAL;
}
Handle open_profile(const std::wstring& path) {
    return Handle(CreateFileW(path.c_str(), FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | READ_CONTROL,
        FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS | kOpenReparse, nullptr));
}
bool approved_profile(const std::wstring& name, HANDLE pinned, HANDLE observed) {
    return name.size() > 3 && name[0] >= L'A' && name[0] <= L'Z' && name[1] == L':' &&
           name[2] == L'\\' && name.back() != L'\\' && name.find_first_of(L":/\"", 2) == std::wstring::npos &&
           plain(pinned, true) && plain(observed, true) &&
           ps_update_verifier_plain_fixed_ntfs(pinned, name[0]) &&
           ps_update_verifier_plain_fixed_ntfs(observed, name[0]) &&
           same_id(pinned, observed) && equal_path(guid_path(pinned), guid_path(observed));
}
DWORD remaining(std::uint64_t cutoff) {
    const auto now = GetTickCount64();
    if (now >= cutoff || cutoff - now > 10000) return 0;
    return static_cast<DWORD>(cutoff - now);
}
bool live(std::uint64_t cutoff, bool (*authorized)(void*) noexcept, void* context) noexcept {
    // A slow callback may return true after the monotonic lease is gone.
    return remaining(cutoff) && authorized(context) && remaining(cutoff);
}
bool exact_job(HANDLE job, DWORD owner, DWORD helper) {
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    if (!QueryInformationJobObject(job, JobObjectExtendedLimitInformation, &limits, sizeof(limits), nullptr))
        return false;
    const auto flags = limits.BasicLimitInformation.LimitFlags;
    if ((flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) == 0 ||
        (flags & (JOB_OBJECT_LIMIT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK))) return false;
    struct JobList { DWORD assigned, count; ULONG_PTR ids[16]; } list{};
    const DWORD count = helper ? 2 : 1;
    if (!QueryInformationJobObject(job, JobObjectBasicProcessIdList, &list, sizeof(list), nullptr) ||
        list.assigned != count || list.count != count ||
        std::find(list.ids, list.ids + count, owner) == list.ids + count) return false;
    return !helper || (helper != owner && std::find(list.ids, list.ids + count, helper) != list.ids + count);
}
bool clean_exit(HANDLE child) {
    DWORD reason{};
    return WaitForSingleObject(child, 0) == WAIT_OBJECT_0 && GetExitCodeProcess(child, &reason) && !reason;
}
bool job_empty(HANDLE job) {
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION state{};
    return QueryInformationJobObject(job, JobObjectBasicAccountingInformation, &state, sizeof(state), nullptr) &&
        state.ActiveProcesses == 0;
}
}

std::optional<PriorQuitEndpoint> PriorQuitEndpoint::claim(HANDLE request,HANDLE ack,HANDLE launcher) noexcept {
    if (!request || !ack || request==INVALID_HANDLE_VALUE || ack==INVALID_HANDLE_VALUE || request==ack
        || request==launcher || ack==launcher) return {};
    HANDLE self=GetCurrentProcess();
    DWORD wait_flags{}, ack_flags{};
    PriorQuitEndpoint result;
    if (!GetHandleInformation(request,&wait_flags) || !(wait_flags&HANDLE_FLAG_INHERIT) ||
        !GetHandleInformation(ack,&ack_flags) || !(ack_flags&HANDLE_FLAG_INHERIT) ||
        WaitForSingleObject(request,0)!=WAIT_TIMEOUT ||
        !DuplicateHandle(self,launcher,self,&result.launcher_.value,
            SYNCHRONIZE|PROCESS_QUERY_LIMITED_INFORMATION,FALSE,0) ||
        !SetHandleInformation(request,HANDLE_FLAG_INHERIT,0) ||
        !SetHandleInformation(ack,HANDLE_FLAG_INHERIT,0))
        return {};
    // The auth'd parent produced SYNCHRONIZE-only and EVENT_MODIFY_STATE-
    // only duplicates. Do not re-open or request broader event rights here.
    result.request_=Handle(request);
    result.ack_=Handle(ack);
    return result;
}
bool PriorQuitEndpoint::requested(std::uint64_t cutoff,PriorQuitCurrent current,void* p) noexcept {
    if(sent_ || !current || !request_ || !ack_ || !launcher_ || (observed_ && observed_!=cutoff) ||
        !live(cutoff,current,p) || WaitForSingleObject(launcher_.value,0)!=WAIT_TIMEOUT ||
        WaitForSingleObject(request_.value,0)!=WAIT_OBJECT_0 || !live(cutoff,current,p))return false;
    observed_=cutoff;
    return true;
}
std::optional<PriorQuitAck> PriorQuitEndpoint::prepare_ack(std::uint64_t cutoff,
    PriorQuitCurrent current, void* context) noexcept {
    if (sent_ || !observed_ || observed_!=cutoff || !requested(cutoff,current,context)) return {};
    sent_ = true;
    const auto self=GetCurrentProcess();
    Handle event, launcher;
    if (!DuplicateHandle(self, ack_.value, self, &event.value, EVENT_MODIFY_STATE, FALSE, 0)
        || !DuplicateHandle(self, launcher_.value, self, &launcher.value, SYNCHRONIZE, FALSE, 0)
        || !live(cutoff,current,context)) return {};
    return PriorQuitAck(std::move(event),std::move(launcher),cutoff);
}

bool PriorQuitAck::signal() noexcept {
    auto event=std::move(event_);
    return event && launcher_ && remaining(cutoff_) &&
        WaitForSingleObject(launcher_.value,0)==WAIT_TIMEOUT && remaining(cutoff_) &&
        SetEvent(event.value)!=FALSE;
}

bool PriorQuitEndpoint::acknowledge(std::uint64_t cutoff,PriorQuitCurrent current,void* p) noexcept {
    auto exact=prepare_ack(cutoff,current,p);
    return exact && exact->signal();
}
std::optional<PriorQuitChannel> PriorQuitChannel::create() noexcept {
    PriorQuitChannel result;
    result.request_ = Handle(CreateEventW(nullptr, TRUE, FALSE, nullptr));
    result.ack_ = Handle(CreateEventW(nullptr, TRUE, FALSE, nullptr));
    if (!result.request_ || !result.ack_ ||
        !access_duplicate(result.request_.value, result.request_child_, SYNCHRONIZE) ||
        !access_duplicate(result.ack_.value, result.ack_child_, EVENT_MODIFY_STATE)) return {};
    return result;
}
void PriorQuitChannel::seal_inheritance() noexcept {
    request_child_ = Handle{};
    ack_child_ = Handle{};
    sealed_ = true;
}
std::optional<Handle> PriorQuitChannel::retire_and_lock(const HeldInstallation& prior, HANDLE owner, HANDLE helper,
        HANDLE job, DWORD session, HANDLE profile_pin, const std::wstring& profile, std::uint64_t cutoff,
        bool (*authorized)(void*) noexcept, void* context) noexcept {
    try {
        if (!sealed_ || used_ || !job || job == INVALID_HANDLE_VALUE || !authorized ||
            !live(cutoff, authorized, context) ||
            WaitForSingleObject(ack_.value, 0) != WAIT_TIMEOUT) return {};
        auto directory = open_profile(profile);
        if (!directory || !approved_profile(profile, profile_pin, directory.value)) return {};
        const auto current = prior.corroborate_parked(owner, Role::desktop, session);
        const auto paired = helper ? prior.corroborate_parked(helper, Role::helper, session) :
                                     std::optional<ChildIdentity>{};
        if (!current || (helper && !paired) || !exact_job(job, current->pid, paired ? paired->pid : 0) ||
            !live(cutoff, authorized, context)) return {};
        used_ = true;
        if (!SetEvent(request_.value)) return {};
        const std::array<HANDLE, 2> admission{ack_.value, owner};
        if (WaitForMultipleObjects(static_cast<DWORD>(admission.size()), admission.data(), FALSE,
                                   remaining(cutoff)) != WAIT_OBJECT_0 || !live(cutoff, authorized, context)) return {};
        if (WaitForSingleObject(owner, remaining(cutoff)) != WAIT_OBJECT_0 || !clean_exit(owner) ||
            (helper && (WaitForSingleObject(helper, remaining(cutoff)) != WAIT_OBJECT_0 || !clean_exit(helper))) ||
            !job_empty(job) || !prior.unchanged() || !live(cutoff, authorized, context)) return {};
        auto reopened = open_profile(profile);
        if (!reopened || !approved_profile(profile, profile_pin, reopened.value)) return {};
        Handle writer(CreateFileW((profile + L"\\.profile-writer.lock").c_str(), GENERIC_READ | GENERIC_WRITE, 0,
            nullptr, OPEN_EXISTING, kOpenReparse, nullptr));
        if (!writer || !plain(writer.value, false) ||
            !ps_update_verifier_plain_fixed_ntfs(writer.value, profile[0])) return {};
        auto expected = guid_path(profile_pin);
        if (expected.empty()) return {};
        expected += L"\\.profile-writer.lock";
        if (!equal_path(expected, guid_path(writer.value)) ||
            !approved_profile(profile, profile_pin, reopened.value) ||
            !job_empty(job) || !live(cutoff, authorized, context)) return {};
        return writer;
    } catch (...) { return {}; }
}
}
