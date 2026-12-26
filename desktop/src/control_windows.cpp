#define NOMINMAX
#include "windows_request.hpp"
#include <array>
#include <string>
#include <sddl.h>

namespace {
struct Handle {
    HANDLE value = nullptr;
    ~Handle() { if (value && value != INVALID_HANDLE_VALUE) CloseHandle(value); }
};

std::wstring identity(HANDLE process) {
    Handle token;
    alignas(TOKEN_USER) std::array<BYTE, 1024> bytes{};
    DWORD size = 0;
    LPWSTR sid = nullptr;
    if (!OpenProcessToken(process, TOKEN_QUERY, &token.value) ||
        !GetTokenInformation(token.value, TokenUser, bytes.data(), DWORD(bytes.size()), &size) ||
        !ConvertSidToStringSidW(reinterpret_cast<TOKEN_USER*>(bytes.data())->User.Sid, &sid)) return {};
    TOKEN_ELEVATION elevation{};
    bool checked = GetTokenInformation(token.value, TokenElevation, &elevation, sizeof(elevation), &size);
    std::wstring value = checked && !elevation.TokenIsElevated ? sid : L"";
    LocalFree(sid);
    return value;
}

// Resolve the launch folder independently. A directory alias can reach the
// same package, but an executable redirect must never choose another package.
std::wstring normalized_path(const wchar_t* path, bool directory) {
    Handle file{CreateFileW(path, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING,
        directory ? FILE_FLAG_BACKUP_SEMANTICS : FILE_FLAG_OPEN_REPARSE_POINT, nullptr)};
    if (file.value == INVALID_HANDLE_VALUE) return {};
    BY_HANDLE_FILE_INFORMATION info{};
    if (!GetFileInformationByHandle(file.value, &info) ||
        ((info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) != directory ||
        (!directory && (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT))) return {};
    std::wstring name(32768, L'\0');
    const DWORD count = GetFinalPathNameByHandleW(file.value, name.data(),
        static_cast<DWORD>(name.size()), FILE_NAME_NORMALIZED | VOLUME_NAME_DOS);
    if (!count || count >= name.size()) return {};
    name.resize(count);
    return name;
}

std::wstring package_directory(std::wstring image, const wchar_t* expected) {
    const auto slash = image.find_last_of(L'\\');
    if (slash == std::wstring::npos) return {};
    // Extended paths do not normalize a trailing dot. Keep the separator
    // for drive roots (including extended drive paths), not ordinary folders.
    const bool drive_root = slash > 0 && image[slash - 1] == L':';
    auto parent = normalized_path(image.substr(0, slash + (drive_root ? 1 : 0)).c_str(), true);
    if (parent.empty()) return {};
    if (parent.back() != L'\\') parent += L'\\';
    if (normalized_path(image.c_str(), false) != parent + expected) return {};
    return parent;
}

std::wstring local_directory(const wchar_t* expected) {
    wchar_t path[32768];
    const DWORD count = GetModuleFileNameW(nullptr, path, DWORD(std::size(path)));
    if (!count || count >= std::size(path)) return {};
    return package_directory(path, expected);
}

std::wstring endpoint(const wchar_t* expected) {
    DWORD session;
    auto sid = identity(GetCurrentProcess());
    if (sid.empty() || !ProcessIdToSessionId(GetCurrentProcessId(), &session)) return {};
    // Separate portable installations. This discriminator is not authentication.
    const auto directory = local_directory(expected);
    if (directory.empty()) return {};
    unsigned long long scope = 14695981039346656037ULL;
    for (wchar_t c : directory) scope = (scope ^ c) * 1099511628211ULL;
    return L"\\\\.\\pipe\\PresSense.control.v1." + sid + L"." + std::to_wstring(session) + L"." + std::to_wstring(scope);
}

bool paired(HANDLE pipe, bool server) {
    ULONG pid = 0;
    DWORD session, peer;
    if (!(server ? GetNamedPipeClientProcessId(pipe, &pid) : GetNamedPipeServerProcessId(pipe, &pid)) ||
        !ProcessIdToSessionId(GetCurrentProcessId(), &session) ||
        !ProcessIdToSessionId(pid, &peer) || peer != session) return false;
    Handle other{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid)};
    auto sid = identity(GetCurrentProcess());
    if (!other.value || sid.empty() || identity(other.value) != sid) return false;
    wchar_t remote[32768];
    DWORD len = DWORD(std::size(remote));
    if (!QueryFullProcessImageNameW(other.value, 0, remote, &len)) return false;
    const auto directory = local_directory(server ? L"pressense-desktop.exe" : L"pressensectl.exe");
    return !directory.empty() &&
        package_directory(remote, server ? L"pressensectl.exe" : L"pressense-desktop.exe") == directory;
}
}

extern "C" bool ps_local_session() {
    DWORD id = 0;
    return ProcessIdToSessionId(GetCurrentProcessId(), &id) && WTSGetActiveConsoleSessionId() == id
        && !GetSystemMetrics(SM_REMOTESESSION) && pressense::session_available(false);
}

extern "C" bool ps_display_request(bool on) {
    static thread_local pressense::NativeRequest request(PowerRequestDisplayRequired, L"PresSense timed display request");
    return (!on || ps_local_session()) && request.set(on);
}

extern "C" HANDLE ps_listen() {
    auto name = endpoint(L"pressense-desktop.exe");
    if (name.empty()) return INVALID_HANDLE_VALUE;
    const auto sid = identity(GetCurrentProcess());
    if (sid.empty()) return INVALID_HANDLE_VALUE;
    const auto dacl = L"D:P(A;;GA;;;" + sid + L")";
    PSECURITY_DESCRIPTOR descriptor = nullptr;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(dacl.c_str(), SDDL_REVISION_1,
                                                             &descriptor, nullptr)) return INVALID_HANDLE_VALUE;
    SECURITY_ATTRIBUTES access{sizeof(SECURITY_ATTRIBUTES), descriptor, FALSE};
    auto pipe = CreateNamedPipeW(name.c_str(), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
        PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1, 65536, 4096, 500, &access);
    LocalFree(descriptor);
    return pipe;
}

extern "C" bool ps_connected(HANDLE pipe) {
    DWORD size = 0;
    return PeekNamedPipe(pipe, nullptr, 0, nullptr, &size, nullptr) != FALSE;
}

extern "C" HANDLE ps_connect() {
    auto name = endpoint(L"pressensectl.exe");
    if (name.empty()) return INVALID_HANDLE_VALUE;
    auto connect = [&] {
        return CreateFileW(name.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
            OPEN_EXISTING, SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, nullptr);
    };
    HANDLE pipe = connect();
    if (pipe == INVALID_HANDLE_VALUE && GetLastError() == ERROR_PIPE_BUSY &&
        WaitNamedPipeW(name.c_str(), 500)) pipe = connect();
    if (pipe == INVALID_HANDLE_VALUE) return pipe;
    if (paired(pipe, false)) return pipe;
    CloseHandle(pipe);
    return INVALID_HANDLE_VALUE;
}

extern "C" bool ps_accept(HANDLE pipe) {
    static thread_local bool first = true;
    if (!first) DisconnectNamedPipe(pipe);
    first = false;
    return (ConnectNamedPipe(pipe, nullptr) || GetLastError() == ERROR_PIPE_CONNECTED) && paired(pipe, true);
}

extern "C" DWORD ps_read(HANDLE pipe, BYTE* data, DWORD cap, DWORD timeout) {
    auto start = GetTickCount64();
    do {
        DWORD size = 0;
        if (!PeekNamedPipe(pipe, nullptr, 0, nullptr, &size, nullptr) || size > cap) return 0;
        if (size) {
            DWORD got = 0;
            return ReadFile(pipe, data, cap, &got, nullptr) ? got : 0;
        }
        Sleep(10);
    } while (GetTickCount64() - start < timeout);
    return 0;
}

extern "C" bool ps_send(HANDLE pipe, const BYTE* data, DWORD size) {
    DWORD sent = 0;
    return size <= 32768 && WriteFile(pipe, data, size, &sent, nullptr) && sent == size;
}

extern "C" void ps_close(HANDLE pipe) { CloseHandle(pipe); }
