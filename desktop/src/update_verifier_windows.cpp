// Unbound Windows verifier child seam. No system/network action unless called
// later by the reviewed owner with a pinned exact paired image and local cwd.
#include <windows.h>
#include <array>
#include <string>
#include <string_view>
#include <algorithm>
#include <cwchar>
#include <vector>

namespace {
struct Handle {
    HANDLE value{};
    ~Handle() { if (*this) CloseHandle(value); }
    explicit operator bool() const noexcept { return value && value != INVALID_HANDLE_VALUE; }
    HANDLE release() noexcept { const auto keep = value; value = nullptr; return keep; }
};
struct Attributes {
    LPPROC_THREAD_ATTRIBUTE_LIST value{};
    ~Attributes() { if (value) DeleteProcThreadAttributeList(value); }
};
}

namespace {
constexpr std::wstring_view kLocalDevice = LR"(\Device\HarddiskVolume)";

constexpr bool simple_local_mapping(std::wstring_view mapping) noexcept {
    if (!mapping.starts_with(kLocalDevice)) return false;
    const auto suffix = mapping.substr(kLocalDevice.size());
    return !suffix.empty() && std::all_of(suffix.begin(), suffix.end(), [](wchar_t c) {
        return c >= L'0' && c <= L'9';
    });
}
static_assert(simple_local_mapping(LR"(\Device\HarddiskVolume42)"));
static_assert(!simple_local_mapping(LR"(\Device\Mup\server\share)"));
static_assert(!simple_local_mapping(LR"(\??\C:\folder)"));
static_assert(!simple_local_mapping(LR"(\Device\HarddiskVolumeShadowCopy17)"));

}

// Proof is against an already held no-follow file. This does not prove which
// file a process originally ran: the enrolled bootstrap must attest that
// separate scope before invoking the verifier child seam.
extern "C" bool ps_update_verifier_plain_fixed_ntfs(HANDLE file, wchar_t letter) noexcept {
    if (!file || file == INVALID_HANDLE_VALUE || letter < L'A' || letter > L'Z') return false;
    try {
        const wchar_t device[]{letter, L':', L'\0'};
        const wchar_t root[]{letter, L':', L'\\', L'\0'};
        std::array<wchar_t, 1024> mapping{};
        if (!QueryDosDeviceW(device, mapping.data(), static_cast<DWORD>(mapping.size())) ||
            !simple_local_mapping(mapping.data()) || GetDriveTypeW(root) != DRIVE_FIXED) return false;
        std::array<wchar_t, MAX_PATH> volume{}, format{};
        if (!GetVolumeNameForVolumeMountPointW(root, volume.data(), static_cast<DWORD>(volume.size())) ||
            !GetVolumeInformationByHandleW(file, nullptr, 0, nullptr, nullptr, nullptr,
                                          format.data(), static_cast<DWORD>(format.size())) ||
            std::wstring_view(format.data()) != L"NTFS") return false;
        std::vector<wchar_t> canonical(32768);
        const DWORD size = GetFinalPathNameByHandleW(file, canonical.data(),
            static_cast<DWORD>(canonical.size()), VOLUME_NAME_GUID | FILE_NAME_NORMALIZED);
        const auto prefix = std::wstring_view(volume.data());
        return size && size < canonical.size() && !prefix.empty() && size > prefix.size() &&
            _wcsnicmp(canonical.data(), prefix.data(), prefix.size()) == 0;
    } catch (...) { return false; }
}

namespace {
bool create_verifier(
    const wchar_t* exe, const wchar_t* cwd, wchar_t letter, unsigned role, bool commissioned_v2,
    HANDLE enrolled_owner_image, HANDLE held_verifier,
    bool (*still_authorized)(void*), void* context, HANDLE* process, HANDLE* thread,
    HANDLE* lifetime, HANDLE* input, HANDLE* output) noexcept {
    if (!process || !thread || !lifetime || !input || !output) return false;
    *process = *thread = *lifetime = *input = *output = nullptr;
    // Ordinary C/Rust callers, including private builds, cannot request
    // role 9. The sole typed commitment path requests it below.
    if ((role == 9) != commissioned_v2) return false;
#if !defined(PRESSENSE_PRIVATE_ROLE6_V2_MEASURED_LAUNCHER)
    if (commissioned_v2) return false;
#endif
    if (!exe || !cwd || !still_authorized ||
        !ps_update_verifier_plain_fixed_ntfs(enrolled_owner_image, letter) ||
        !ps_update_verifier_plain_fixed_ntfs(held_verifier, letter)) return false;
#if !defined(PRESSENSE_NATIVE_PREDECESSOR_COMMITMENT_ROLE7)
    if (role==7) return false;
#endif
#if !defined(PRESSENSE_NATIVE_PREDECESSOR_SETUP_ROLE8)
    if (role==8) return false;
#endif
    try {
        const std::wstring image(exe), dir(cwd);
        const wchar_t* expected_leaf = (role == 1 || (role >= 4 && role <= 9)) ? LR"(\pressense-update-verifier.exe)" :
            role == 2 ? LR"(\pressense-update-metadata.exe)" :
            role == 3 ? LR"(\pressense-update-artifact.exe)" : nullptr;
        if (!expected_leaf) return false;
        if (image.empty() || dir.empty() || image.size() > 32700 || dir.size() > 32700 ||
            image.find(L'"') != std::wstring::npos || image != dir + expected_leaf) return false;
        // Reopen the actual CreateProcess application name while the parent
        // keeps the ancestor and leaf handles held for the whole child lease.
        Handle opened{CreateFileW(image.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
            OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, nullptr)};
        FILE_ID_INFO expected{}, seen{};
        FILE_ATTRIBUTE_TAG_INFO image_attributes{};
        if (!opened ||
            !GetFileInformationByHandleEx(opened.value, FileAttributeTagInfo, &image_attributes, sizeof(image_attributes)) ||
            (image_attributes.FileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) ||
            !GetFileInformationByHandleEx(held_verifier, FileIdInfo, &expected, sizeof(expected)) ||
            !GetFileInformationByHandleEx(opened.value, FileIdInfo, &seen, sizeof(seen)) ||
            expected.VolumeSerialNumber != seen.VolumeSerialNumber ||
            !std::equal(std::begin(expected.FileId.Identifier), std::end(expected.FileId.Identifier),
                        std::begin(seen.FileId.Identifier))) return false;
        // Least environment needed for the Windows standard-library TLS path.
        // Never inherit arbitrary proxy, cert, PATH, arguments or profile data.
        std::array<wchar_t, MAX_PATH> windows{};
        const UINT size = GetWindowsDirectoryW(windows.data(), static_cast<UINT>(windows.size()));
        if (!size || size >= windows.size()) return false;
        auto environment = std::wstring(L"SystemRoot=") + windows.data();
        environment.push_back(L'\0');
        environment.append(L"WINDIR=").append(windows.data());
        environment.push_back(L'\0');
        environment.push_back(L'\0');

        Handle job{CreateJobObjectW(nullptr, nullptr)};
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
        policy.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        policy.BasicLimitInformation.ActiveProcessLimit = 1;
        if (!job || !SetInformationJobObject(job.value, JobObjectExtendedLimitInformation,
                                             &policy, sizeof(policy))) return false;
        SECURITY_ATTRIBUTES inherit{sizeof(SECURITY_ATTRIBUTES), nullptr, TRUE};
        Handle child_in, parent_in, parent_out, child_out;
        if (!CreatePipe(&child_in.value, &parent_in.value, &inherit, 4096) ||
            !CreatePipe(&parent_out.value, &child_out.value, &inherit, 4096) ||
            !SetHandleInformation(parent_in.value, HANDLE_FLAG_INHERIT, 0) ||
            !SetHandleInformation(parent_out.value, HANDLE_FLAG_INHERIT, 0)) return false;
        Handle null{CreateFileW(L"NUL", GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                                &inherit, OPEN_EXISTING, 0, nullptr)};
        if (!null) return false;
        SIZE_T length{};
        InitializeProcThreadAttributeList(nullptr, 3, 0, &length);
        if (!length) return false;
        std::vector<BYTE> storage(length);
        auto* raw = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.data());
        if (!InitializeProcThreadAttributeList(raw, 3, 0, &length)) return false;
        Attributes attributes{raw};
        std::array<HANDLE, 3> listed{child_in.value, child_out.value, null.value};
        ULONG64 mitigation = PROCESS_CREATION_MITIGATION_POLICY_IMAGE_LOAD_PREFER_SYSTEM32_ALWAYS_ON |
            PROCESS_CREATION_MITIGATION_POLICY_IMAGE_LOAD_NO_REMOTE_ALWAYS_ON |
            PROCESS_CREATION_MITIGATION_POLICY_IMAGE_LOAD_NO_LOW_LABEL_ALWAYS_ON;
        if (!UpdateProcThreadAttribute(raw, 0, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, &mitigation,
                sizeof(mitigation), nullptr, nullptr) ||
            !UpdateProcThreadAttribute(raw, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST,
                                       &job.value, sizeof(job.value), nullptr, nullptr) ||
            !UpdateProcThreadAttribute(raw, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                listed.data(), sizeof(listed), nullptr, nullptr)) return false;
        STARTUPINFOEXW start{};
        start.StartupInfo.cb = sizeof(start);
        start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        start.StartupInfo.hStdInput = child_in.value;
        start.StartupInfo.hStdOutput = child_out.value;
        start.StartupInfo.hStdError = null.value;
        start.lpAttributeList = raw;
        PROCESS_INFORMATION child{};
        auto command = std::wstring(L"\"") + image + L"\"";
        if (role == 4) command.append(L" --protected-initial-alpha-v1");
        if (role == 5) command.append(L" --protected-distribution-v1");
        if (role == 6) command.append(L" --protected-disposable-capsule-v1");
#if defined(PRESSENSE_NATIVE_PREDECESSOR_COMMITMENT_ROLE7)
        if (role == 7) command.append(L" --protected-predecessor-permit-commitment-v1");
#endif
#if defined(PRESSENSE_NATIVE_PREDECESSOR_SETUP_ROLE8)
        if (role == 8) command.append(L" --protected-predecessor-runner-setup-v1");
#endif
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_MEASURED_LAUNCHER)
        if (commissioned_v2) command.append(L" --protected-disposable-capsule-v2");
#endif
        if (!still_authorized(context)) return false;
        // The protected roles are silent exact one-process verifier Jobs. Prevent a
        // Windows console host from implicitly becoming another job member.
        if (!CreateProcessW(image.c_str(), command.data(), nullptr, nullptr, TRUE,
            ((role >= 4 && role <= 9) ? DETACHED_PROCESS : CREATE_NO_WINDOW) | EXTENDED_STARTUPINFO_PRESENT |
                CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
            environment.data(), dir.c_str(), &start.StartupInfo, &child)) return false;
        *process = child.hProcess;
        *thread = child.hThread;
        *lifetime = job.release();
        *input = parent_in.release();
        *output = parent_out.release();
        return true;
    } catch (...) { return false; }
}

} // namespace

extern "C" bool ps_update_verifier_create(
    const wchar_t* exe, const wchar_t* cwd, wchar_t letter, unsigned role, HANDLE enrolled_owner_image, HANDLE held_verifier,
    bool (*still_authorized)(void*), void* context, HANDLE* process, HANDLE* thread,
    HANDLE* lifetime, HANDLE* input, HANDLE* output) noexcept {
    return create_verifier(exe,cwd,letter,role,false,enrolled_owner_image,held_verifier,still_authorized,
        context,process,thread,lifetime,input,output);
}

#if defined(PRESSENSE_PRIVATE_ROLE6_V2_MEASURED_LAUNCHER)
#include "update_exact_alpha_reader_windows.hpp"
namespace pressense::bootstrap {
std::optional<AlphaVerifierRun> AlphaVerifierRun::park_disposable_v2(
    const wchar_t* image,const wchar_t* cwd,wchar_t volume,HANDLE owner,HANDLE verifier,
    EnrollmentCurrent check,void* context) noexcept {
    AlphaVerifierRun out;
    if(!create_verifier(image,cwd,volume,9,true,owner,verifier,check,context,
        &out.process.value,&out.thread_.value,&out.job.value,&out.input_.value,&out.output.value))return {};
    out.scoped_role_=9;
    return out;
}
}
#endif

// 1 = exited and positively empty; 0 = pending; -1 = unknown and must keep
// the job/image/pipe lease. Do not infer retirement from a terminate request.
extern "C" int ps_update_verifier_retired(HANDLE process, HANDLE job, DWORD budget) noexcept {
    const auto state = WaitForSingleObject(process, (budget <= 20u ? budget : 20u));
    if (state == WAIT_TIMEOUT) return 0;
    if (state != WAIT_OBJECT_0) return -1;
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting{};
    if (!QueryInformationJobObject(job, JobObjectBasicAccountingInformation, &accounting,
                                   sizeof(accounting), nullptr)) return -1;
    return accounting.ActiveProcesses == 0 ? 1 : 0;
}

extern "C" bool ps_update_verifier_kill(HANDLE job) noexcept {
    return TerminateJobObject(job, 1) != FALSE;
}

extern "C" bool ps_update_verifier_is_member(HANDLE process, HANDLE job) noexcept {
    BOOL member{};
    return IsProcessInJob(process, job, &member) && member != FALSE;
}
