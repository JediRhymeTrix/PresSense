#include "update_first_supplier_windows.hpp"
#include "update_standard_interactive_windows.hpp"

#include <utility>

namespace pressense::bootstrap {
namespace {
bool inherited(HANDLE handle) noexcept {
    DWORD flags{};
    return handle && handle != INVALID_HANDLE_VALUE &&
        GetHandleInformation(handle, &flags) && (flags & HANDLE_FLAG_INHERIT);
}
bool peer_pipe(HANDLE handle, DWORD issuer) noexcept {
    ULONG server{};
    return inherited(handle) && GetFileType(handle) == FILE_TYPE_PIPE &&
        GetNamedPipeServerProcessId(handle, &server) && server == issuer;
}
}

FirstStartupIntake stage_measured_first_from_native_entry() noexcept {
    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    GetStartupInfoW(&startup);
    if (!(startup.dwFlags & STARTF_USESTDHANDLES) ||
        !startup.hStdError || startup.hStdError == INVALID_HANDLE_VALUE)
        return FirstStartupIntake::ordinary;
    // An ordinary console/redirected stderr is not a process handle.
    const auto issuer = GetProcessId(startup.hStdError);
    if (!issuer) return FirstStartupIntake::ordinary;

    const auto self = GetCurrentProcess();
    constexpr DWORD query = PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE;
    FirstInheritedTransport peer;
    peer.identity.pid = issuer;
    DWORD session{};
    FILETIME created{}, exited{}, kernel{}, user{};
    if (!standard_interactive_token() || issuer == GetCurrentProcessId() ||
        !inherited(startup.hStdError) ||
        startup.hStdInput == startup.hStdOutput ||
        startup.hStdInput == startup.hStdError || startup.hStdOutput == startup.hStdError ||
        !peer_pipe(startup.hStdInput, issuer) || !peer_pipe(startup.hStdOutput, issuer) ||
        !ProcessIdToSessionId(issuer, &peer.identity.session) || !peer.identity.session ||
        !ProcessIdToSessionId(GetCurrentProcessId(), &session) || session != peer.identity.session ||
        !DuplicateHandle(self, startup.hStdError, self, &peer.exact_issuer.value, query, FALSE, 0) ||
        GetProcessId(peer.exact_issuer.value) != issuer ||
        WaitForSingleObject(peer.exact_issuer.value, 0) != WAIT_TIMEOUT ||
        !GetProcessTimes(peer.exact_issuer.value, &created, &exited, &kernel, &user))
        return FirstStartupIntake::denied;
    peer.identity.creation = (static_cast<std::uint64_t>(created.dwHighDateTime) << 32) |
        static_cast<std::uint64_t>(created.dwLowDateTime);
    if (!peer.identity.creation) return FirstStartupIntake::denied;
    peer.input = startup.hStdInput;
    peer.output = startup.hStdOutput;

    auto supply = acquire_measured_first_startup(peer);
    if (!supply || !supply->original || !supply->current || !supply->continuation ||
        supply->inputs.expected_issuer != peer.identity ||
        supply->inputs.issuer_tools.corroborate_inherited(
            peer.exact_issuer.value, Role::launcher, session) != peer.identity ||
        WaitForSingleObject(peer.exact_issuer.value, 0) != WAIT_TIMEOUT)
        return FirstStartupIntake::denied;
    return publish_measured_first_launcher(std::move(supply->inputs), supply->current,
        supply->continuation, std::move(supply->original))
        ? FirstStartupIntake::staged : FirstStartupIntake::denied;
}
}
