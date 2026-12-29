#include <atomic>
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <sddl.h>
#include "windows_outputs.hpp"

extern "C" bool ps_local_session();
#include <algorithm>
#include <array>
#include <string>
#include <vector>

namespace {
struct Handle {
    HANDLE value{};
    Handle() = default;
    explicit Handle(HANDLE handle) : value(handle) {}
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    ~Handle() { if (value && value != INVALID_HANDLE_VALUE) CloseHandle(value); }
    explicit operator bool() const { return value && value != INVALID_HANDLE_VALUE; }
    HANDLE release() { HANDLE handle = value; value = nullptr; return handle; }
};

struct Attrs {
    LPPROC_THREAD_ATTRIBUTE_LIST value{};
    ~Attrs() { if (value) DeleteProcThreadAttributeList(value); }
};

using Stamp = unsigned long long;
constexpr DWORD data_rights = FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
constexpr auto budget_ms = 3000ULL;

Stamp creation(HANDLE process) {
    FILETIME birth{}, exited{}, kernel{}, user{};
    if (!GetProcessTimes(process, &birth, &exited, &kernel, &user)) return 0;
    return (Stamp(birth.dwHighDateTime) << 32) | birth.dwLowDateTime;
}

struct Principal {
    std::vector<BYTE> user, logon, integrity;
    LUID authentication{};
    DWORD session{};
    DWORD elevated{};
};

bool info(HANDLE token, TOKEN_INFORMATION_CLASS field, std::vector<BYTE>& data) {
    DWORD needed{};
    GetTokenInformation(token, field, nullptr, 0, &needed);
    if (!needed || needed > 65536) return false;
    data.resize(needed);
    return GetTokenInformation(token, field, data.data(), needed, &needed) != FALSE;
}

bool sid(PSID value, std::vector<BYTE>& bytes) {
    if (!value || !IsValidSid(value)) return false;
    bytes.resize(GetLengthSid(value));
    return CopySid(static_cast<DWORD>(bytes.size()), bytes.data(), value) != FALSE;
}

bool principal(HANDLE process, Principal& result) {
    Handle token;
    std::vector<BYTE> data;
    if (!OpenProcessToken(process, TOKEN_QUERY, &token.value) ||
        !info(token.value, TokenUser, data) ||
        !sid(reinterpret_cast<TOKEN_USER*>(data.data())->User.Sid, result.user) ||
        !info(token.value, TokenLogonSid, data)) return false;
    const auto* groups = reinterpret_cast<TOKEN_GROUPS*>(data.data());
    if (groups->GroupCount != 1 || (groups->Groups[0].Attributes & SE_GROUP_LOGON_ID) != SE_GROUP_LOGON_ID ||
        !sid(groups->Groups[0].Sid, result.logon) ||
        !info(token.value, TokenIntegrityLevel, data) ||
        !sid(reinterpret_cast<TOKEN_MANDATORY_LABEL*>(data.data())->Label.Sid, result.integrity)) return false;
    TOKEN_STATISTICS stats{};
    TOKEN_ELEVATION elevated{};
    DWORD wrote{};
    if (!GetTokenInformation(token.value, TokenStatistics, &stats, sizeof(stats), &wrote) ||
        !GetTokenInformation(token.value, TokenSessionId, &result.session, sizeof(result.session), &wrote) ||
        !GetTokenInformation(token.value, TokenElevation, &elevated, sizeof(elevated), &wrote)) return false;
    result.authentication = stats.AuthenticationId;
    result.elevated = elevated.TokenIsElevated;
    return true;
}

bool file_identity(HANDLE file, BY_HANDLE_FILE_INFORMATION& result) {
    return GetFileInformationByHandle(file, &result) &&
        !(result.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY));
}

bool image_identity(HANDLE process, BY_HANDLE_FILE_INFORMATION& result) {
    std::wstring image(32768, L'\0');
    DWORD len = static_cast<DWORD>(image.size());
    if (!QueryFullProcessImageNameW(process, 0, image.data(), &len)) return false;
    Handle file{CreateFileW(image.c_str(), FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING,
        FILE_FLAG_OPEN_REPARSE_POINT, nullptr)};
    return file && file_identity(file.value, result);
}

bool same_file(const BY_HANDLE_FILE_INFORMATION& a, const BY_HANDLE_FILE_INFORMATION& b) {
    return a.dwVolumeSerialNumber == b.dwVolumeSerialNumber &&
        a.nFileIndexHigh == b.nFileIndexHigh && a.nFileIndexLow == b.nFileIndexLow;
}

bool paired_image(HANDLE local, HANDLE peer, HANDLE pinned) {
    BY_HANDLE_FILE_INFORMATION a{}, b{}, expected{};
    return image_identity(local, a) && image_identity(peer, b) && same_file(a, b) &&
        (!pinned || (file_identity(pinned, expected) && same_file(a, expected)));
}

bool verify(HANDLE pipe, bool server, HANDLE peer, DWORD pid, Stamp birth, HANDLE pinned = nullptr) {
    ULONG actual{};
    DWORD local_session{}, remote_session{};
    const HANDLE local = GetCurrentProcess();
    if (!peer || !pid || !birth || WaitForSingleObject(peer, 0) != WAIT_TIMEOUT ||
        GetProcessId(peer) != pid || creation(peer) != birth ||
        !(server ? GetNamedPipeClientProcessId(pipe, &actual) : GetNamedPipeServerProcessId(pipe, &actual)) ||
        actual != pid || !ProcessIdToSessionId(pid, &remote_session) ||
        !ProcessIdToSessionId(GetCurrentProcessId(), &local_session) || remote_session != local_session ||
        !paired_image(local, peer, pinned)) return false;
    Principal one, two;
    return principal(local, one) && principal(peer, two) && one.user == two.user &&
        one.logon == two.logon && one.integrity == two.integrity && one.elevated == two.elevated &&
        one.session == local_session && two.session == remote_session &&
        one.authentication.HighPart == two.authentication.HighPart &&
        one.authentication.LowPart == two.authentication.LowPart &&
        WaitForSingleObject(peer, 0) == WAIT_TIMEOUT;
}

using Hello = std::array<BYTE, 72>;
Hello hello(const wchar_t* generation, const BYTE* build, BYTE role) {
    Hello frame{};
    const std::array<BYTE, 8> header{'P','S','V','I','E','W',1,role};
    std::copy(header.begin(), header.end(), frame.begin());
    for (size_t i = 0; i < 32; ++i) frame[8 + i] = static_cast<BYTE>(generation[i]);
    std::copy_n(build, 32, frame.begin() + 40);
    return frame;
}

bool console_session() {
    DWORD session{};
    return ProcessIdToSessionId(GetCurrentProcessId(), &session) &&
        WTSGetActiveConsoleSessionId() == session && !GetSystemMetrics(SM_REMOTESESSION);
}

std::wstring endpoint(const wchar_t* nonce, bool fixture = true, int role = 0) {
    std::wstring id(nonce);
    if (id.size() != 32 || id.find_first_not_of(L"0123456789abcdef") != std::wstring::npos) return {};
    return (role == 7 ? L"\\\\.\\pipe\\PresSense.private-holdout.fixture." : role == 6 ? L"\\\\.\\pipe\\PresSense.private-holdout.v1." : role == 5 ? L"\\\\.\\pipe\\PresSense.private-tune.fixture." : role == 4 ? L"\\\\.\\pipe\\PresSense.private-tune.v1." : role == 3 ? L"\\\\.\\pipe\\PresSense.private-health.fixture." : role == 2 ? L"\\\\.\\pipe\\PresSense.private-health.v1." : fixture ? L"\\\\.\\pipe\\PresSense.private-view.fixture." : L"\\\\.\\pipe\\PresSense.private-view.v1.") + id;
}

Handle listen(const std::wstring& name) {
    Principal owner;
    if (!principal(GetCurrentProcess(), owner)) return {};
    LPWSTR logon = nullptr;
    if (!ConvertSidToStringSidW(owner.logon.data(), &logon)) return {};
    const auto access = std::wstring(L"D:P(A;;0x00100083;;;") + logon + L")";
    LocalFree(logon);
    PSECURITY_DESCRIPTOR descriptor = nullptr;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(access.c_str(),
            SDDL_REVISION_1, &descriptor, nullptr)) return {};
    SECURITY_ATTRIBUTES security{sizeof(security), descriptor, FALSE};
    HANDLE result = CreateNamedPipeW(name.c_str(), PIPE_ACCESS_DUPLEX |
            FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1, 4096, 4096, 0, &security);
    LocalFree(descriptor);
    return Handle{result};
}

constexpr DWORD valid_remaining(Stamp deadline, Stamp now) {
    if (deadline <= now) return 0;
    const auto delta = deadline - now;
    return delta <= budget_ms ? static_cast<DWORD>(delta) : 0;
}

static_assert(valid_remaining(5, 6) == 0);
static_assert(valid_remaining(5, 5) == 0);
static_assert(valid_remaining(3005, 5) == 3000);
static_assert(valid_remaining(3006, 5) == 0);
static_assert(valid_remaining((1ULL << 32) + 100, 5) == 0);
static_assert(valid_remaining(~Stamp{0}, 5) == 0);

DWORD remaining(Stamp deadline) {
    return valid_remaining(deadline, GetTickCount64());
}

bool completed(HANDLE pipe, OVERLAPPED& operation, Stamp deadline, DWORD& size, HANDLE stop = nullptr) {
    HANDLE handles[] = {stop, operation.hEvent};
    const bool ready = stop ?
        WaitForMultipleObjects(2, handles, FALSE, remaining(deadline)) == WAIT_OBJECT_0 + 1 :
        WaitForSingleObject(operation.hEvent, remaining(deadline)) == WAIT_OBJECT_0;
    if (ready)
        return GetOverlappedResult(pipe, &operation, &size, FALSE) != FALSE;
    // The local pipe request has a stack-owned OVERLAPPED; wait for the kernel
    // cancellation completion before returning that storage.
    CancelIoEx(pipe, &operation);
    GetOverlappedResult(pipe, &operation, &size, TRUE);
    return false;
}

bool accept_pipe(HANDLE pipe, Stamp deadline, HANDLE stop = nullptr) {
    Handle event{CreateEventW(nullptr, TRUE, FALSE, nullptr)};
    if (!event || !remaining(deadline) || (stop && WaitForSingleObject(stop, 0) == WAIT_OBJECT_0)) return false;
    OVERLAPPED op{};
    op.hEvent = event.value;
    if (ConnectNamedPipe(pipe, &op)) return true;
    const auto error = GetLastError();
    DWORD ignored{};
    return error == ERROR_PIPE_CONNECTED || (error == ERROR_IO_PENDING && completed(pipe, op, deadline, ignored, stop));
}

bool transfer(HANDLE pipe, bool sending, BYTE* data, DWORD size, Stamp deadline) {
    while (size) {
        Handle event{CreateEventW(nullptr, TRUE, FALSE, nullptr)};
        if (!event || !remaining(deadline)) return false;
        OVERLAPPED op{};
        op.hEvent = event.value;
        DWORD count{};
        const bool sync = (sending ? WriteFile(pipe, data, size, &count, &op) :
            ReadFile(pipe, data, size, &count, &op)) != FALSE;
        if ((!sync && (GetLastError() != ERROR_IO_PENDING || !completed(pipe, op, deadline, count))) || !count) return false;
        data += count;
        size -= count;
    }
    return true;
}

bool receive_hello(HANDLE pipe, const Hello& expected, Stamp deadline) {
    Hello received{};
    return transfer(pipe, false, received.data(), static_cast<DWORD>(received.size()), deadline) &&
        received == expected;
}

// Internal fixtures: verify that an absent peer cancels cleanly and that
// an allowed logon-session client is not implicitly the expected process.
bool negative_cases(const std::wstring& name, HANDLE expected_child, DWORD pid, const Hello& valid) {
    auto idle = listen(name + L".idle");
    if (!idle || accept_pipe(idle.value, GetTickCount64() + 20)) return false;
    auto server = listen(name + L".stray");
    if (!server) return false;
    Handle stray{CreateFileW((name + L".stray").c_str(), data_rights, 0, nullptr, OPEN_EXISTING,
        FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, nullptr)};
    if (!stray || !accept_pipe(server.value, GetTickCount64() + 500)) return false;
    DWORD server_flags{}, client_flags{};
    const auto own_birth = creation(GetCurrentProcess());
    Handle wrong_file{CreateFileW(L".", FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE |
        FILE_SHARE_DELETE, nullptr, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, nullptr)};
    if (!wrong_file || verify(server.value, true, GetCurrentProcess(), GetCurrentProcessId(), own_birth, wrong_file.value))
        return false;
    if (!GetHandleInformation(server.value, &server_flags) ||
        !GetHandleInformation(stray.value, &client_flags) ||
        (server_flags & HANDLE_FLAG_INHERIT) || (client_flags & HANDLE_FLAG_INHERIT) ||
        !verify(server.value, true, GetCurrentProcess(), GetCurrentProcessId(), own_birth) ||
        verify(server.value, true, expected_child, pid, creation(expected_child)))
        return false;

    // An actually connected peer sends bad data and a truncated hello; neither
    // can reach status/data dispatch. The second read takes the real cancel path.
    auto malformed = valid;
    malformed[6] ^= 1;
    auto limit = GetTickCount64() + 100;
    if (!transfer(stray.value, true, malformed.data(), static_cast<DWORD>(malformed.size()), limit) ||
        receive_hello(server.value, valid, limit)) return false;
    limit = GetTickCount64() + 20;
    return transfer(stray.value, true, malformed.data(), 5, limit) &&
        !receive_hello(server.value, valid, limit);

}

bool bind_child(const wchar_t* exe, const wchar_t* nonce, HANDLE job, Stamp deadline, PROCESS_INFORMATION& process, unsigned mode = 0) {
    SIZE_T length{};
    InitializeProcThreadAttributeList(nullptr, 1, 0, &length);
    if (!length) return false;
    std::vector<BYTE> bytes(length);
    auto* raw = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(bytes.data());
    if (!InitializeProcThreadAttributeList(raw, 1, 0, &length)) return false;
    Attrs attrs{raw};
    if (!UpdateProcThreadAttribute(raw, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST, &job, sizeof(job), nullptr, nullptr))
        return false;
    auto argv = std::wstring(L"\"") + exe + (mode == 0 ? L"\" --internal-peer-proof-child " : mode == 1 ? L"\" --internal-named-readonly-view " : mode == 2 ? L"\" --internal-named-readonly-headless " : mode == 3 ? L"\" --internal-setup-health-worker " : mode == 4 ? L"\" --internal-setup-health-fixture " : mode == 5 ? L"\" --internal-exact-tune-worker " : mode == 6 ? L"\" --internal-exact-tune-fixture " : mode == 7 ? L"\" --internal-exact-holdout-worker " : L"\" --internal-exact-holdout-fixture ") +
        nonce + L" " + std::to_wstring(GetCurrentProcessId()) + L" " + std::to_wstring(creation(GetCurrentProcess())) + L" " + std::to_wstring(deadline);
    STARTUPINFOEXW details{};
    details.StartupInfo.cb = sizeof(details);
    details.lpAttributeList = raw;
    return CreateProcessW(exe, argv.data(), nullptr, nullptr, FALSE,
        EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW, nullptr, nullptr, &details.StartupInfo, &process) != FALSE;
}

bool pin_image(const wchar_t* exe, Handle& handle) {
    // A metadata-only open does not participate in Windows sharing checks.
    // Hold data-read access without write/delete sharing through peer admission.
    handle.value = CreateFileW(exe, FILE_READ_DATA | FILE_READ_ATTRIBUTES, FILE_SHARE_READ, nullptr,
        OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
    BY_HANDLE_FILE_INFORMATION info{};
    return handle && GetFileInformationByHandle(handle.value, &info) &&
        !(info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY));
}

bool pin_local_image(Handle& image) {
    std::wstring path(32768, L'\0');
    const auto length = GetModuleFileNameW(nullptr, path.data(), static_cast<DWORD>(path.size()));
    return length && length < path.size() && pin_image(path.c_str(), image);
}

bool live_scope(bool fixture) {
    // A console session is not necessarily unlocked. All application data
    // uses the stricter live check; no-device fixtures need only local console.
    return fixture ? console_session() : ps_local_session();
}

bool create_job(Handle& job) {
    job.value = CreateJobObjectW(nullptr, nullptr);
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    return job && SetInformationJobObject(job.value, JobObjectExtendedLimitInformation, &limits, sizeof(limits));
}

bool exchange(HANDLE pipe, bool server, const wchar_t* nonce, const BYTE* build, Stamp deadline) {
    auto outgoing = hello(nonce, build, server ? 0 : 1);
    const auto incoming_expected = hello(nonce, build, server ? 1 : 0);
    const auto put = [&] { return transfer(pipe, true, outgoing.data(), static_cast<DWORD>(outgoing.size()), deadline); };
    const auto get = [&] { return receive_hello(pipe, incoming_expected, deadline); };
    return server ? put() && get() : get() && put();
}

}

extern "C" DWORD ps_view_peer_parent_test(const wchar_t* exe, const wchar_t* nonce, const BYTE* build) noexcept {
    try {
        const auto name = endpoint(nonce);
        if (name.empty() || !console_session()) return 1;
        // While held, normal file replacement and write access to this image
        // are denied, including the interval before CreateProcess opens it.
        Handle image_guard{CreateFileW(exe, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, nullptr,
            OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, nullptr)};
        BY_HANDLE_FILE_INFORMATION image{};
        if (!image_guard || !GetFileInformationByHandle(image_guard.value, &image) ||
            (image.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY))) return 1;
        auto pipe = listen(name);
        if (!pipe) return 2;
        // Independent first-instance protection and local stray client check.
        if (auto second = listen(name); second) return 3;
        Handle job{CreateJobObjectW(nullptr, nullptr)};
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if (!job || !SetInformationJobObject(job.value, JobObjectExtendedLimitInformation, &limits, sizeof(limits)))
            return 4;
        PROCESS_INFORMATION process{};
        const auto deadline = GetTickCount64() + budget_ms;
        if (!bind_child(exe, nonce, job.value, deadline, process)) return 5;
        Handle child{process.hProcess}, thread{process.hThread};
        const auto birth = creation(child.value);
        if (!negative_cases(name, child.value, process.dwProcessId, hello(nonce, build, 0)) ||
            !accept_pipe(pipe.value, deadline)) return 6;
        if (verify(pipe.value, true, child.value, process.dwProcessId, birth + 1) ||
            verify(pipe.value, true, GetCurrentProcess(), GetCurrentProcessId(), creation(GetCurrentProcess()))) return 7;
        if (!verify(pipe.value, true, child.value, process.dwProcessId, birth, image_guard.value)) return 8;
        auto sent = hello(nonce, build, 0);
        if (!transfer(pipe.value, true, sent.data(), static_cast<DWORD>(sent.size()), deadline) ||
            !receive_hello(pipe.value, hello(nonce, build, 1), deadline) || !remaining(deadline)) return 9;
        if (WaitForSingleObject(child.value, remaining(deadline)) != WAIT_OBJECT_0) return 10;
        DWORD exit{};
        return GetExitCodeProcess(child.value, &exit) && exit == 0 ? 0 : 11;
    } catch (...) { return 12; }
}

extern "C" DWORD ps_view_peer_child_test(const wchar_t* nonce, DWORD pid, Stamp birth, Stamp deadline, const BYTE* build) noexcept {
    try {
        auto name = endpoint(nonce);
        if (name.empty() || !remaining(deadline) || !console_session()) return 1;
        Handle owner{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE, pid)};
        Handle pipe{CreateFileW(name.c_str(), data_rights, 0, nullptr, OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, nullptr)};
        Handle image;
        if (!owner || !pipe || !pin_local_image(image) ||
            verify(pipe.value, false, owner.value, pid, birth + 1, image.value) ||
            !verify(pipe.value, false, owner.value, pid, birth, image.value)) return 2;
        if (!receive_hello(pipe.value, hello(nonce, build, 0), deadline) ||
            !verify(pipe.value, false, owner.value, pid, birth, image.value) || !remaining(deadline)) return 3;
        auto reply = hello(nonce, build, 1);
        return transfer(pipe.value, true, reply.data(), static_cast<DWORD>(reply.size()), deadline) ? 0 : 4;
    } catch (...) { return 5; }
}

// Native operations used by the isolated named transport; all connect and I/O
// operations below are intended for supervised workers, not the owner pump.
extern "C" DWORD ps_view_named_launch(const wchar_t* exe, const wchar_t* nonce, HANDLE* process_out,
        HANDLE* job_out, HANDLE* pipe_out, HANDLE* image_out, Stamp* deadline_out, int role) noexcept {
    try {
        if (role < 0 || role > 7) return ERROR_INVALID_PARAMETER;
        const auto name = endpoint(nonce, false, role);
        Handle image, job;
        if (name.empty() || !live_scope((role & 1) != 0) || !pin_image(exe, image) || !create_job(job))
            return ERROR_ACCESS_DENIED;
        auto pipe = listen(name);
        if (!pipe) return ERROR_ACCESS_DENIED;
        PROCESS_INFORMATION launched{};
        const auto deadline = GetTickCount64() + budget_ms;
        if (!bind_child(exe, nonce, job.value, deadline, launched, role >= 2 ? static_cast<unsigned>(role + 1) : role == 1 ? 2 : 1)) return GetLastError();
        Handle process{launched.hProcess}, thread{launched.hThread};
        *process_out = process.release();
        *job_out = job.release();
        *pipe_out = pipe.release();
        *image_out = image.release();
        *deadline_out = deadline;
        return ERROR_SUCCESS;
    } catch (...) { return ERROR_NOT_ENOUGH_MEMORY; }
}

extern "C" BOOL ps_view_named_accept(HANDLE pipe, HANDLE child, HANDLE image, HANDLE stop, const wchar_t* nonce,
        const BYTE* build, Stamp deadline, int role) noexcept {
    try {
        if (role < 0 || role > 7) return FALSE;
        const auto pid = GetProcessId(child);
        const auto birth = creation(child);
        return remaining(deadline) && live_scope((role & 1) != 0) && accept_pipe(pipe, deadline, stop) &&
            verify(pipe, true, child, pid, birth, image) && exchange(pipe, true, nonce, build, deadline) &&
            verify(pipe, true, child, pid, birth, image) && live_scope((role & 1) != 0) && remaining(deadline) &&
            WaitForSingleObject(stop, 0) == WAIT_TIMEOUT;
    } catch (...) { return FALSE; }
}

// A Health worker has no concurrent pipe reader during native serial I/O.
extern "C" BOOL ps_view_health_scope(HANDLE pipe, HANDLE owner, BOOL granted) noexcept {
    DWORD buffered{};
    return WaitForSingleObject(owner, 0) == WAIT_TIMEOUT && ps_local_session() &&
        PeekNamedPipe(pipe, nullptr, 0, nullptr, &buffered, nullptr) &&
        (!granted || buffered == 0);
}

extern "C" BOOL ps_view_named_connect(const wchar_t* nonce, DWORD pid, Stamp birth, Stamp deadline,
        const BYTE* build, HANDLE* pipe_out, HANDLE* owner_out, int role) noexcept {
    try {
        if (role < 0 || role > 7) return FALSE;
        const auto name = endpoint(nonce, false, role);
        if (name.empty() || !remaining(deadline) || !live_scope((role & 1) != 0)) return FALSE;
        Handle image;
        if (!pin_local_image(image)) return FALSE;
        Handle owner{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE, pid)};
        Handle pipe{CreateFileW(name.c_str(), data_rights, 0, nullptr, OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, nullptr)};
        if (!owner || !pipe || !verify(pipe.value, false, owner.value, pid, birth, image.value) ||
            !exchange(pipe.value, false, nonce, build, deadline) ||
            !verify(pipe.value, false, owner.value, pid, birth, image.value) ||
            !live_scope((role & 1) != 0) || !remaining(deadline))
            return FALSE;
        *pipe_out = pipe.release();
        *owner_out = owner.release();
        return TRUE;
    } catch (...) { return FALSE; }
}

extern "C" HANDLE ps_view_make_stop() noexcept { return CreateEventW(nullptr, TRUE, FALSE, nullptr); }
extern "C" void ps_view_signal_stop(HANDLE stop) noexcept { SetEvent(stop); }

extern "C" BOOL ps_view_named_terminate_job(HANDLE job) noexcept {
    return TerminateJobObject(job, ERROR_OPERATION_ABORTED);
}

extern "C" BOOL ps_view_named_job_empty(HANDLE job) noexcept {
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION counts{};
    return QueryInformationJobObject(job, JobObjectBasicAccountingInformation, &counts, sizeof(counts), nullptr)
        && counts.ActiveProcesses == 0;
}

extern "C" Stamp ps_view_named_now() noexcept { return GetTickCount64(); }

extern "C" DWORD ps_view_named_io(HANDLE pipe, HANDLE stop, BOOL sending, const BYTE* data,
        DWORD size, DWORD* count, Stamp deadline) noexcept {
    const auto expired = [&] { return deadline && GetTickCount64() >= deadline; };
    if (expired()) return ERROR_TIMEOUT;
    if (!size || size > 4096 || WaitForSingleObject(stop, 0) == WAIT_OBJECT_0)
        return ERROR_OPERATION_ABORTED;
    Handle event{CreateEventW(nullptr, TRUE, FALSE, nullptr)};
    if (!event) return GetLastError();
    OVERLAPPED op{};
    op.hEvent = event.value;
    if (sending ? WriteFile(pipe, data, size, count, &op) : ReadFile(pipe, const_cast<BYTE*>(data), size, count, &op))
        return expired() ? ERROR_TIMEOUT : sending && *count != size ? ERROR_WRITE_FAULT : ERROR_SUCCESS;
    auto error = GetLastError();
    if (error != ERROR_IO_PENDING) return error;
    HANDLE wait[] = {stop, event.value};
    // Idle read sleeps in kernel. Write is bounded even in a live session; a
    // renderer wedged with a full buffer must be disconnected, not accumulate.
    const Stamp now = GetTickCount64();
    const DWORD ordinary = sending ? 3000u : INFINITE;
    const DWORD wait_ms = !deadline ? ordinary : now >= deadline ? 0
        : static_cast<DWORD>((std::min)(static_cast<Stamp>(ordinary), deadline - now));
    const auto waited = WaitForMultipleObjects(2, wait, FALSE, wait_ms);
    if (waited == WAIT_OBJECT_0 + 1) {
        if (!GetOverlappedResult(pipe, &op, count, FALSE)) return GetLastError();
        return expired() ? ERROR_TIMEOUT : sending && *count != size ? ERROR_WRITE_FAULT : ERROR_SUCCESS;
    }
    error = waited == WAIT_TIMEOUT ? ERROR_TIMEOUT : ERROR_OPERATION_ABORTED;
    CancelIoEx(pipe, &op);
    GetOverlappedResult(pipe, &op, count, TRUE);
    return error;
}

// Top-level hidden receiver: WM_DISPLAYCHANGE is broadcast to windows,
// not to message-only windows, and may reach the WndProc without PeekMessage.
namespace {
// Epoch is process-wide so a worker must observe the real owner WndProc
// publication. Only wake routing is thread-local.
std::atomic<unsigned long long> profile_topology{1};
thread_local UINT profile_topology_wake = 0;

void publish_profile_topology() noexcept {
    profile_topology.fetch_add(1, std::memory_order_acq_rel);
}

LRESULT CALLBACK profile_topology_proc(HWND window, UINT message, WPARAM w, LPARAM l) {
    if (message == WM_DISPLAYCHANGE && profile_topology_wake) {
        publish_profile_topology();
        PostThreadMessageW(GetCurrentThreadId(), profile_topology_wake, 0, 0);
    }
    return DefWindowProcW(window, message, w, l);
}
}

extern "C" HWND ps_view_topology_open(UINT wake) {
    if (profile_topology_wake || !wake) return nullptr;
    const auto module = GetModuleHandleW(nullptr);
    constexpr wchar_t name[] = L"PresSense.ProfileTopology";
    WNDCLASSW cls{};
    cls.lpfnWndProc = profile_topology_proc;
    cls.hInstance = module;
    cls.lpszClassName = name;
    if (!RegisterClassW(&cls) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return nullptr;
    auto hwnd = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, name, L"", WS_POPUP,
                                0, 0, 0, 0, nullptr, nullptr, module, nullptr);
    if (hwnd) profile_topology_wake = wake;
    return hwnd;
}

extern "C" unsigned long long ps_view_topology_epoch() {
    return profile_topology.load(std::memory_order_acquire);
}

// Only a Rust unit test references this no-window hook. It exercises the
// very same publication as the real owner WndProc, across actual threads.
extern "C" void ps_view_topology_fixture_publish() { publish_profile_topology(); }

extern "C" void ps_view_topology_close(HWND window) {
    profile_topology_wake = 0;
    publish_profile_topology();
    DestroyWindow(window);
}

// Record current active route identities, not friendly names. The caller
// holds this evidence inside the owner; never put these paths on the UI pipe.
struct ViewDisplayPath {
    wchar_t source[32];
    wchar_t target[128];
    uint32_t width, height, refresh_numerator, refresh_denominator, flags;
};

extern "C" size_t ps_view_active_display_paths(ViewDisplayPath* out, size_t capacity, int check_blackout) noexcept {
    if (!out || !capacity || !ps_local_session()) return 0;
    try {
        const auto outputs = pressense::active_outputs();
        if (outputs.empty() || outputs.size() > capacity) return 0;
        for (size_t i = 0; i < outputs.size(); ++i) {
            const auto& input = outputs[i];
            auto& dst = out[i];
            if (input.source.empty() || input.source.size() >= std::size(dst.source) ||
                input.path.empty() || input.path.size() >= std::size(dst.target) || !input.available ||
                !input.active_size.cx || !input.active_size.cy || !input.configured_rate.Denominator) return 0;
            dst = {};
            std::copy(input.source.begin(), input.source.end(), dst.source);
            std::copy(input.path.begin(), input.path.end(), dst.target);
            dst.width = input.active_size.cx;
            dst.height = input.active_size.cy;
            dst.refresh_numerator = input.configured_rate.Numerator;
            dst.refresh_denominator = input.configured_rate.Denominator;
            dst.flags = (input.cloned ? 1u : 0u) | (input.color_known ? 2u : 0u) | (input.known_sdr ? 4u : 0u);
            if (check_blackout) {
                try {
                    (void)pressense::software_blackout_route(input.path, outputs);
                    dst.flags |= 8u;
                } catch (...) {
                    // Readable target, but cannot currently host software blackout.
                }
            }
        }
        return outputs.size();
    } catch (...) {
        return 0;
    }
}

extern "C" int ps_view_file_identity(HANDLE file, uint64_t* identity) noexcept {
    BY_HANDLE_FILE_INFORMATION facts{};
    if (!identity || !GetFileInformationByHandle(file, &facts) ||
        (facts.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) return 0;
    identity[0] = facts.dwVolumeSerialNumber;
    identity[1] = (static_cast<uint64_t>(facts.nFileIndexHigh) << 32) | facts.nFileIndexLow;
    return 1;
}


// A suspended start lets the caller recheck foreground before permitting the
// helper thread to execute. The private job contains it and all descendants
// from creation, including on owner crash before resume.
extern "C" bool ps_view_camera_launch(const wchar_t* exe, const wchar_t* id,
                                      unsigned away, unsigned returning,
                                      HANDLE* process, HANDLE* thread, HANDLE* lifetime) noexcept {
    try {
        if (!exe || !id || !process || !thread || !lifetime ||
            away < 1 || away > 100 || returning < 1 || returning > 100) return false;
        const std::wstring device(id);
        if (device.size() != 64 || !std::all_of(device.begin(), device.end(), [](wchar_t value) {
            return (value >= L'0' && value <= L'9') || (value >= L'a' && value <= L'f');
        })) return false;
        Handle job{CreateJobObjectW(nullptr, nullptr)};
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
        policy.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if (!job || !SetInformationJobObject(job.value, JobObjectExtendedLimitInformation, &policy, sizeof(policy)))
            return false;
        SECURITY_ATTRIBUTES inherit{sizeof(SECURITY_ATTRIBUTES), nullptr, TRUE};
        Handle sink{CreateFileW(L"NUL", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                                &inherit, OPEN_EXISTING, 0, nullptr)};
        if (!sink) return false;
        SIZE_T length{};
        InitializeProcThreadAttributeList(nullptr, 2, 0, &length);
        if (!length) return false;
        std::vector<BYTE> storage(length);
        auto* raw = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.data());
        if (!InitializeProcThreadAttributeList(raw, 2, 0, &length)) return false;
        Attrs attrs{raw};
        if (!UpdateProcThreadAttribute(raw, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST, &job.value,
                                       sizeof(job.value), nullptr, nullptr) ||
            !UpdateProcThreadAttribute(raw, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &sink.value,
                                       sizeof(sink.value), nullptr, nullptr)) return false;
        auto command = std::wstring(L"\"") + exe + L"\" camera-test " + device + L" " +
            std::to_wstring(away) + L" " + std::to_wstring(returning);
        STARTUPINFOEXW startup{};
        startup.StartupInfo.cb = sizeof(startup);
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = startup.StartupInfo.hStdOutput = startup.StartupInfo.hStdError = sink.value;
        startup.lpAttributeList = raw;
        PROCESS_INFORMATION child{};
        if (!CreateProcessW(exe, command.data(), nullptr, nullptr, TRUE,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_SUSPENDED,
            nullptr, nullptr, &startup.StartupInfo, &child)) return false;
        *process = child.hProcess;
        *thread = child.hThread;
        *lifetime = job.release();
        return true;
    } catch (...) { return false; }
}


extern "C" unsigned ps_view_camera_tree_count(HANDLE job) noexcept {
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting{};
    if (!QueryInformationJobObject(job, JobObjectBasicAccountingInformation,
                                   &accounting, sizeof(accounting), nullptr)) return static_cast<unsigned>(-1);
    return accounting.ActiveProcesses;
}

extern "C" void ps_view_camera_terminate(HANDLE job) noexcept {
    TerminateJobObject(job, 1);
}
