#pragma once

#include <algorithm>
#include <array>
#include <string_view>
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

namespace pressense::developer {

inline constexpr std::wstring_view revoke_prefix = L"Local\\PresSense.Developer.Revoke.";
inline constexpr std::size_t revoke_nonce_size = 32;

[[nodiscard]] constexpr bool valid_revoke_nonce(std::wstring_view nonce) noexcept {
    return nonce.size() == revoke_nonce_size && std::all_of(nonce.begin(), nonce.end(), [](wchar_t c) {
        return (c >= L'0' && c <= L'9') || (c >= L'a' && c <= L'f');
    });
}

// The environment value names only a revoke capability. It cannot grant
// access, configure an endpoint, change a display or accept a scope.
[[nodiscard]] inline HANDLE open_live_revoke_event() noexcept {
    std::array<wchar_t, revoke_nonce_size + 1> nonce{};
    const auto count = GetEnvironmentVariableW(L"PRESSENSE_DEVELOPER_REVOKE_NONCE", nonce.data(),
                                              static_cast<DWORD>(nonce.size()));
    if (count != revoke_nonce_size || !valid_revoke_nonce({nonce.data(), revoke_nonce_size})) return nullptr;
    std::array<wchar_t, revoke_prefix.size() + revoke_nonce_size + 1> name{};
    std::copy(revoke_prefix.begin(), revoke_prefix.end(), name.begin());
    std::copy_n(nonce.begin(), revoke_nonce_size, name.begin() + revoke_prefix.size());
    return OpenEventW(SYNCHRONIZE, FALSE, name.data());
}

} // namespace pressense::developer

