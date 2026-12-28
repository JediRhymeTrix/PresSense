#include "update_launcher_ingress_windows.hpp"
#include <windows.h>
#include <array>
#include <cstddef>

namespace {
bool standard_interactive_token() noexcept {
    struct TokenHandle { HANDLE raw; ~TokenHandle() { CloseHandle(raw); } };
    HANDLE impersonation{};
    if (OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, &impersonation)) {
        CloseHandle(impersonation);
        return false;
    }
    if (GetLastError() != ERROR_NO_TOKEN) return false;
    HANDLE raw{};
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw)) return false;
    const TokenHandle token{raw};
    TOKEN_ELEVATION elevation{};
    DWORD returned{};
    if (!GetTokenInformation(raw, TokenElevation, &elevation, sizeof(elevation), &returned)
        || returned != sizeof(elevation) || elevation.TokenIsElevated) return false;
    alignas(TOKEN_MANDATORY_LABEL) std::array<std::byte, 128> label{};
    if (!GetTokenInformation(raw, TokenIntegrityLevel, label.data(),
        static_cast<DWORD>(label.size()), &returned)
        || returned < sizeof(TOKEN_MANDATORY_LABEL)) return false;
    const auto sid = reinterpret_cast<const TOKEN_MANDATORY_LABEL*>(label.data())->Label.Sid;
    if (!sid || !IsValidSid(sid) || *GetSidSubAuthorityCount(sid) != 1
        || *GetSidSubAuthority(sid, 0) != SECURITY_MANDATORY_MEDIUM_RID) return false;
    SID_IDENTIFIER_AUTHORITY authority = SECURITY_MANDATORY_LABEL_AUTHORITY;
    const auto* observed = GetSidIdentifierAuthority(sid);
    for (std::size_t i = 0; i < sizeof(authority.Value); ++i)
        if (observed->Value[i] != authority.Value[i]) return false;
    alignas(DWORD) std::array<std::byte, SECURITY_MAX_SID_SIZE> interactive{};
    DWORD length = static_cast<DWORD>(interactive.size());
    BOOL member{};
    return CreateWellKnownSid(WinInteractiveSid, nullptr, interactive.data(), &length)
        && CheckTokenMembership(nullptr, interactive.data(), &member) && member;
}
}

int WINAPI wWinMain(HINSTANCE, HINSTANCE, PWSTR command, int) {
    // No token conversion. The independently provisioned user-local launcher
    // is already a standard interactive process; elevated/low/service deny.
    if (!command || *command || !standard_interactive_token())
        return static_cast<int>(pressense::bootstrap::LauncherExit::denied);
    return pressense::bootstrap::run_managed_launcher();
}
