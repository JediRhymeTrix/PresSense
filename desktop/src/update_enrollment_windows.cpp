#include "update_enrollment_windows.hpp"
#include "update_first_host_windows.hpp"
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_DISPOSABLE_PROVISIONER)
#include "update_disposable_candidate_observer_windows.hpp"
#endif
#include "update_disposable_launcher_entry_windows.hpp"
#include "update_role6_desktop_prestart_windows.hpp"
#include "update_role6_witness_relay_windows.hpp"
#include "update_role6_enable_ack_windows.hpp"
#include "update_role6_desktop_admission_windows.hpp"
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
constexpr DWORD regular_handshake = paired_handshake + 8;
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
    const ReadyScope& scope, std::optional<ReadyObservation>& observed,bool require_regular_successor_broker) noexcept {
    const auto before = directory(previous), after = directory(destination);
    if (!before || !after || before == after || observed || !scope.consent ||
        scope.install != enrollment.install || scope.slot != enrollment.slot ||
        scope.build != enrollment.build || scope.profile != enrollment.profile) return {};
    const auto exact = scope;
    return launch_impl(destination, job, enrollment, cutoff, current, context,
        &authority,&previous,&ready,&enable,&exact,&observed,nullptr,nullptr,nullptr,require_regular_successor_broker);
}
bool EnrollmentChannel::retire_unenabled_active_pair() noexcept {
    try {
        std::unique_lock lock(failed_lock,std::try_to_lock);
        if(!lock.owns_lock() || !child_ || !job_ || !belongs(child_.value,job_.value) || !reap_failed_locked())
            return false;
        FailedLaunch owned{std::move(child_),std::move(job_)};
        request_retirement(owned);
        if(retired(owned,350))return true;
        failed_launch.emplace(std::move(owned));
        return false;
    }catch(...){return false;}
}
std::optional<EnrollmentChannel> EnrollmentChannel::launch_normal_same_slot_paired(
    const HeldInstallation& active,HANDLE job,const EnrollmentScope& enrollment,std::uint64_t cutoff,
    EnrollmentCurrent current,void* context,EnrollmentStartupAuthority& authority,
    ReadyPipe& ready,ManagedEnableGate& enable,const ReadyScope& expected,
    std::optional<ReadyObservation>& observed,ActiveRetirement& retirement) noexcept {
    retirement=ActiveRetirement::none;
    if(observed || !expected.consent || expected!=ReadyScope{enrollment.install,enrollment.slot,
        enrollment.build,enrollment.profile,expected.consent})return {};
    const auto scope=expected;
    // No historical launcher is substituted: the actual running launcher
    // is corroborated against the exact same active images as Desktop.
    return launch_impl(active,job,enrollment,cutoff,current,context,&authority,nullptr,
        &ready,&enable,&scope,&observed,nullptr,nullptr,&retirement);
}
std::optional<EnrollmentChannel> EnrollmentChannel::launch_disposable_paired_authorized(
    const ApprovedDisposableCapsule& signed_scope,const HeldInstallation& previous,const HeldInstallation& destination,
    HANDLE job,const EnrollmentScope& enrollment,std::uint64_t startup_cutoff,EnrollmentCurrent current,void* context,
    EnrollmentStartupAuthority& authority,ReadyPipe& pipes,ManagedEnableGate& gate,const ReadyScope& ready,
    std::optional<ReadyObservation>& observed,std::optional<TerminalRetirement>& retired,Role6CandidateObserverClient& witness) noexcept {
    const auto& plan=signed_scope.binding().plan;
    if (retired || !signed_scope.still_current() || startup_cutoff>signed_scope.original_cutoff()
        || enrollment!=EnrollmentScope{plan.installation,plan.next_slot,plan.approved_release,plan.previous_profile,enrollment.generation}
        || ready!=ReadyScope{plan.installation,plan.next_slot,plan.approved_release,plan.previous_profile,plan.consent_generation})
        return {};
    return launch_impl(destination,job,enrollment,startup_cutoff,current,context,&authority,&previous,
        &pipes,&gate,&ready,&observed,&retired,&witness);
}
std::optional<EnrollmentChannel> EnrollmentChannel::launch_impl(
    const HeldInstallation& held, HANDLE job, const EnrollmentScope& requested,
    std::uint64_t cutoff, EnrollmentCurrent current, void* p,
    EnrollmentStartupAuthority* authority, const HeldInstallation* previous,
    ReadyPipe* ready, ManagedEnableGate* enable, const ReadyScope* ready_scope,
    std::optional<ReadyObservation>* observed,std::optional<TerminalRetirement>* retirement,
    Role6CandidateObserverClient* witness,ActiveRetirement* active_retirement,
    bool require_regular_successor_broker) noexcept {
    try {
        if (static_cast<bool>(retirement)!=static_cast<bool>(witness)) return {};
#if !defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_DISPOSABLE_PROVISIONER)
        if (witness) return {};
#endif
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
            ActiveRetirement* active_retirement;
            bool active = true;
            ~Abort() {
                if (!active) return;
                FailedLaunch owned{std::move(child), std::move(job)};
                request_retirement(owned);
                const bool retired_exact=retired(owned,350);
                if(active_retirement)*active_retirement=retired_exact?ActiveRetirement::positively_retired:ActiveRetirement::pending;
                if(!retired_exact)failed_launch.emplace(std::move(owned));
            }
        } kill{channel.child_,channel.job_,active_retirement};
        inherited_input = {};
        inherited_output = {};
        inherited_launcher = {};

        const auto desktop = held.corroborate_parked(created.hProcess, Role::desktop, *own_session);
        if (!desktop || desktop->pid != created.dwProcessId ||
            GetProcessIdOfThread(created.hThread) != desktop->pid || !belongs(created.hProcess, channel.job_.value) ||
            BCryptGenRandom(nullptr, channel.nonce_.data(), static_cast<ULONG>(channel.nonce_.size()),
                BCRYPT_USE_SYSTEM_PREFERRED_RNG) != 0 ||
            !nonzero(channel.nonce_) || !allowed(cutoff, current, p)) return {};
        const bool needs_regular_broker=active_retirement||require_regular_successor_broker;
        std::optional<std::uint64_t> regular_signal;
        if(needs_regular_broker){
            Handle desktop_transfer,thread_query,job_query;
            if(!authority||!ready||witness||retirement||!allowed(cutoff,current,p)||
                !DuplicateHandle(self,channel.child_.value,self,&desktop_transfer.value,
                    PROCESS_QUERY_LIMITED_INFORMATION|PROCESS_DUP_HANDLE|SYNCHRONIZE,FALSE,0)||
                !DuplicateHandle(self,thread.value,self,&thread_query.value,THREAD_QUERY_LIMITED_INFORMATION,FALSE,0)||
                !DuplicateHandle(self,channel.job_.value,self,&job_query.value,JOB_OBJECT_QUERY,FALSE,0))return {};
            // Both endpoints use the challenge in the already bound startup
            // offer. No server creation or waiting in the ordinary UI.
            const ParkedRegularRuntime runtime{
                require_regular_successor_broker?RegularBrokerPurpose::committed_successor:RegularBrokerPurpose::same_slot,
                launcher_slot,held,desktop_transfer.value,thread_query.value,job_query.value,*launcher,*desktop,scope,channel.nonce_,cutoff};
            regular_signal=authority->prepare_regular_runtime_broker(runtime);
            if(!regular_signal||!*regular_signal||*regular_signal==(std::numeric_limits<std::uint64_t>::max)()||
                held.corroborate_parked(channel.child_.value,Role::desktop,*own_session)!=desktop||
                !belongs(channel.child_.value,channel.job_.value)||!allowed(cutoff,current,p))return {};
        }
        auto shipment = startup_enrollment(scope, *launcher, *desktop, *dir, channel.nonce_, cutoff,
            handle_value(handles[3]), handle_value(handles[4]));
        if (ready) for (unsigned i=0; i<3; ++i) put(shipment, handshake + i*8, handle_value(handles[5+i]), 8);
        if(regular_signal)put(shipment,paired_handshake,*regular_signal,8);
        const auto envelope_bytes=needs_regular_broker?regular_handshake:(ready?paired_handshake:handshake);
        if (!write_frame(challenge.value,shipment,envelope_bytes))return {};
        channel.prior_quit_->seal_inheritance();
        challenge = {};
        if (ready) {
            if (!allowed(cutoff, current, p) || !enable->bind_parked(held, created, channel.job_.value, *own_session)) return {};
            if (retirement) {
                auto exact_child=TerminalRetirement::hold(held,Role::desktop,created,channel.job_.value,*own_session);
                if (!exact_child || !allowed(cutoff,current,p)) return {};
                retirement->emplace(std::move(*exact_child));
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_DISPOSABLE_PROVISIONER)
                // This runs before ReadyPipe::observe can resume the real
                // candidate. Refusal retains normal exact abort/reap custody.
                if (!witness || !witness->offer_parked_once(held,created,channel.job_.value,cutoff,current,p)
                    || !allowed(cutoff,current,p)) return {};
#endif
            }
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

std::optional<EnrollmentChannel> EnrollmentChannel::launch_role6_from_issuer_once(
    const VerifiedOriginalRole6Launch& original,const DisposableEnrollmentOrigin& issuer,
    const HeldInstallation& logical,HANDLE exact_logical,HANDLE logical_job,const HeldInstallation& destination,IssuerParkedRole6Desktop& parked,
    const EnrollmentScope& expected,std::uint64_t cutoff,Handle& writer,EnrollmentCurrent current,void* lease,ReadyPipe* ready,ManagedEnableGate* enable,Role6WitnessRelay* witness, std::optional<ReadyObservation>* observed,std::optional<TerminalRetirement>* retirement) noexcept {
#if !defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
    (void)original;(void)issuer;(void)logical;(void)exact_logical;(void)logical_job;(void)destination;(void)parked;
    (void)expected;(void)cutoff;(void)writer;(void)current;(void)lease;(void)ready;(void)enable;(void)witness;(void)observed;(void)retirement;
    return {};
#else
    const bool candidate=ready!=nullptr;
    if (candidate!=static_cast<bool>(enable) || candidate!=static_cast<bool>(witness)
        || candidate!=static_cast<bool>(observed) || candidate!=static_cast<bool>(retirement)
        || (candidate && (*observed || *retirement))) return {};
    const auto purpose=candidate?disposable_desktop::Purpose::candidate:disposable_desktop::Purpose::predecessor;
    const auto& capsule=issuer.capsule;
    const auto& plan=capsule.binding().plan;
    const auto live=[&]() noexcept {
        return capsule.still_current() && cutoff<=capsule.effective_cutoff() && allowed(cutoff,current,lease)
            && capsule.still_current();
    };
    if (!original.verified || original.verified.get()!=&capsule || !valid(expected) || !writer || !live()
        || expected.install!=plan.installation || (expected.slot!=(candidate?plan.next_slot:plan.previous_slot)) || expected.profile!=plan.previous_profile || (candidate && expected.build!=plan.approved_release))
        return {};
    try {
        auto pipes=Role6IssuerEnrollmentPipes::create_once();
        auto quit=PriorQuitChannel::create();
        const auto location=directory(destination);
        if (!pipes || !quit || !location || !live()) return {};
        Role6DesktopPrestart prestart;
        if (!prestart.park_and_publish_once(original,issuer,logical,exact_logical,logical_job,destination,
            parked,purpose,*pipes,*quit,expected,cutoff,writer,current,lease,ready,enable)) return {};
        const auto child=parked.identity();
        const auto& scope=capsule.scope();
        const ChildIdentity launcher{scope.pid,scope.session,scope.creation};
        const auto still_parked=[&]() noexcept {
            BOOL inside{};
            return live() && child && destination.corroborate_parked(parked.native().hProcess,Role::desktop,child->session)==child
                && GetProcessIdOfThread(parked.native().hThread)==child->pid
                && IsProcessInJob(parked.native().hProcess,parked.exact_job(),&inside) && inside
                && logical.corroborate_inherited(exact_logical,Role::launcher,launcher.session)==launcher && live();
        };
        EnrollmentChannel channel;
        const auto own=GetCurrentProcess();
        if (!still_parked() || BCryptGenRandom(nullptr,channel.nonce_.data(),static_cast<ULONG>(channel.nonce_.size()),
                BCRYPT_USE_SYSTEM_PREFERRED_RNG)!=0 || !nonzero(channel.nonce_)
            || !DuplicateHandle(own,parked.native().hProcess,own,&channel.child_.value,
                PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,0)
            || !DuplicateHandle(own,parked.exact_job(),own,&channel.job_.value,JOB_OBJECT_QUERY,FALSE,0)) return {};
        const auto& aliases=parked.prior_quit_child_aliases();
        auto frame=startup_enrollment(expected,launcher,*child,*location,channel.nonce_,cutoff,aliases[0],aliases[1]);
        if (candidate) {
            const auto& extras=parked.ready_child_aliases();
            for (std::size_t i=0;i<extras.size();++i) put(frame,handshake+8*i,extras[i],8);
        }
        if (!still_parked() || !write_frame(pipes->challenge_writer(),frame,candidate?paired_handshake:handshake) || !still_parked()) return {};
        { auto close_for_eof=pipes->close_challenge_after_enrollment_once(); }
        quit->seal_inheritance();
        channel.prior_quit_.emplace(std::move(*quit));
        channel.reply_=pipes->take_reply_after_enrollment_once();
        channel.launcher_=launcher;channel.desktop_=*child;channel.scope_=expected;
        if (candidate) {
            auto exact=TerminalRetirement::hold(destination,Role::desktop,parked.native(),parked.exact_job(),child->session);
            if (!exact || !still_parked() || !enable->bind_parked(destination,parked.native(),parked.exact_job(),child->session)) return {};
            retirement->emplace(std::move(*exact));
            if (!witness->publish_live_once(capsule,launcher,*child,exact_logical,logical_job,
                parked.native().hProcess,parked.exact_job()) || !still_parked()) return {};
            const ReadyScope wanted{plan.installation,plan.next_slot,plan.approved_release,plan.previous_profile,plan.consent_generation};
            auto actual=ready->observe(destination,parked.native(),parked.exact_job(),child->session,wanted,cutoff,current,lease);
            if (!actual || !live()) return {};
            observed->emplace(std::move(*actual));
            channel.role6_enable_cutoff_=cutoff;
        } else {
            channel.disposable_prior_grant_=capsule.signed_material_digests()[0];
            channel.disposable_prior_cutoff_=capsule.original_cutoff();
            if (!still_parked() || ResumeThread(parked.native().hThread)!=1 || !live()) return {};
        }
        return channel;
    } catch (...) {return {};}
#endif
}

bool EnrollmentChannel::observe_role6_child_enable_once(const DisposableEnrollmentOrigin& origin,
    const HeldInstallation& logical_images,HANDLE logical_process,HANDLE logical_job,const HeldInstallation& child_images,EnrollmentCurrent check,void* state) noexcept {
#if !defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
    (void)origin;(void)logical_images;(void)logical_process;(void)logical_job;(void)child_images;(void)check;(void)state;return false;
#else
    if (std::exchange(role6_enable_observed_,true) || !reply_ || !child_ || !job_ || !check || !state
        || !logical_process || !logical_job || same_enable_object(logical_job,job_.value) || !role6_enable_cutoff_ || nonce_==Digest{}) return false;
    const auto& capsule=origin.capsule;
    const auto& signed_scope=capsule.scope();
    const auto& plan=capsule.binding().plan;
    const ChildIdentity logical{signed_scope.pid,signed_scope.session,signed_scope.creation};
    if (launcher_!=logical || desktop_.session!=logical.session || origin.issuer.session!=logical.session
        || scope_.install!=plan.installation || scope_.slot!=plan.next_slot
        || scope_.build!=plan.approved_release || scope_.profile!=plan.previous_profile
        || role6_enable_cutoff_>capsule.effective_cutoff()) return false;
    const auto current=[&]() noexcept {
        BOOL member{},in_logical{};
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{},launcher_limits{};
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION count{},launcher_count{};
        constexpr DWORD flags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        return capsule.still_current() && allowed(role6_enable_cutoff_,check,state)
            && origin.issuer.pid==GetCurrentProcessId()
            && origin.issuer_tools.corroborate_inherited(origin.exact_issuer,Role::launcher,desktop_.session)==origin.issuer
            && logical_images.corroborate_inherited(logical_process,Role::launcher,desktop_.session)==logical
            && IsProcessInJob(logical_process,logical_job,&in_logical) && in_logical
            && QueryInformationJobObject(logical_job,JobObjectExtendedLimitInformation,
                &launcher_limits,sizeof(launcher_limits),nullptr)
            && launcher_limits.BasicLimitInformation.LimitFlags==flags && launcher_limits.BasicLimitInformation.ActiveProcessLimit==1
            && QueryInformationJobObject(logical_job,JobObjectBasicAccountingInformation,
                &launcher_count,sizeof(launcher_count),nullptr)
            && launcher_count.TotalProcesses==1 && launcher_count.ActiveProcesses==1
            && child_images.corroborate_inherited(child_.value,Role::desktop,desktop_.session)==desktop_
            && IsProcessInJob(child_.value,job_.value,&member) && member
            && QueryInformationJobObject(job_.value,JobObjectExtendedLimitInformation,&limits,sizeof(limits),nullptr)
            && limits.BasicLimitInformation.LimitFlags==flags && limits.BasicLimitInformation.ActiveProcessLimit==1
            && QueryInformationJobObject(job_.value,JobObjectBasicAccountingInformation,&count,sizeof(count),nullptr)
            && count.TotalProcesses==1 && count.ActiveProcesses==1
            && capsule.still_current() && allowed(role6_enable_cutoff_,check,state);
    };
    if (!current() || !server_pipe(reply_.value,origin.issuer.pid)) return false;
    const auto expected=role6_enable_ack_frame(nonce_,capsule.signed_material_digests()[0],
        origin.issuer,logical,desktop_,capsule.original_cutoff(),role6_enable_cutoff_,scope_.generation);
    Role6EnableAckFrame raw{};
    std::size_t have{};
    while (current()) {
        DWORD present{},got{};
        if (!PeekNamedPipe(reply_.value,nullptr,0,nullptr,&present,nullptr)) {
            if (GetLastError()!=ERROR_BROKEN_PIPE || have!=raw.size() || raw!=expected || !current()) return false;
            reply_=Handle{};
            return current();
        }
        if (present>raw.size()-have) return false;
        if (!present) {Sleep(3);continue;}
        if (!ReadFile(reply_.value,raw.data()+have,present,&got,nullptr) || !got || got>present) return false;
        have+=got;
    }
    return false;
#endif
}

bool AcceptedInstall::current() const noexcept {
    const auto now = GetTickCount64();
    return child_ && job_ && now < cutoff_ && cutoff_ <= ticket_.original_cutoff;
}

bool AcceptedInstall::held_prior_job_is(HANDLE exact) const noexcept {
    return job_ && exact && same_enable_object(job_.value,exact);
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
std::optional<DesktopEnrollment> DesktopEnrollment::attach_authenticated_first_active(
    const HeldInstallation& active,const FirstInstallSubject& provided,const ReadyScope& requested,
    std::uint64_t cutoff,EnrollmentCurrent current,void* context,
    FirstActiveEnrollmentAuthority& original,PairedReadyEndpoints& out) noexcept {
    const auto exact=provided;
    const auto ready=requested;
    const auto& enrolled=exact.enrollment;
    if(out.input || out.output || out.enable || !enrolled.generation || exact.release.channel!=2
        || exact.release.flavor!=1 || !managed_install_scope_shape(exact.release)
        || ready!=ReadyScope{enrolled.install,enrolled.slot,enrolled.build,enrolled.profile,exact.release.consent}
        || !active.unchanged() || active.pinned_inventory()!=exact.inventory
        || !allowed(cutoff,current,context))return {};
    PairedReadyEndpoints staged;
    auto enrollment=attach_impl(active,enrolled,cutoff,current,context,&original,nullptr,nullptr,&staged,nullptr,nullptr,true);
    if(!enrollment || !allowed(cutoff,current,context) ||
        !enrollment->send_first_ready_once(staged,active,original,exact,ready,current,context))return {};
    enrollment->authenticated_first_ready_=true;
    out=std::move(staged);
    return enrollment;
}

std::optional<DesktopEnrollment> DesktopEnrollment::attach_committed_active_authorized(
    const HeldInstallation& active,const EnrollmentScope& provided,const ReadyScope& requested,
    std::uint64_t cutoff,EnrollmentCurrent current,void* context,
    CommittedActiveEnrollmentAuthority& original,PairedReadyEndpoints& out) noexcept {
    const auto enrolled=provided;
    const auto ready=requested;
    if (out.input || out.output || out.enable || !enrolled.generation || !ready.consent
        || ready != ReadyScope{enrolled.install,enrolled.slot,enrolled.build,enrolled.profile,ready.consent}
        || !active.unchanged() || !allowed(cutoff,current,context)) return {};
    PairedReadyEndpoints staged;
    // The approved actual launcher and this Desktop are pinned to the same
    // active physical slot. The separate shipped successor route still
    // rejects that slot and keeps its original, distinct prior requirement.
    auto enrollment=attach_impl(active,enrolled,cutoff,current,context,&original,nullptr,nullptr,&staged,nullptr,nullptr,true);
    if (!enrollment || !allowed(cutoff,current,context)
        || !enrollment->send_committed_ready_once(staged,active,original,ready,current,context)) return {};
    out=std::move(staged);
    return enrollment;
}

std::optional<DesktopEnrollment> DesktopEnrollment::attach_verified_runtime_successor_authorized(
    const HeldInstallation& prior,const HeldInstallation& next,const Plan& supplied,const EnrollmentScope& scope,
    const ReadyScope& requested,std::uint64_t cutoff,EnrollmentCurrent current,void* context,
    SuccessorEnrollmentAuthority& original,PairedReadyEndpoints& out) noexcept {
    const auto plan=supplied;
    const auto ready=requested;
    const auto a=directory(prior),b=directory(next);
    if(out.input||out.output||out.enable||!a||!b||a==b||plan.previous_slot==plan.next_slot
        ||!prior.unchanged()||!next.unchanged()||!scope.generation||!plan.consent_generation
        ||scope!=EnrollmentScope{plan.installation,plan.next_slot,plan.approved_release,plan.previous_profile,scope.generation}
        ||ready!=ReadyScope{scope.install,scope.slot,scope.build,scope.profile,plan.consent_generation}
        ||!allowed(cutoff,current,context))return {};
    PairedReadyEndpoints staged;
    auto enrollment=attach_impl(next,scope,cutoff,current,context,&original,&prior,nullptr,&staged,nullptr,nullptr,true);
    if(!enrollment||!allowed(cutoff,current,context)
        ||!enrollment->send_successor_ready_once(staged,prior,next,original,plan,ready,current,context))return {};
    enrollment->authenticated_successor_ready_=true;
    out=std::move(staged);
    return enrollment;
}
std::optional<DesktopEnrollment> DesktopEnrollment::attach_shipped_authorized(
    const HeldInstallation& previous, const HeldInstallation& destination,
    const EnrollmentScope& scope, std::uint64_t cutoff, EnrollmentCurrent current, void* context,
    EnrollmentStartupAuthority& authority, PairedReadyEndpoints& out) noexcept {
    const auto before = directory(previous), after = directory(destination);
    if (!before || !after || before == after || out.input || out.output || out.enable) return {};
    return attach_impl(destination, scope, cutoff, current, context, &authority, &previous, nullptr, &out);
}
std::optional<DesktopEnrollment> DesktopEnrollment::attach_disposable_authorized(
    const HeldInstallation& previous,const HeldInstallation& destination,const EnrollmentScope& scope,
    std::uint64_t cutoff,EnrollmentCurrent current,void* context,EnrollmentStartupAuthority& authority,
    const DisposableEnrollmentOrigin& configured,PairedReadyEndpoints* endpoints) noexcept {
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_DISPOSABLE_PROVISIONER)
    return attach_impl(destination,scope,cutoff,current,context,&authority,&previous,nullptr,endpoints,&configured);
#else
    (void)previous;(void)destination;(void)scope;(void)cutoff;(void)current;(void)context;
    (void)authority;(void)configured;(void)endpoints;return {};
#endif
}
std::optional<DesktopEnrollment> DesktopEnrollment::attach_role6_admitted(
    const VerifiedRole6DesktopAdmission& admitted,const EnrollmentScope& scope,
    EnrollmentStartupAuthority& authority,PairedReadyEndpoints* ready) noexcept {
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
    if(!admitted.still_current())return {};
    const auto& p=*admitted.pins();
    const auto& o=admitted.expected().offer;
    const bool prior=o.purpose==disposable_desktop::Purpose::predecessor;
    const auto& desktop=prior?*p.previous:*p.staged;
    const EnrollmentScope exact{o.binding.plan.installation,o.slot,o.build,o.binding.plan.previous_profile,o.generation};
    if(scope!=exact||prior==static_cast<bool>(ready))return {};
    const auto current=[](void* raw) noexcept {
        return static_cast<const VerifiedRole6DesktopAdmission*>(raw)->still_current();
    };
    return attach_impl(desktop,scope,o.effective,current,const_cast<VerifiedRole6DesktopAdmission*>(&admitted),
        &authority,p.previous.get(),nullptr,ready,nullptr,&admitted);
#else
    (void)admitted;(void)scope;(void)authority;(void)ready;return {};
#endif
}
std::optional<DesktopEnrollment> DesktopEnrollment::attach_impl(
    const HeldInstallation& held, const EnrollmentScope& proposed, std::uint64_t cutoff,
    EnrollmentCurrent current, void* p, EnrollmentStartupAuthority* authority, const HeldInstallation* previous,
    const PairedEnrollmentStreams* streams, PairedReadyEndpoints* shipped,const DisposableEnrollmentOrigin* configured,
    const VerifiedRole6DesktopAdmission* admitted,bool regular_broker) noexcept {
    if(regular_broker&&(!authority||!shipped||streams||configured||admitted))return {};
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
    const auto physical_live=[&]() noexcept {
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
        if(admitted) {
            const auto& expected=admitted->expected().offer;
            return authority&&launcher==expected.parent&&desktop==expected.child
                &&cutoff==expected.effective&&admitted->still_current();
        }
#endif
        if(!configured)return true;
        const auto& origin=*configured;
        const auto scope=origin.capsule.scope();
        BOOL member{},issuer_member{};
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION counts{};
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
        constexpr DWORD job_flags=JOB_OBJECT_LIMIT_ACTIVE_PROCESS|JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if(!authority||!launcher||!desktop||origin.issuer.pid==launcher->pid||origin.issuer.pid==desktop->pid
            ||origin.issuer.session!=*own_session||!origin.capsule.still_current()
            ||cutoff>origin.capsule.effective_cutoff()||scope.original_cutoff!=origin.capsule.original_cutoff()
            ||*launcher!=ChildIdentity{scope.pid,scope.session,scope.creation}
            ||launcher_slot.pinned_inventory()[static_cast<unsigned>(Role::launcher)]!=origin.capsule.launcher_digest())return false;
        return IsProcessInJob(parent,origin.logical_launcher_job,&member)&&member
            && IsProcessInJob(origin.exact_issuer,origin.logical_launcher_job,&issuer_member)&&!issuer_member
            && QueryInformationJobObject(origin.logical_launcher_job,JobObjectBasicAccountingInformation,&counts,sizeof(counts),nullptr)
            && counts.TotalProcesses==1&&counts.ActiveProcesses==1
            && QueryInformationJobObject(origin.logical_launcher_job,JobObjectExtendedLimitInformation,&policy,sizeof(policy),nullptr)
            && policy.BasicLimitInformation.LimitFlags==job_flags&&policy.BasicLimitInformation.ActiveProcessLimit==1
            && origin.issuer_tools.corroborate_inherited(origin.exact_issuer,Role::launcher,*own_session)==origin.issuer
            && measured_disposable_first_images(origin.issuer_tools,origin.verifier)
            && origin.capsule.still_current()&&allowed(cutoff,current,p);
    };
    if(!physical_live())return {};
    auto actual_pid=configured?configured->issuer.pid:(launcher?launcher->pid:0);
    auto actual_process=configured?configured->exact_issuer:parent;
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
    if(admitted) {actual_pid=admitted->expected().issuer.pid;actual_process=admitted->pins()->physical_issuer.value;}
#endif
    if (!launcher || !desktop || launcher->pid == desktop->pid || launcher->creation > desktop->creation ||
        !GetHandleInformation(parent, &parent_flags) || !(parent_flags & HANDLE_FLAG_INHERIT) ||
        startup.hStdInput == startup.hStdOutput ||
        !server_pipe(startup.hStdInput, actual_pid) || !server_pipe(startup.hStdOutput, actual_pid)) return {};

    const auto both_alive = [&] {
        return launcher_slot.corroborate_inherited(parent, Role::launcher, *own_session) == launcher &&
            held.corroborate_inherited(own.value, Role::desktop, *own_session) == desktop&&physical_live();
    };
    if (streams && (!server_pipe(streams->ready_input, actual_pid) ||
        !server_pipe(streams->ready_output, actual_pid))) return {};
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
    const auto bytes=regular_broker?regular_handshake:(shipped?paired_handshake:handshake);
    if (!read_frame(challenge.value,actual_process,offer,bytes,cutoff,current,p))return {};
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
        if (!server_pipe(extra[0],actual_pid) || !server_pipe(extra[1],actual_pid)
            || WaitForSingleObject(extra[2],0) != WAIT_TIMEOUT) return {};
    }
    HANDLE protected_wake=INVALID_HANDLE_VALUE;
    if(regular_broker){
        protected_wake=inherited_event(get(offer,paired_handshake,8));
        DWORD flags{};
        const HANDLE aliases[]{startup.hStdInput,startup.hStdOutput,parent,promoted.ready_input,promoted.ready_output,
            promoted.enable,inherited_event(request),inherited_event(ack)};
        if(!GetHandleInformation(protected_wake,&flags)||(flags&HANDLE_FLAG_INHERIT)||
            !same_enable_object(protected_wake,protected_wake))return {};
        for(const auto alias:aliases)if(same_enable_object(protected_wake,alias))return {};
        put(expected_frame,paired_handshake,handle_value(protected_wake),8);
    }
    if (!nonzero(channel.nonce_) || !admissible(parent_cutoff) || (authority && parent_cutoff > cutoff) || ((streams || shipped || configured || admitted) && parent_cutoff != cutoff) ||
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
    if(regular_broker){
        channel.regular_runtime_broker_=authority->admit_regular_runtime_broker(Handle(protected_wake),
            parent,launcher_slot,held,*launcher,*desktop,expected,channel.nonce_,parent_cutoff);
        if(!channel.regular_runtime_broker_||!both_alive()||!allowed(cutoff,current,p))return {};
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
