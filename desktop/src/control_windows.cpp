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

std::wstring endpoint() {
    DWORD session;
    auto sid = identity(GetCurrentProcess());
    if (sid.empty() || !ProcessIdToSessionId(GetCurrentProcessId(), &session)) return {};
    // Separate portable installations. This discriminator is not authentication.
    wchar_t path[32768];
    DWORD length = GetModuleFileNameW(nullptr, path, DWORD(std::size(path)));
    if (!length || length >= std::size(path)) return {};
    std::wstring directory(path);
    directory.resize(directory.find_last_of(L'\\'));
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
    wchar_t path[32768], remote[32768];
    DWORD len = DWORD(std::size(remote));
    DWORD count = GetModuleFileNameW(nullptr, path, DWORD(std::size(path)));
    if (!count || count >= std::size(path) ||
        !QueryFullProcessImageNameW(other.value, 0, remote, &len)) return false;
    std::wstring here(path);
    auto expected = here.substr(0, here.find_last_of(L'\\') + 1) +
        (server ? L"pressensectl.exe" : L"pressense-desktop.exe");
    return CompareStringOrdinal(expected.c_str(), -1, remote, -1, FALSE) == CSTR_EQUAL;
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
    auto name = endpoint();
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
    auto name = endpoint();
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
