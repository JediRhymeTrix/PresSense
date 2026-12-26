// Exercise the private endpoint decision directly. An absent server alone
// would give the same console error even if the elevation guard regressed.
#include "../desktop/src/control_windows.cpp"
#include <iostream>

int main() {
    TOKEN_ELEVATION state{};
    DWORD bytes = 0;
    if (!GetTokenInformation(GetCurrentProcessToken(), TokenElevation, &state, sizeof(state), &bytes)
        || bytes != sizeof(state)) {
        std::cerr << "Cannot determine the Windows control test token elevation.\n";
        return 1;
    }
    const bool elevated = state.TokenIsElevated != 0;
    if (identity(GetCurrentProcess()).empty() != elevated || endpoint().empty() != elevated) {
        std::cerr << "Control identity or endpoint disagrees with Windows token elevation.\n";
        return 1;
    }
    if (elevated && (ps_listen() != INVALID_HANDLE_VALUE || ps_connect() != INVALID_HANDLE_VALUE)) {
        std::cerr << "Elevated Windows control transport was not rejected.\n";
        return 1;
    }
    std::cout << (elevated ? "elevated" : "standard") << '\n';
}
