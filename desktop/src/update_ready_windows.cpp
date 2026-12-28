#include "update_ready_windows.hpp"
#include <bcrypt.h>
#include <algorithm>
#include <cstring>

namespace pressense::bootstrap {
namespace {
using Wire = std::array<unsigned char, 193>;
constexpr std::array<unsigned char, 8> magic{'P','S','A','R','M','0','0','1'};
bool nonzero(const Digest& value) noexcept {
    return std::any_of(value.begin(), value.end(), [](auto b) { return b != 0; });
}
void put(Wire& wire, size_t at, std::uint64_t value, unsigned count) noexcept {
    for (unsigned i = 0; i != count; ++i) wire[at+i] = static_cast<unsigned char>(value >> (i*8));
}
#ifdef PRESSENSE_READY_INERT_FIXTURE
std::uint64_t get(const Wire& wire, size_t at, unsigned count) noexcept {
    std::uint64_t out{};
    for (unsigned i = 0; i != count; ++i) out |= static_cast<std::uint64_t>(wire[at+i]) << (i*8);
    return out;
}
#endif
bool same(const ChildIdentity& a, const ChildIdentity& b) noexcept {
    return a.pid == b.pid && a.session == b.session && a.creation == b.creation;
}
bool write_exact(HANDLE handle, const Wire& wire) noexcept {
    DWORD written{};
    return WriteFile(handle, wire.data(), static_cast<DWORD>(wire.size()), &written, nullptr)
        && written == wire.size();
}
}
std::optional<ReadyPipe> ReadyPipe::create() noexcept {
    ReadyPipe pipes;
    SECURITY_ATTRIBUTES inheritable{sizeof(inheritable), nullptr, TRUE};
    HANDLE read{}, write{};
    if (!CreatePipe(&read, &write, &inheritable, 4096)) return {};
    pipes.input_child_ = Handle(read);
    pipes.input_ = Handle(write);
    if (!SetHandleInformation(write, HANDLE_FLAG_INHERIT, 0)
        || !CreatePipe(&read, &write, &inheritable, 4096)) return {};
    pipes.output_ = Handle(read);
    pipes.output_child_ = Handle(write);
    if (!SetHandleInformation(read, HANDLE_FLAG_INHERIT, 0)) return {};
    return pipes;
}

std::optional<ReadyObservation> ReadyPipe::observe(const HeldInstallation& held, const PROCESS_INFORMATION& process,
    HANDLE job, DWORD session, const ReadyScope& scope, std::uint64_t cutoff,
    ReadyCurrent current, void* context) noexcept {
    if (used_) return {};
    used_ = true;
    input_child_ = Handle{};
    output_child_ = Handle{};
    if (!current || !nonzero(scope.install) || !nonzero(scope.slot) || !nonzero(scope.build)
        || !nonzero(scope.profile) || !scope.consent) return {};
    const auto started = GetTickCount64();
    if (cutoff <= started || cutoff - started > 5000) return {};
    const auto allowed = [&] {
        return GetTickCount64() < cutoff && current(context) && GetTickCount64() < cutoff;
    };
    if (!allowed()) return {};
    BOOL member{};
    const auto id = held.corroborate_parked(process.hProcess, Role::desktop, session);
    if (!id || id->pid != process.dwProcessId || GetProcessIdOfThread(process.hThread) != id->pid
        || !IsProcessInJob(process.hProcess, job, &member) || !member) return {};

    Wire challenge{};
    std::copy(magic.begin(), magic.end(), challenge.begin());
    put(challenge, 9, id->pid, 4);
    put(challenge, 13, id->session, 4);
    put(challenge, 17, id->creation, 8);
    put(challenge, 25, scope.consent, 8);
    std::copy(scope.install.begin(), scope.install.end(), challenge.begin()+33);
    std::copy(scope.slot.begin(), scope.slot.end(), challenge.begin()+65);
    std::copy(scope.build.begin(), scope.build.end(), challenge.begin()+97);
    std::copy(scope.profile.begin(), scope.profile.end(), challenge.begin()+129);
    if (BCryptGenRandom(nullptr, challenge.data()+161, 32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) != 0
        || !allowed() || !write_exact(input_.value, challenge)) return {};
    input_ = Handle{};
    if (!allowed() || ResumeThread(process.hThread) != 1) return {};
    challenge[8] = 1;
    Wire reply{};
    DWORD total{};
    for (;;) {
        if (!allowed()) return {};
        DWORD available{};
        if (!PeekNamedPipe(output_.value, nullptr, 0, nullptr, &available, nullptr)) {
            if (GetLastError() != ERROR_BROKEN_PIPE || total != reply.size() || reply != challenge) return {};
            break;
        }
        if (available > reply.size() - total) return {};
        if (available) {
            DWORD chunk{};
            if (!ReadFile(output_.value, reply.data()+total, available, &chunk, nullptr) || !chunk) return {};
            total += chunk;
        } else if (WaitForSingleObject(process.hProcess, 5) != WAIT_TIMEOUT) {
            // A retired candidate is not ready to take ownership.
            return {};
        }
    }
    const auto live = held.corroborate_parked(process.hProcess, Role::desktop, session);
    if (!live || !same(*id, *live) || !allowed()
        || WaitForSingleObject(process.hProcess, 0) != WAIT_TIMEOUT) return {};
    Digest nonce{};
    std::copy_n(challenge.begin()+161, nonce.size(), nonce.begin());
    if (!nonzero(nonce)) return {};
    return ReadyObservation(*id, scope, nonce);
}

bool ReadyObservation::same_live_child(HANDLE process, const ReadyScope& scope) const noexcept {
    DWORD session{};
    FILETIME born{}, exited{}, kernel{}, user{};
    return nonzero(challenge_) && scope == scope_ && process
        && WaitForSingleObject(process, 0) == WAIT_TIMEOUT && GetProcessId(process) == identity_.pid
        && ProcessIdToSessionId(identity_.pid, &session) && session == identity_.session
        && GetProcessTimes(process, &born, &exited, &kernel, &user)
        && ((static_cast<std::uint64_t>(born.dwHighDateTime)<<32) | born.dwLowDateTime) == identity_.creation
        && WaitForSingleObject(process, 0) == WAIT_TIMEOUT;
}

#ifdef PRESSENSE_READY_INERT_FIXTURE
bool fixture_reply_ready(HANDLE input, HANDLE output, const ReadyScope& local, bool corrupt, bool trailing) noexcept {
    Wire wire{};
    DWORD total{};
    while (total < wire.size()) {
        DWORD read{};
        if (!ReadFile(input, wire.data()+total, static_cast<DWORD>(wire.size()-total), &read, nullptr)
            || !read) return false;
        total += read;
    }
    unsigned char extra{};
    DWORD read{};
    if (ReadFile(input, &extra, 1, &read, nullptr) || GetLastError() != ERROR_BROKEN_PIPE) return false;
    DWORD session{};
    FILETIME born{}, exited{}, kernel{}, user{};
    if (!std::equal(magic.begin(), magic.end(), wire.begin()) || wire[8] != 0
        || get(wire, 9, 4) != GetCurrentProcessId()
        || !ProcessIdToSessionId(GetCurrentProcessId(), &session) || get(wire, 13, 4) != session
        || !GetProcessTimes(GetCurrentProcess(), &born, &exited, &kernel, &user)
        || get(wire, 17, 8) != ((static_cast<std::uint64_t>(born.dwHighDateTime)<<32) | born.dwLowDateTime))
        return false;
    if (get(wire, 25, 8) != local.consent
        || !std::equal(local.install.begin(), local.install.end(), wire.begin()+33)
        || !std::equal(local.slot.begin(), local.slot.end(), wire.begin()+65)
        || !std::equal(local.build.begin(), local.build.end(), wire.begin()+97)
        || !std::equal(local.profile.begin(), local.profile.end(), wire.begin()+129)) return false;
    wire[8] = 1;
    if (corrupt) wire.back() ^= 1;
    if (!write_exact(output, wire)) return false;
    if (trailing && !WriteFile(output, &extra, 1, &read, nullptr)) return false;
    return CloseHandle(output) != FALSE;
}
#endif
}
