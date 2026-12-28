#include "update_terminal_windows.hpp"
#include <algorithm>
#include <bcrypt.h>
#include <utility>

namespace pressense::bootstrap {
namespace {
using Frame = std::array<unsigned char, 495>;
constexpr std::array<unsigned char, 8> magic{'P','S','T','E','R','M','0','2'};
constexpr std::array<unsigned char, 8> ack_magic{'P','S','A','C','K','0','0','1'};
constexpr size_t challenge_at = Frame{}.size() - Digest{}.size();
bool before(std::uint64_t deadline) noexcept {
    const auto now = GetTickCount64();
    return deadline > now && deadline - now <= 5000;
}
bool current(std::uint64_t deadline, EnrollmentCurrent same, void* p) noexcept {
    return same && before(deadline) && same(p) && before(deadline);
}
bool nonzero(const Digest& d) noexcept { return std::any_of(d.begin(), d.end(), [](auto b) { return b != 0; }); }
bool scope_shape(const TerminalScope& s, std::uint64_t cutoff) noexcept {
    return cutoff <= s.install.original_cutoff && managed_install_scope_shape(s.install) &&
        s.enrollment.generation && nonzero(s.enrollment.install) && nonzero(s.enrollment.slot) &&
        nonzero(s.enrollment.build) && nonzero(s.enrollment.profile) && nonzero(s.request_nonce);
}
std::optional<DWORD> session() noexcept {
    DWORD found{};
    return ProcessIdToSessionId(GetCurrentProcessId(), &found) && found ? std::optional<DWORD>{found} : std::nullopt;
}
bool same(const ChildIdentity& a, const ChildIdentity& b) noexcept {
    return a.pid == b.pid && a.session == b.session && a.creation == b.creation;
}
Handle duplicate(HANDLE source, DWORD access, bool inherit) noexcept {
    Handle h;
    const auto self = GetCurrentProcess();
    if (!DuplicateHandle(self, source, self, &h.value, access, inherit, access ? 0 : DUPLICATE_SAME_ACCESS))
        return {};
    return h;
}
bool member(HANDLE process, HANDLE job) noexcept {
    BOOL inside{};
    return IsProcessInJob(process, job, &inside) && inside;
}
std::optional<Frame> frame(const HeldInstallation& held, const ChildIdentity& parent, const ChildIdentity& child,
    const TerminalScope& s, TerminalResult result, std::uint64_t cutoff, const Digest& challenge) noexcept {
    FILE_ID_INFO root{};
    if (!held.directory_unchanged() ||
        !GetFileInformationByHandleEx(held.held_directory(), FileIdInfo, &root, sizeof(root))) return {};
    Frame bytes{};
    auto out = bytes.begin();
    const auto append = [&out](const auto& v) { out = std::copy(std::begin(v), std::end(v), out); };
    const auto put = [&out](std::uint64_t v, unsigned n) {
        for (unsigned i=0; i<n; ++i) *out++ = static_cast<unsigned char>(v >> (i*8));
    };
    append(magic);
    *out++ = static_cast<unsigned char>(result);
    for (const auto* id : {&parent, &child}) { put(id->pid, 4); put(id->session, 4); put(id->creation, 8); }
    put(root.VolumeSerialNumber, 8);
    append(root.FileId.Identifier);
    for (const auto* d : {&s.enrollment.install, &s.enrollment.slot, &s.enrollment.build, &s.enrollment.profile}) append(*d);
    put(s.enrollment.generation, 8);
    append(s.request_nonce);
    const auto& i = s.install;
    append(i.catalog); append(i.artifact); append(i.source); append(i.tag);
    for (auto v : {i.revision,i.consent,i.size,i.repository_id,i.release_id,i.original_cutoff,i.focus_epoch,cutoff}) put(v, 8);
    *out++ = i.flavor;
    *out++ = i.channel;
    put(s.previous_requester.pid, 4);
    put(s.previous_requester.session, 4);
    put(s.previous_requester.creation, 8);
    append(challenge);
    return out == bytes.end() ? std::optional<Frame>{bytes} : std::nullopt;
}
constexpr DWORD query = PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE;
// A file reopened after startup is not proof of the running launch chain.
// Production is disabled until the protected provider can supply this.
constexpr bool protected_terminal_authority() noexcept {
#ifdef PRESSENSE_TERMINAL_INERT_FIXTURE
    return true;
#else
    return false;
#endif
}
}

std::optional<TerminalRetirement> TerminalRetirement::hold(const HeldInstallation& images, Role role,
    const PROCESS_INFORMATION& child, HANDLE supplied_job, DWORD local_session) noexcept {
    const auto id = images.corroborate_parked(child.hProcess, role, local_session);
    if (!id || id->pid != child.dwProcessId || GetProcessIdOfThread(child.hThread) != id->pid ||
        !member(child.hProcess, supplied_job)) return {};
    TerminalRetirement result;
    result.process_ = duplicate(child.hProcess, query, false);
    result.job_ = duplicate(supplied_job, JOB_OBJECT_QUERY, false);
    if (!result.process_ || !result.job_ ||
        !GetFileInformationByHandleEx(images.held_directory(),FileIdInfo,&result.slot_,sizeof(result.slot_))) return {};
    result.child_=*id;
    result.role_=role;
    return result;
}

bool TerminalRetirement::retired(std::uint64_t cutoff) const noexcept {
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION info{};
    return before(cutoff) && process_ && job_ && WaitForSingleObject(process_.value, 0) == WAIT_OBJECT_0 &&
        QueryInformationJobObject(job_.value, JobObjectBasicAccountingInformation, &info, sizeof(info), nullptr) &&
        info.ActiveProcesses == 0 && before(cutoff);
}

std::optional<ChildIdentity> TerminalRetirement::retired_disposable_candidate(const HeldInstallation& stage,
    ChildIdentity expected,std::uint64_t cutoff) const noexcept {
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting{};
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    FILE_ID_INFO slot{};
    FILETIME born{},exited{},kernel{},user{};
    DWORD code{};
    constexpr DWORD required=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    if (role_!=Role::desktop || child_!=expected || !expected.pid || !expected.creation || !retired(cutoff)
        || !stage.unchanged() || !GetFileInformationByHandleEx(stage.held_directory(),FileIdInfo,&slot,sizeof(slot))
        || slot.VolumeSerialNumber!=slot_.VolumeSerialNumber
        || !std::equal(std::begin(slot.FileId.Identifier),std::end(slot.FileId.Identifier),std::begin(slot_.FileId.Identifier))
        || GetProcessId(process_.value)!=expected.pid
        || !GetProcessTimes(process_.value,&born,&exited,&kernel,&user)
        || ((std::uint64_t{born.dwHighDateTime}<<32)|born.dwLowDateTime)!=expected.creation
        || !GetExitCodeProcess(process_.value,&code) || code==STILL_ACTIVE
        || !QueryInformationJobObject(job_.value,JobObjectBasicAccountingInformation,&accounting,sizeof(accounting),nullptr)
        || accounting.TotalProcesses!=1 || accounting.ActiveProcesses!=0
        || !QueryInformationJobObject(job_.value,JobObjectExtendedLimitInformation,&limits,sizeof(limits),nullptr)
        || limits.BasicLimitInformation.LimitFlags!=required || limits.BasicLimitInformation.ActiveProcessLimit!=1
        || !before(cutoff)) return {};
    // Rejected/failed candidate exit need not be zero. The authentic
    // cooperative qualification launcher retirement is a separate receipt.
    return expected;
}
std::optional<TerminalPipe> TerminalPipe::create() noexcept {
    if (!protected_terminal_authority()) return {};
    TerminalPipe channel;
    SECURITY_ATTRIBUTES inherit{sizeof(inherit), nullptr, TRUE};
    HANDLE r{}, w{};
    if (!CreatePipe(&r, &w, &inherit, 4096)) return {};
    channel.read_ = Handle(r);
    channel.write_ = Handle(w);
    channel.launcher_ = duplicate(GetCurrentProcess(), query, false);
    channel.launcher_child_ = duplicate(GetCurrentProcess(), query, true);
    if (!channel.launcher_ || !channel.launcher_child_ || !SetHandleInformation(w, HANDLE_FLAG_INHERIT, 0)
        || !CreatePipe(&r, &w, &inherit, 4096)) return {};
    channel.ack_ = Handle(r);
    channel.ack_child_ = Handle(w);
    if (!SetHandleInformation(r, HANDLE_FLAG_INHERIT, 0)) return {};
    return channel;
}

bool TerminalPipe::send(const HeldInstallation& held, const PROCESS_INFORMATION& peer, HANDLE job,
    const TerminalScope& proposed, TerminalResult result, std::uint64_t cutoff,
    EnrollmentCurrent same_scope, TerminalProof proof, void* p,
    const TerminalRetirement* old, const TerminalRetirement* candidate, const Digest& challenge) noexcept {
    if (used_) return false;
    used_ = true;
    const auto scope = proposed;
    read_ = {};
    launcher_child_ = {};
    ack_child_ = {};
    Handle write(std::move(write_));
    const auto local = session();
    if (!local || !proof || (result != TerminalResult::accepted && result != TerminalResult::rejected) ||
        !scope_shape(scope, cutoff) || !current(cutoff, same_scope, p)) return false;
    const auto launcher = held.corroborate_inherited(launcher_.value, Role::launcher, *local);
    const auto child = held.corroborate_parked(peer.hProcess, Role::desktop, *local);
    if (!launcher || !child || child->pid != peer.dwProcessId || (scope.previous_requester.pid && *child == scope.previous_requester) ||
        GetProcessIdOfThread(peer.hThread) != child->pid || !member(peer.hProcess, job)) return false;
    const auto payload = frame(held, *launcher, *child, scope, result, cutoff, challenge);
    if (!payload || !current(cutoff, same_scope, p) ||
        (old && !old->retired(cutoff)) || (candidate && !candidate->retired(cutoff)) ||
        !proof(p, scope, result) || !current(cutoff, same_scope, p) ||
        (old && !old->retired(cutoff)) || (candidate && !candidate->retired(cutoff))) return false;
    const auto live = held.corroborate_parked(peer.hProcess, Role::desktop, *local);
    DWORD done{};
    const auto sent = live && same(*live, *child) && member(peer.hProcess, job) && current(cutoff, same_scope, p) &&
        WriteFile(write.value, payload->data(), static_cast<DWORD>(payload->size()), &done, nullptr) &&
        done == payload->size() && before(cutoff);
#ifdef PRESSENSE_TERMINAL_INERT_FIXTURE
    if (sent && scope.install.revision == 0xfeed) {
        unsigned char extra{};
        DWORD transferred{};
        return WriteFile(write.value, &extra, 1, &transferred, nullptr) && transferred == 1;
    }
#endif
    return sent;
}

bool TerminalPipe::settle(const HeldInstallation& held, const PROCESS_INFORMATION& peer, HANDLE job,
    const TerminalScope& scope, TerminalResult result, std::uint64_t cutoff, EnrollmentCurrent current,
    TerminalProof proof, void* p, const TerminalRetirement* old, const TerminalRetirement* candidate) noexcept {
    return send(held, peer, job, scope, result, cutoff, current, proof, p, old, candidate, {});
}

std::optional<TerminalAck> TerminalPipe::settle_ack(
    const HeldInstallation& held, const PROCESS_INFORMATION& peer, HANDLE job, const TerminalScope& supplied,
    TerminalResult result, std::uint64_t cutoff, EnrollmentCurrent allowed, TerminalProof proof, void* p,
    const TerminalRetirement* old, const TerminalRetirement* candidate) noexcept {
    const auto scope = supplied;
    Digest challenge{};
    if (!scope.previous_requester.pid || !scope.previous_requester.session || !scope.previous_requester.creation ||
        !ack_ || !ack_child_ || !current(cutoff, allowed, p) ||
        BCryptGenRandom(nullptr, challenge.data(), static_cast<ULONG>(challenge.size()), BCRYPT_USE_SYSTEM_PREFERRED_RNG) != 0 ||
        !nonzero(challenge) || !send(held, peer, job, scope, result, cutoff, allowed, proof, p, old, candidate, challenge))
        return {};
    Handle reply(std::move(ack_));
    const auto local = session();
    if (!local || !current(cutoff, allowed, p)) return {};
    const auto parent = held.corroborate_inherited(launcher_.value, Role::launcher, *local);
    const auto child = held.corroborate_parked(peer.hProcess, Role::desktop, *local);
    if (!parent || !child || *child == scope.previous_requester || !member(peer.hProcess, job)) return {};
    auto expected = frame(held, *parent, *child, scope, result, cutoff, challenge);
    if (!expected) return {};
    std::copy(ack_magic.begin(), ack_magic.end(), expected->begin());
    Frame bytes{};
    DWORD total{};
    for (;;) {
        if (!current(cutoff, allowed, p)) return {};
        DWORD available{};
        if (!PeekNamedPipe(reply.value, nullptr, 0, nullptr, &available, nullptr)) {
            if (GetLastError() == ERROR_BROKEN_PIPE && total == bytes.size()) break;
            return {};
        }
        if (available > bytes.size() - total) return {};
        if (available) {
            DWORD count{};
            if (!ReadFile(reply.value, bytes.data()+total, available, &count, nullptr) || !count) return {};
            total += count;
        } else if (WaitForSingleObject(peer.hProcess, 5) != WAIT_TIMEOUT) return {};
    }
    const auto live = held.corroborate_parked(peer.hProcess, Role::desktop, *local);
    if (!live || *live != *child || bytes != *expected || !member(peer.hProcess, job) ||
        (old && !old->retired(cutoff)) || (candidate && !candidate->retired(cutoff)) ||
        !proof(p, scope, result) || !current(cutoff, allowed, p)) return {};
    return TerminalAck(scope, result, *child, cutoff);
}

std::optional<TerminalReader> TerminalReader::claim(const HeldInstallation& held, HANDLE input,
    HANDLE inherited_launcher, HANDLE ack) noexcept {
    if (!protected_terminal_authority()) return {};
    const auto local = session();
    TerminalReader peer;
    peer.own_ = duplicate(GetCurrentProcess(), query, false);
    if (!local || !peer.own_ || input == inherited_launcher || GetFileType(input) != FILE_TYPE_PIPE)
        return {};
    const auto parent = held.corroborate_inherited(inherited_launcher, Role::launcher, *local);
    const auto child = held.corroborate_inherited(peer.own_.value, Role::desktop, *local);
    ULONG server{};
    DWORD flags{}, launch_flags{};
    if (!parent || !child || parent->pid == child->pid || parent->creation > child->creation ||
        !GetNamedPipeServerProcessId(input, &server) || server != parent->pid ||
        !GetHandleInformation(input, &flags) || !(flags & HANDLE_FLAG_INHERIT) ||
        !GetHandleInformation(inherited_launcher, &launch_flags) || !(launch_flags & HANDLE_FLAG_INHERIT) ||
        !SetHandleInformation(input, HANDLE_FLAG_INHERIT, 0) ||
        !SetHandleInformation(inherited_launcher, HANDLE_FLAG_INHERIT, 0)) return {};
    if (ack != INVALID_HANDLE_VALUE) {
        ULONG owner{};
        DWORD ack_flags{};
        if (!ack || ack == input || ack == inherited_launcher || GetFileType(ack) != FILE_TYPE_PIPE ||
            !GetNamedPipeServerProcessId(ack, &owner) || owner != parent->pid ||
            !GetHandleInformation(ack, &ack_flags) || !(ack_flags & HANDLE_FLAG_INHERIT) ||
            !SetHandleInformation(ack, HANDLE_FLAG_INHERIT, 0)) return {};
        peer.ack_ = Handle(ack);
    }
    peer.input_ = Handle(input);
    peer.launcher_ = Handle(inherited_launcher);
    peer.parent_ = *parent;
    peer.child_ = *child;
    return peer;
}

TerminalResult TerminalReader::consume(const HeldInstallation& held, const TerminalScope& proposed,
    std::uint64_t cutoff, EnrollmentCurrent same_scope, void* p, bool acknowledge) noexcept {
    if (used_) return TerminalResult::uncertain;
    used_ = true;
    const auto scope = proposed;
    Handle read(std::move(input_));
    Handle reply(std::move(ack_));
    if (acknowledge && !reply) return TerminalResult::uncertain;
    if (!scope_shape(scope, cutoff) || !current(cutoff, same_scope, p)) return TerminalResult::uncertain;
    Frame received{};
    DWORD used{};
    for (;;) {
        if (!current(cutoff, same_scope, p)) return TerminalResult::uncertain;
        DWORD available{};
        if (!PeekNamedPipe(read.value, nullptr, 0, nullptr, &available, nullptr)) {
            if (GetLastError() == ERROR_BROKEN_PIPE && used == received.size()) break;
            return TerminalResult::uncertain;
        }
        if (available > received.size() - used) return TerminalResult::uncertain;
        if (available) {
            DWORD count{};
            if (!ReadFile(read.value, received.data()+used, available, &count, nullptr) || !count)
                return TerminalResult::uncertain;
            used += count;
        } else if (WaitForSingleObject(launcher_.value, 5) != WAIT_TIMEOUT) return TerminalResult::uncertain;
    }
    const auto decision = static_cast<TerminalResult>(received[8]);
    if (decision != TerminalResult::accepted && decision != TerminalResult::rejected) return TerminalResult::uncertain;
    const auto parent = held.corroborate_inherited(launcher_.value, Role::launcher, parent_.session);
    const auto child = held.corroborate_inherited(own_.value, Role::desktop, child_.session);
    if (!parent || !child || !same(*parent, parent_) || !same(*child, child_)) return TerminalResult::uncertain;
    Digest challenge{};
    if (acknowledge) std::copy_n(received.begin()+challenge_at, challenge.size(), challenge.begin());
    const auto expected = frame(held, parent_, child_, scope, decision, cutoff, challenge);
    if (!expected || received != *expected || !current(cutoff, same_scope, p)) return TerminalResult::uncertain;
    if (acknowledge) {
        if (!nonzero(challenge) || child_ == scope.previous_requester) return TerminalResult::uncertain;
        std::copy(ack_magic.begin(), ack_magic.end(), received.begin());
        DWORD sent{};
        if (!current(cutoff, same_scope, p) ||
            !WriteFile(reply.value, received.data(), static_cast<DWORD>(received.size()), &sent, nullptr) ||
            sent != received.size() || !before(cutoff)) return TerminalResult::uncertain;
    }
    return decision;
}
TerminalResult TerminalReader::receive(const HeldInstallation& held, const TerminalScope& scope,
    std::uint64_t cutoff, EnrollmentCurrent current, void* p) noexcept {
    return consume(held, scope, cutoff, current, p, false);
}
TerminalResult TerminalReader::receive_ack(const HeldInstallation& held, const TerminalScope& scope,
    std::uint64_t cutoff, EnrollmentCurrent current, void* p) noexcept {
    return consume(held, scope, cutoff, current, p, true);
}
}
