#include "update_launcher_ingress_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#if defined(PRESSENSE_PRIVATE_ROLE6_READINESS_ENTRY)
namespace pressense::bootstrap { int run_role6_protected_readiness_entry_once() noexcept; }
#endif
#if defined(PRESSENSE_PRIVATE_ROLE6_LOGICAL_TERMINAL)
#include "update_role6_logical_terminal_windows.hpp"
#endif
int WINAPI wWinMain(HINSTANCE, HINSTANCE, PWSTR command, int) {
    // No token conversion. The independently provisioned user-local launcher
    // is already a standard interactive process; elevated/low/service deny.
    if (!command || *command || !pressense::bootstrap::standard_interactive_token())
        return static_cast<int>(pressense::bootstrap::LauncherExit::denied);
#if defined(PRESSENSE_PRIVATE_ROLE6_READINESS_ENTRY)
    return pressense::bootstrap::run_role6_protected_readiness_entry_once();
#elif defined(PRESSENSE_PRIVATE_ROLE6_LOGICAL_TERMINAL)
    return pressense::bootstrap::consume_role6_logical_terminal_once();
#else
    return pressense::bootstrap::run_managed_launcher();
#endif
}
