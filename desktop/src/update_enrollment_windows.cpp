#include "update_enrollment_windows.hpp"
#include "update_owner_enable_windows.hpp"
#include "update_transaction_windows.hpp"
#include <bcrypt.h>
#include <algorithm>
#include <cstring>
#include <mutex>
#include <limits>
#include <utility>

namespace pressense::bootstrap {
namespace {
constexpr size_t base = 241;
constexpr DWORD handshake = 257;
constexpr DWORD paired_handshake = handshake + 24;
using Wire = std::array<unsigned char, 487>;
constexpr std::array<unsigned char, 8> magic{'P','S','E','N','R','0','0','4'};
using Directory = std::array<unsigned char, 24>;
constexpr auto lifetime = 5000u;
constexpr DWORD inherited_launcher_access = PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE;

template<class R> bool nonzero(const R& value) noexcept {
    return std::any_of(value.begin(), value.end(), [](auto b) { return b != 0; });
}
bool valid(const EnrollmentScope& s) noexcept {
    return s.generation && nonzero(s.install) && nonzero(s.slot) && nonzero(s.build) && nonzero(s.profile);
}
bool valid(const InstallScope& s) noexcept {
    if (!s.revision || !s.consent || !s.size || s.size > 128 * 1024 * 1024 ||
        s.channel > 2 || (s.flavor != 1 && s.flavor != 2) || s.repository_id != 1480203745 || !s.release_id || !s.original_cutoff || !s.focus_epoch || !nonzero(s.catalog) || !nonzero(s.artifact) || !nonzero(s.source)) return false;
    auto end = std::find(s.tag.begin(), s.tag.end(), '\0');
    if (end == s.tag.end() || !std::all_of(end, s.tag.end(), [](auto b) { return !b; })) return false;
    std::string_view tag(s.tag.data(), static_cast<size_t>(end - s.tag.begin()));
    if (!tag.starts_with('v')) return false;
    tag.remove_prefix(1);
    const auto number = [&](size_t max, bool non_zero) {
        const auto first = tag.find_first_not_of("0123456789");
        const auto n = (std::min)(first, tag.size());
        if (!n || n > max || (tag.front() == '0' && (n > 1 || non_zero))) return false;
        tag.remove_prefix(n);
        return true;
    };
    for (unsigned part = 0; part < 3; ++part) {
        if (!number(20, false)) return false;
        if (part < 2) { if (!tag.starts_with('.')) return false; tag.remove_prefix(1); }
    }
    if (tag.empty()) return true;
    if (tag.starts_with("-alpha.") && s.channel == 2) tag.remove_prefix(7);
    else if (tag.starts_with("-beta.") && s.channel >= 1) tag.remove_prefix(6);
    else if (tag.starts_with("-rc.") && s.channel >= 1) tag.remove_prefix(4);
    else return false;
    return number(9, true) && tag.empty();
}
void put(Wire& w, size_t at, std::uint64_t v, unsigned length) noexcept {
    for (unsigned i = 0; i < length; ++i) w[at+i] = static_cast<unsigned char>(v >> (8*i));
}
std::uint64_t get(const Wire& w, size_t at, unsigned length) noexcept {
    std::uint64_t v{};
    for (unsigned i = 0; i < length; ++i) v |= static_cast<std::uint64_t>(w[at+i]) << (8*i);
    return v;
}
void put_id(Wire& w, size_t at, const ChildIdentity& id) noexcept {
    put(w, at, id.pid, 4); put(w, at+4, id.session, 4); put(w, at+8, id.creation, 8);
}
bool same(const ChildIdentity& a, const ChildIdentity& b) noexcept {
    return a.pid == b.pid && a.session == b.session && a.creation == b.creation;
}
std::optional<Directory> directory(const HeldInstallation& held) noexcept {
    FILE_ID_INFO id{};
    if (!held.directory_unchanged() ||
        !GetFileInformationByHandleEx(held.held_directory(), FileIdInfo, &id, sizeof(id))) return {};
    Directory out{};
    static_assert(sizeof(id.VolumeSerialNumber) + sizeof(id.FileId.Identifier) == std::tuple_size_v<Directory>);
    std::memcpy(out.data(), &id.VolumeSerialNumber, sizeof(id.VolumeSerialNumber));
    std::memcpy(out.data()+8, id.FileId.Identifier, sizeof(id.FileId.Identifier));
    return out;
}
Wire enrollment(
    const EnrollmentScope& s, const ChildIdentity& launcher, const ChildIdentity& desktop,
    const Directory& id, const Digest& nonce, std::uint64_t cutoff
) noexcept {
    Wire w{};
    std::copy(magic.begin(), magic.end(), w.begin());
    put_id(w, 9, launcher); put_id(w, 25, desktop);
    put(w, 41, s.generation, 8);
    std::copy(s.install.begin(), s.install.end(), w.begin()+49);
    std::copy(s.slot.begin(), s.slot.end(), w.begin()+81);
    std::copy(s.build.begin(), s.build.end(), w.begin()+113);
    std::copy(s.profile.begin(), s.profile.end(), w.begin()+145);
    std::copy(id.begin(), id.end(), w.begin()+177);
    std::copy(nonce.begin(), nonce.end(), w.begin()+201);
    put(w, 233, cutoff, 8);
    return w;
}
Wire startup_enrollment(
    const EnrollmentScope& s,const ChildIdentity& launcher,const ChildIdentity& desktop,
    const Directory& id,const Digest& nonce,std::uint64_t cutoff,
    std::uint64_t request,std::uint64_t ack) noexcept {
    auto w=enrollment(s,launcher,desktop,id,nonce,cutoff);
    put(w,base,request,8);
    put(w,base+8,ack,8);
    return w;
}
std::uint64_t handle_value(HANDLE h) noexcept { return reinterpret_cast<std::uintptr_t>(h); }
HANDLE inherited_event(std::uint64_t value) noexcept {
    constexpr auto top=(std::numeric_limits<std::uintptr_t>::max)();
    if (!value || value>=top-16) return INVALID_HANDLE_VALUE;
    return reinterpret_cast<HANDLE>(static_cast<std::uintptr_t>(value));
}

Wire install(
    const EnrollmentScope& e, const InstallScope& s, const ChildIdentity& launcher,
    const ChildIdentity& desktop, const Directory& id, const Digest& nonce, std::uint64_t cutoff, const CandidateHandleWire& handles
) noexcept {
    auto w = enrollment(e, launcher, desktop, id, nonce, cutoff);
    w[8] = 1;
    std::copy(s.catalog.begin(), s.catalog.end(), w.begin()+base);
    std::copy(s.artifact.begin(), s.artifact.end(), w.begin()+273);
    std::copy(s.source.begin(), s.source.end(), w.begin()+305);
    std::copy(s.tag.begin(), s.tag.end(), w.begin()+325);
    put(w, 389, s.revision, 8);
    put(w, 397, s.consent, 8);
    put(w, 405, s.size, 8);
    w[413] = s.channel;
    w[414] = s.flavor;
    put(w, 415, s.repository_id, 8);
    put(w, 423, s.release_id, 8);
    put(w, 431, s.original_cutoff, 8);
    put(w, 439, s.focus_epoch, 8);
    for(size_t i=0;i<handles.size();++i)put(w,447+i*8,handles[i],8);
    return w;
}
bool admissible(std::uint64_t cutoff) noexcept {
    const auto now = GetTickCount64();
    return now < cutoff && cutoff - now <= lifetime;
}
bool allowed(std::uint64_t cutoff, EnrollmentCurrent current, void* p) noexcept {
    return current && admissible(cutoff) && current(p) && admissible(cutoff);
}
bool read_frame(
    HANDLE pipe, HANDLE peer, Wire& wire, DWORD length, std::uint64_t cutoff,
    EnrollmentCurrent current, void* p
) noexcept {
    DWORD used{};
    for (;;) {
        if (!allowed(cutoff, current, p)) return false;
        DWORD available{};
        if (!PeekNamedPipe(pipe, nullptr, 0, nullptr, &available, nullptr)) {
            return GetLastError() == ERROR_BROKEN_PIPE && used == length &&
                WaitForSingleObject(peer, 0) == WAIT_TIMEOUT && allowed(cutoff, current, p);
        }
        if (available > length - used) return false;
        if (available) {
            DWORD read{};
            if (!ReadFile(pipe, wire.data()+used, available, &read, nullptr) || !read || read > available)
                return false;
            used += read;
        } else if (WaitForSingleObject(peer, 5) != WAIT_TIMEOUT) return false;
    }
}
bool write_frame(HANDLE pipe, const Wire& wire, DWORD length) noexcept {
    DWORD written{};
    return WriteFile(pipe, wire.data(), length, &written, nullptr) && written == length;
}
std::optional<DWORD> session() noexcept {
    DWORD session{};
    if (!ProcessIdToSessionId(GetCurrentProcessId(), &session) || !session) return {};
    return session;
}
Handle real_self() noexcept {
    Handle own;
    const auto self = GetCurrentProcess();
    (void)DuplicateHandle(self, self, self, &own.value, inherited_launcher_access, FALSE, 0);
    return own;
}
bool private_empty_job(HANDLE job) noexcept {
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting{};
    return QueryInformationJobObject(job, JobObjectExtendedLimitInformation, &policy, sizeof(policy), nullptr) &&
        (policy.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) &&
        !(policy.BasicLimitInformation.LimitFlags &
            (JOB_OBJECT_LIMIT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK)) &&
        QueryInformationJobObject(job, JobObjectBasicAccountingInformation, &accounting, sizeof(accounting), nullptr) &&
        accounting.ActiveProcesses == 0;
}
struct FailedLaunch { Handle child, job; };
std::mutex failed_lock;
std::optional<FailedLaunch> failed_launch;

#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
thread_local auto fault = InertEnrollmentFault::none;
#endif

// A later path/hash re-open is not testimony about what the bootstrap loaded.
// No protected pre-start running-image provider is wired in this lane. Only
// the separately compiled inert test may exercise the transport without it.
bool prestart_launcher_authority() noexcept {
#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
    return true;
#else
    return false;
#endif
}

void request_retirement(const FailedLaunch& owned) noexcept {
#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
    if (fault == InertEnrollmentFault::kill_denied) return;
#endif
    (void)TerminateProcess(owned.child.value, ERROR_CANCELLED);
    // Retain the whole job, but never terminate another member merely because root retirement failed.
}

bool retired(const FailedLaunch& owned, DWORD wait) noexcept {
#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
    if (fault == InertEnrollmentFault::wait_denied) return false;
#endif
    return WaitForSingleObject(owned.child.value, wait) == WAIT_OBJECT_0 &&
        private_empty_job(owned.job.value);
}

bool reap_failed_locked() noexcept {
    if (!failed_launch) return true;
    if (!retired(*failed_launch, 0)) {
        request_retirement(*failed_launch);
        if (!retired(*failed_launch, 0)) return false;
    }
    failed_launch.reset();
    return true;
}

bool belongs(HANDLE child, HANDLE job) noexcept {
    BOOL member{};
    return IsProcessInJob(child, job, &member) && member;
}
bool server_pipe(HANDLE pipe, DWORD expected) noexcept {
    ULONG owner{};
    DWORD flags{};
    return pipe && pipe != INVALID_HANDLE_VALUE && GetFileType(pipe) == FILE_TYPE_PIPE &&
        GetHandleInformation(pipe, &flags) && (flags & HANDLE_FLAG_INHERIT) &&
        GetNamedPipeServerProcessId(pipe, &owner) && owner == expected;
}
bool exact_alive(
    const HeldInstallation& held, HANDLE launcher, HANDLE desktop,
    const ChildIdentity& l, const ChildIdentity& d, const HeldInstallation* launcher_slot = nullptr
) noexcept {
    const auto now_l = (launcher_slot ? *launcher_slot : held).corroborate_inherited(launcher, Role::launcher, l.session);
    const auto now_d = held.corroborate_inherited(desktop, Role::desktop, d.session);
    return now_l && now_d && same(*now_l, l) && same(*now_d, d) && l.creation <= d.creation;
}
}

bool reap_failed_enrollment_launch() noexcept {
    try {
        std::unique_lock lock(failed_lock, std::try_to_lock);
        return lock.owns_lock() && reap_failed_locked();
    } catch (...) { return false; }
}

#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
void fixture_enrollment_fault(InertEnrollmentFault next) noexcept { fault = next; }
HANDLE fixture_failed_enrollment_process() noexcept {
    return failed_launch ? failed_launch->child.value : INVALID_HANDLE_VALUE;
}
#endif

std::optional<EnrollmentChannel> EnrollmentChannel::launch(const HeldInstallation& held, HANDLE job,
    const EnrollmentScope& requested, std::uint64_t cutoff, EnrollmentCurrent current, void* p) noexcept {
    return launch_impl(held, job, requested, cutoff, current, p, nullptr);
}

std::optional<EnrollmentChannel> EnrollmentChannel::launch_authorized(const HeldInstallation& held, HANDLE job,
    const EnrollmentScope& requested, std::uint64_t cutoff, EnrollmentCurrent current, void* p,
    EnrollmentStartupAuthority& authority) noexcept {
    return launch_impl(held, job, requested, cutoff, current, p, &authority);
}

std::optional<EnrollmentChannel> EnrollmentChannel::launch_paired_authorized(
    const HeldInstallation& previous, const HeldInstallation& destination, HANDLE job,
    const EnrollmentScope& enrollment, std::uint64_t cutoff, EnrollmentCurrent current,
    void* context, EnrollmentStartupAuthority& authority, ReadyPipe& ready, ManagedEnableGate& enable,
    const ReadyScope& scope, std::optional<ReadyObservation>& observed) noexcept {
    const auto before = directory(previous), after = directory(destination);
    if (!before || !after || before == after || observed || !scope.consent ||
        scope.install != enrollment.install || scope.slot != enrollment.slot ||
        scope.build != enrollment.build || scope.profile != enrollment.profile) return {};
    const auto exact = scope;
    return launch_impl(destination, job, enrollment, cutoff, current, context,
        &authority, &previous, &ready, &enable, &exact, &observed);
}
std::optional<EnrollmentChannel> EnrollmentChannel::launch_impl(
    const HeldInstallation& held, HANDLE job, const EnrollmentScope& requested,
    std::uint64_t cutoff, EnrollmentCurrent current, void* p,
    EnrollmentStartupAuthority* authority, const HeldInstallation* previous,
    ReadyPipe* ready, ManagedEnableGate* enable, const ReadyScope* ready_scope,
    std::optional<ReadyObservation>* observed) noexcept {
    try {
        const auto scope = requested;
        const auto& launcher_slot = previous ? *previous : held;
        // Retain the independently enrolled predecessor while the original
        // pin still protects the directory and all leaves. No sender data can
        // supply or replace this copy.
        auto paired_launcher = previous ? HeldInstallation::pin(
            previous->bound_directory(), previous->pinned_inventory()) : std::nullopt;
        if (previous && (!paired_launcher || !previous->unchanged())) return {};
        std::unique_lock lock(failed_lock, std::try_to_lock);
        if (!lock.owns_lock() || !reap_failed_locked() || (!authority && !prestart_launcher_authority()) || !private_empty_job(job)) return {};
        const auto own_session = session();
        const auto dir = directory(held);
        if (!own_session || !dir || !valid(scope) || !allowed(cutoff, current, p)) return {};
        const auto own = real_self();
        const auto launcher = launcher_slot.corroborate_inherited(own.value, Role::launcher, *own_session);
        if (!launcher || !allowed(cutoff, current, p)) return {};

        EnrollmentChannel channel;
        channel.prior_quit_=PriorQuitChannel::create();
        if (!channel.prior_quit_) return {};
        const auto self = GetCurrentProcess();
        if (authority && (!allowed(cutoff, current, p) ||
            !authority->authenticate_launcher(own.value, launcher_slot, scope, cutoff) ||
            !allowed(cutoff, current, p))) return {};
        Handle inherited_launcher;
        if (!DuplicateHandle(self, job, self, &channel.job_.value, 0, FALSE, DUPLICATE_SAME_ACCESS) ||
            !DuplicateHandle(self, self, self, &inherited_launcher.value, inherited_launcher_access, TRUE, 0))
            return {};

        SECURITY_ATTRIBUTES inherit{sizeof(inherit), nullptr, TRUE};
        HANDLE r{}, w{};
        if (!CreatePipe(&r, &w, &inherit, 4096)) return {};
        Handle inherited_input(r), challenge(w);
        if (!SetHandleInformation(w, HANDLE_FLAG_INHERIT, 0) || !CreatePipe(&r, &w, &inherit, 4096)) return {};
        channel.reply_ = Handle(r);
        Handle inherited_output(w);
        if (!SetHandleInformation(r, HANDLE_FLAG_INHERIT, 0)) return {};

        SIZE_T attr_size{};
        (void)InitializeProcThreadAttributeList(nullptr, 2, 0, &attr_size);
        if (attr_size == 0 || attr_size > 65536) return {};
        std::vector<unsigned char> memory(attr_size);
        auto* attrs = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(memory.data());
        if (!InitializeProcThreadAttributeList(attrs, 2, 0, &attr_size)) return {};
        struct AttrDrop {
            LPPROC_THREAD_ATTRIBUTE_LIST attrs;
            ~AttrDrop() { DeleteProcThreadAttributeList(attrs); }
        } drop{attrs};

        HANDLE handles[] {inherited_input.value, inherited_output.value, inherited_launcher.value,
            channel.prior_quit_->child_request(), channel.prior_quit_->child_quiesced(),
            ready ? ready->child_input() : nullptr, ready ? ready->child_output() : nullptr,
            enable ? enable->child_wait_only() : nullptr};
        if (ready && (!handles[5] || !handles[6] || !handles[7])) return {};
        if (!UpdateProcThreadAttribute(attrs, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles, (ready ? 8 : 5) * sizeof(HANDLE), nullptr, nullptr) ||
            !UpdateProcThreadAttribute(attrs, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST, &channel.job_.value,
                sizeof(HANDLE), nullptr, nullptr)) return {};
        STARTUPINFOEXW startup{};
        startup.StartupInfo.cb = sizeof(startup);
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = handles[0];
        startup.StartupInfo.hStdOutput = handles[1];
        // This slot is a read-only process proof, never a diagnostics sink.
        startup.StartupInfo.hStdError = handles[2];
        startup.lpAttributeList = attrs;
        PROCESS_INFORMATION created{};
        const auto exe = held.bound_directory() + L"\\pressense-desktop.exe";
        auto command = L"\"" + exe + L"\"";
#ifndef PRESSENSE_ENROLLMENT_INERT_FIXTURE
        // Marker selects a fail-closed startup route, never authority. The
        // independently provisioned provider must authenticate the handles.
        command += L" --managed-owner";
#endif
        // The owner has explicitly inherited private pipes, not a console.
        // CREATE_NO_WINDOW can still attach a conhost process to this Job;
        // that would make exact prior owner/helper retirement unprovable.
        if (!allowed(cutoff, current, p) ||
            !CreateProcessW(exe.c_str(), command.data(), nullptr, nullptr, TRUE,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | DETACHED_PROCESS,
                nullptr, held.bound_directory().c_str(), &startup.StartupInfo, &created)) return {};
        channel.child_ = Handle(created.hProcess);
        channel.paired_launcher_slot_ = std::move(paired_launcher);
        Handle thread(created.hThread);
        struct Abort {
            Handle& child;
            Handle& job;
            bool active = true;
            ~Abort() {
                if (!active) return;
                FailedLaunch owned{std::move(child), std::move(job)};
                request_retirement(owned);
                if (!retired(owned, 350)) failed_launch.emplace(std::move(owned));
            }
        } kill{channel.child_, channel.job_};
        inherited_input = {};
        inherited_output = {};
        inherited_launcher = {};

        const auto desktop = held.corroborate_parked(created.hProcess, Role::desktop, *own_session);
        if (!desktop || desktop->pid != created.dwProcessId ||
            GetProcessIdOfThread(created.hThread) != desktop->pid || !belongs(created.hProcess, channel.job_.value) ||
            BCryptGenRandom(nullptr, channel.nonce_.data(), static_cast<ULONG>(channel.nonce_.size()),
                BCRYPT_USE_SYSTEM_PREFERRED_RNG) != 0 ||
            !nonzero(channel.nonce_) || !allowed(cutoff, current, p)) return {};
        auto shipment = startup_enrollment(scope, *launcher, *desktop, *dir, channel.nonce_, cutoff,
            handle_value(handles[3]), handle_value(handles[4]));
        if (ready) for (unsigned i=0; i<3; ++i) put(shipment, handshake + i*8, handle_value(handles[5+i]), 8);
        if (!write_frame(challenge.value, shipment, ready ? paired_handshake : handshake)) return {};
        channel.prior_quit_->seal_inheritance();
        challenge = {};
        if (ready) {
            if (!allowed(cutoff, current, p) || !enable->bind_parked(held, created, channel.job_.value, *own_session)) return {};
            auto exact = ready->observe(held, created, channel.job_.value, *own_session, *ready_scope, cutoff, current, p);
            if (!exact || !allowed(cutoff, current, p)) return {};
            observed->emplace(std::move(*exact));
        } else if (!allowed(cutoff, current, p) || ResumeThread(thread.value) != 1) return {};
        kill.active = false;
        channel.launcher_ = *launcher;
        channel.desktop_ = *desktop;
        channel.scope_ = scope;
        return channel;
    } catch (...) { return {}; }
}

bool AcceptedInstall::current() const noexcept {
    const auto now = GetTickCount64();
    return child_ && job_ && now < cutoff_ && cutoff_ <= ticket_.original_cutoff;
}

bool AcceptedInstall::consume_retired() noexcept {
    if (consumed_ || !current() || WaitForSingleObject(child_.value, 0) != WAIT_OBJECT_0
        || !private_empty_job(job_.value) || !current()) return false;
    DWORD exit{};
    if (!GetExitCodeProcess(child_.value, &exit) || exit || !current()) return false;
    consumed_ = true;
    return true;
}

std::optional<AcceptedInstall> EnrollmentChannel::receive_owner(const HeldInstallation& old,
    const InstallScope& proposed, std::uint64_t cutoff, EnrollmentCurrent current, void* context) noexcept {
    const auto ticket = proposed;
    const auto exact = scope_;
    if (!receive(old, ticket, cutoff, current, context)) return {};
    Handle child, job;
    const auto self = GetCurrentProcess();
    if (!DuplicateHandle(self, child_.value, self, &child.value,
        SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_DUP_HANDLE, FALSE, 0)
        || !DuplicateHandle(self, job_.value, self, &job.value, 0, FALSE, DUPLICATE_SAME_ACCESS)
        || !received_cutoff_ || GetTickCount64() >= received_cutoff_) return {};
    return AcceptedInstall(exact, ticket, nonce_, desktop_, received_cutoff_, std::move(child), std::move(job));
}

#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
std::optional<AcceptedInstall> EnrollmentChannel::receive_for_adoption(const HeldInstallation& old,
    const InstallScope& ticket,std::uint64_t cutoff,EnrollmentCurrent current,void* p) noexcept {
    return receive_owner(old,ticket,cutoff,current,p);
}
#endif
bool EnrollmentChannel::receive(
    const HeldInstallation& held, const InstallScope& proposed, std::uint64_t cutoff,
    EnrollmentCurrent current, void* p
) noexcept {
    if (used_) return false;
    used_ = true;
    const auto expected = proposed;
    Handle endpoint(std::move(reply_));
    const auto dir = directory(held);
    const auto own = real_self();
    const auto* launcher_slot = paired_launcher_slot_ ? &*paired_launcher_slot_ : nullptr;
    Wire response{};
    if (!dir || !valid(expected) || cutoff > expected.original_cutoff || !allowed(cutoff, current, p) ||
        !belongs(child_.value, job_.value) ||
        !exact_alive(held, own.value, child_.value, launcher_, desktop_, launcher_slot) ||
        !read_frame(endpoint.value, child_.value, response, static_cast<DWORD>(response.size()), cutoff, current, p)) return false;
    const auto child_cutoff = get(response, 233, 8);
    CandidateHandleWire handles{};
    for(size_t i=0;i<handles.size();++i)handles[i]=get(response,447+i*8,8);
#ifndef PRESSENSE_ENROLLMENT_INERT_FIXTURE
    if(std::any_of(handles.begin(),handles.end(),[](auto value){return value==0;}))return false;
#endif
    const auto accepted = child_cutoff <= expected.original_cutoff && admissible(child_cutoff) &&
        response == install(scope_, expected, launcher_, desktop_, *dir, nonce_, child_cutoff, handles) &&
        belongs(child_.value, job_.value) &&
        exact_alive(held, own.value, child_.value, launcher_, desktop_, launcher_slot) &&
        admissible(child_cutoff) && allowed(cutoff, current, p) && admissible(child_cutoff);
    if (accepted) {
        received_cutoff_ = child_cutoff < cutoff ? child_cutoff : cutoff;
        received_handles_=handles;
    }
    return accepted;
}

std::optional<DesktopEnrollment> DesktopEnrollment::attach(const HeldInstallation& held,
    const EnrollmentScope& proposed, std::uint64_t cutoff, EnrollmentCurrent current, void* p) noexcept {
    return attach_impl(held, proposed, cutoff, current, p, nullptr);
}

std::optional<DesktopEnrollment> DesktopEnrollment::attach_authorized(const HeldInstallation& held,
    const EnrollmentScope& proposed, std::uint64_t cutoff, EnrollmentCurrent current, void* p,
    EnrollmentStartupAuthority& authority) noexcept {
    return attach_impl(held, proposed, cutoff, current, p, &authority);
}

std::optional<DesktopEnrollment> DesktopEnrollment::attach_paired_authorized(
    const HeldInstallation& previous, const HeldInstallation& destination,
    const PairedEnrollmentStreams& streams, const EnrollmentScope& scope,
    std::uint64_t cutoff, EnrollmentCurrent current, void* context,
    EnrollmentStartupAuthority& authority) noexcept {
    const auto before = directory(previous), after = directory(destination);
    if (!before || !after || before == after) return {};
    const auto exact = streams;
    return attach_impl(destination, scope, cutoff, current, context, &authority, &previous, &exact);
}
std::optional<DesktopEnrollment> DesktopEnrollment::attach_shipped_authorized(
    const HeldInstallation& previous, const HeldInstallation& destination,
    const EnrollmentScope& scope, std::uint64_t cutoff, EnrollmentCurrent current, void* context,
    EnrollmentStartupAuthority& authority, PairedReadyEndpoints& out) noexcept {
    const auto before = directory(previous), after = directory(destination);
    if (!before || !after || before == after || out.input || out.output || out.enable) return {};
    return attach_impl(destination, scope, cutoff, current, context, &authority, &previous, nullptr, &out);
}
std::optional<DesktopEnrollment> DesktopEnrollment::attach_impl(
    const HeldInstallation& held, const EnrollmentScope& proposed, std::uint64_t cutoff,
    EnrollmentCurrent current, void* p, EnrollmentStartupAuthority* authority, const HeldInstallation* previous, const PairedEnrollmentStreams* streams, PairedReadyEndpoints* shipped) noexcept {
    if (!authority && !prestart_launcher_authority()) return {};
    const auto expected = proposed;
    const auto own_session = session();
    const auto dir = directory(held);
    if (!own_session || !dir || !valid(expected) || !allowed(cutoff, current, p)) return {};
    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    GetStartupInfoW(&startup);
    if (!(startup.dwFlags & STARTF_USESTDHANDLES)) return {};
    const auto parent = startup.hStdError;
    const auto& launcher_slot = previous ? *previous : held;
    // Preserve stdio routing for Enrollment; never read a Ready stream as
    // Enrollment, even if the mistaken pipe belongs to the same launcher.
    if (streams) {
        const HANDLE exact[] = {streams->challenge, streams->reply, streams->launcher,
            streams->ready_input, streams->ready_output, streams->enable};
        if (exact[0] != startup.hStdInput || exact[1] != startup.hStdOutput || exact[2] != parent) return {};
        for (size_t i=0; i<std::size(exact); ++i) {
            DWORD flags{};
            if (!GetHandleInformation(exact[i], &flags) || !(flags & HANDLE_FLAG_INHERIT)
                || !same_enable_object(exact[i], exact[i])) return {};
            for (size_t j=0; j<i; ++j) if (same_enable_object(exact[i], exact[j])) return {};
        }
    }
    DWORD parent_flags{};
    const auto launcher = launcher_slot.corroborate_inherited(parent, Role::launcher, *own_session);
    const auto own = real_self();
    const auto desktop = held.corroborate_inherited(own.value, Role::desktop, *own_session);
    if (!launcher || !desktop || launcher->pid == desktop->pid || launcher->creation > desktop->creation ||
        !GetHandleInformation(parent, &parent_flags) || !(parent_flags & HANDLE_FLAG_INHERIT) ||
        startup.hStdInput == startup.hStdOutput ||
        !server_pipe(startup.hStdInput, launcher->pid) || !server_pipe(startup.hStdOutput, launcher->pid)) return {};

    const auto both_alive = [&] {
        return launcher_slot.corroborate_inherited(parent, Role::launcher, *own_session) == launcher &&
            held.corroborate_inherited(own.value, Role::desktop, *own_session) == desktop;
    };
    if (streams && (!server_pipe(streams->ready_input, launcher->pid) ||
        !server_pipe(streams->ready_output, launcher->pid))) return {};
    if (authority && (!allowed(cutoff, current, p) ||
        !authority->authenticate_launcher(parent, launcher_slot, expected, cutoff) ||
        !allowed(cutoff, current, p) ||
        !both_alive() ||
        !allowed(cutoff, current, p))) return {};
    // Claim only the corroborated descriptors, once, before other threads.
    // The recorded startup fields may never be re-used after these handles
    // stop being inheritable, and stdio cannot expose the private pipe.
    if (!SetHandleInformation(startup.hStdInput, HANDLE_FLAG_INHERIT, 0) ||
        !SetHandleInformation(startup.hStdOutput, HANDLE_FLAG_INHERIT, 0) ||
        !SetHandleInformation(parent, HANDLE_FLAG_INHERIT, 0)) return {};
    DesktopEnrollment channel;
    Handle challenge(startup.hStdInput);
    channel.reply_ = Handle(startup.hStdOutput);
    channel.launcher_handle_ = Handle(parent);
    if (!SetStdHandle(STD_INPUT_HANDLE, INVALID_HANDLE_VALUE) ||
        !SetStdHandle(STD_OUTPUT_HANDLE, INVALID_HANDLE_VALUE) ||
        !SetStdHandle(STD_ERROR_HANDLE, INVALID_HANDLE_VALUE)) return {};
    Wire offer{};
    if (!read_frame(challenge.value, parent, offer, shipped ? paired_handshake : handshake, cutoff, current, p)) return {};
    const auto parent_cutoff = get(offer, 233, 8);
    const auto request=get(offer,base,8), ack=get(offer,base+8,8);
    std::copy_n(offer.begin()+201, channel.nonce_.size(), channel.nonce_.begin());
    auto expected_frame = startup_enrollment(expected,*launcher,*desktop,*dir,channel.nonce_,parent_cutoff,request,ack);
    PairedEnrollmentStreams promoted{};
    if (shipped) {
        promoted = {startup.hStdInput,startup.hStdOutput,parent,inherited_event(get(offer,handshake,8)),
            inherited_event(get(offer,handshake+8,8)),inherited_event(get(offer,handshake+16,8))};
        const HANDLE extra[] {promoted.ready_input,promoted.ready_output,promoted.enable};
        const HANDLE original[] {startup.hStdInput,startup.hStdOutput,parent,inherited_event(request),inherited_event(ack)};
        for (unsigned i=0;i<3;++i) {
            DWORD flags{};
            if (!GetHandleInformation(extra[i],&flags) || !(flags & HANDLE_FLAG_INHERIT)
                || !same_enable_object(extra[i],extra[i])) return {};
            for (auto h : original) if (same_enable_object(extra[i],h)) return {};
            for (unsigned j=0;j<i;++j) if (same_enable_object(extra[i],extra[j])) return {};
            put(expected_frame,handshake+i*8,handle_value(extra[i]),8);
        }
        if (!server_pipe(extra[0],launcher->pid) || !server_pipe(extra[1],launcher->pid)
            || WaitForSingleObject(extra[2],0) != WAIT_TIMEOUT) return {};
    }
    if (!nonzero(channel.nonce_) || !admissible(parent_cutoff) || (authority && parent_cutoff > cutoff) || ((streams || shipped) && parent_cutoff != cutoff) ||
        offer != expected_frame ||
        !both_alive() ||
        !allowed(cutoff, current, p) || !admissible(parent_cutoff)) return {};
    const auto quit_request=inherited_event(request), quit_ack=inherited_event(ack);
    if (quit_request==startup.hStdInput || quit_request==startup.hStdOutput ||
        quit_ack==startup.hStdInput || quit_ack==startup.hStdOutput) return {};
    if (streams) for (const auto h : {streams->ready_input, streams->ready_output, streams->enable})
        if (same_enable_object(h, quit_request) || same_enable_object(h, quit_ack)) return {};
    channel.prior_quit_=PriorQuitEndpoint::claim(quit_request,quit_ack,parent);
    if (!channel.prior_quit_ || !allowed(cutoff,current,p) || !admissible(parent_cutoff))return {};
    channel.scope_ = expected;
    if (shipped) {
        const HANDLE extra[] {promoted.ready_input,promoted.ready_output,promoted.enable};
        for (auto h : extra) if (!SetHandleInformation(h,HANDLE_FLAG_INHERIT,0)) return {};
        shipped->input = Handle(extra[0]);
        shipped->output = Handle(extra[1]);
        shipped->enable = Handle(extra[2]);
    }
    channel.startup_cutoff_ = parent_cutoff;
    channel.launcher_ = *launcher;
    channel.desktop_ = *desktop;
    return channel;
}

std::optional<PriorQuitEndpoint> DesktopEnrollment::take_prior_quit() noexcept {
    auto out=std::move(prior_quit_);
    prior_quit_.reset();
    return out;
}

std::optional<Handle> EnrollmentChannel::retire_previous(AcceptedInstall& accepted,
    const HeldInstallation& previous,const HeldInstallation& staged,HANDLE helper,HANDLE profile_pin,
    const std::wstring& profile,EnrollmentCurrent current,void* context) noexcept {
    if (!current || !prior_quit_ || !child_ || !job_ || accepted.nonce()!=nonce_ ||
        accepted.requester()!=desktop_ || accepted.enrollment()!=scope_ ||
        !accepted.current() || !current(context) || !accepted.candidate_pinned(staged) ||
        !accepted.current()) return {};
    struct State { AcceptedInstall& install; const HeldInstallation& staged; EnrollmentCurrent current; void* data; };
    State state{accepted,staged,current,context};
    const auto approved=[](void* opaque) noexcept {
        auto& s=*static_cast<State*>(opaque);
        return s.install.current() && s.current(s.data) && s.install.candidate_pinned(s.staged) &&
            s.install.current();
    };
    // The receiver never accepts a caller-supplied previous process or Job.
    return prior_quit_->retire_and_lock(previous,child_.value,helper,job_.value,desktop_.session,profile_pin,
        profile,accepted.cutoff(),approved,&state);
}

bool managed_install_scope_shape(const InstallScope& scope) noexcept { return valid(scope); }

bool DesktopEnrollment::binds_reservation(const HeldInstallation& held, const EnrollmentScope& expected,
    std::uint64_t cutoff, EnrollmentCurrent current, void* p, const HeldInstallation* launcher_slot) const noexcept {
    const auto own = real_self();
    return !used_ && reply_ && launcher_handle_ && scope_ == expected && allowed(cutoff, current, p) &&
        exact_alive(held, launcher_handle_.value, own.value, launcher_, desktop_, launcher_slot) && allowed(cutoff, current, p);
}

DesktopEnrollment::Send DesktopEnrollment::submit_reserved(
    const HeldInstallation& held, const InstallScope& proposed, const CandidateHandleWire& handles, std::uint64_t cutoff,
    EnrollmentCurrent current, void* p, const HeldInstallation* launcher_slot
) noexcept {
    if (used_) return Send::not_sent;
    used_ = true;
    const auto exact = proposed;
    Handle endpoint(std::move(reply_));
    const auto dir = directory(held);
    const auto own = real_self();
    if (!dir || !valid(exact) || cutoff > exact.original_cutoff || !allowed(cutoff, current, p) ||
        !exact_alive(held, launcher_handle_.value, own.value, launcher_, desktop_, launcher_slot) || !allowed(cutoff, current, p))
        return Send::not_sent;
    const auto wire = install(scope_, exact, launcher_, desktop_, *dir, nonce_, cutoff, handles);
    if (!write_frame(endpoint.value, wire, static_cast<DWORD>(wire.size()))) return Send::attempted;
#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
    if (exact.revision == 0xfeed) {
        unsigned char extra = 0x60;
        DWORD written{};
        if (!WriteFile(endpoint.value, &extra, 1, &written, nullptr) || written != 1) return Send::attempted;
    }
#endif
    return Send::written;
}

#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
bool DesktopEnrollment::submit(const HeldInstallation& held, const InstallScope& scope,
    std::uint64_t cutoff, EnrollmentCurrent current, void* p) noexcept {
    return submit_reserved(held, scope, {}, cutoff, current, p, nullptr) == Send::written;
}
#endif
}
