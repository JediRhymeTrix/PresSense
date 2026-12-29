#include "update_first_host_windows.hpp"
#include "update_initial_issuer_windows.hpp"
#include <bcrypt.h>
#include <algorithm>
#include <atomic>
#include <cstring>

#include <utility>

namespace pressense::bootstrap {
namespace {
// The process-wide factory cannot abandon an ambiguous child and open another
// issue attempt. A destroyed owner without positive retirement transfers custody.
struct FencedFactory {
    std::optional<HeldInstallation> installation;
    Handle child, job, endpoint;
};
FencedFactory fenced;
std::atomic_flag factory_busy;
#ifdef PRESSENSE_FIRST_HOST_INERT_FIXTURE
bool hold_retirement_proof{};
#endif
constexpr std::uint64_t max_initial_ms = 5000;
struct Receipt {
    std::array<char, 8> magic{};
    ChildIdentity issuer{}, launcher{};
    LUID issuer_logon{}, launcher_logon{};
    FILE_ID_INFO held_image{}, held_slot{};
    Digest nonce{};
    FirstInstallSubject subject{};
};
constexpr std::array<char, 8> magic{'P','S','F','S','T','0','0','1'};
static_assert(sizeof(Receipt) < 4096);
template<class T> bool nonzero(const T& v) noexcept {
    return std::any_of(v.begin(), v.end(), [](auto byte) { return byte != 0; });
}
bool same(ChildIdentity a, ChildIdentity b) noexcept {
    return a.pid == b.pid && a.session == b.session && a.creation == b.creation;
}
bool equal(LUID a, LUID b) noexcept {
    return a.LowPart == b.LowPart && a.HighPart == b.HighPart;
}
bool equal(const FILE_ID_INFO& a, const FILE_ID_INFO& b) noexcept {
    return a.VolumeSerialNumber == b.VolumeSerialNumber &&
        std::memcmp(a.FileId.Identifier, b.FileId.Identifier, sizeof(a.FileId.Identifier)) == 0;
}
std::optional<ChildIdentity> live_identity(HANDLE process) noexcept {
    if (WaitForSingleObject(process, 0) != WAIT_TIMEOUT) return {};
    ChildIdentity id{};
    id.pid = GetProcessId(process);
    FILETIME born{}, exit{}, kernel{}, user{};
    if (!id.pid || !ProcessIdToSessionId(id.pid, &id.session) || !id.session ||
        !GetProcessTimes(process, &born, &exit, &kernel, &user)) return {};
    id.creation = (static_cast<std::uint64_t>(born.dwHighDateTime) << 32) | born.dwLowDateTime;
    return id;
}
std::optional<LUID> logon(HANDLE process) noexcept {
    Handle token;
    TOKEN_STATISTICS statistics{};
    DWORD count{};
    if (!OpenProcessToken(process, TOKEN_QUERY, &token.value) ||
        !GetTokenInformation(token.value, TokenStatistics, &statistics, sizeof(statistics), &count)) return {};
    return statistics.AuthenticationId;
}
bool current(const FirstInstallSubject& subject, EnrollmentCurrent check, void* ctx) noexcept {
    const auto deadline = subject.release.original_cutoff;
    const auto now = GetTickCount64();
    return check && now < deadline && deadline - now <= max_initial_ms &&
        check(ctx) && GetTickCount64() < deadline;
}
bool valid(const FirstInstallSubject& s) noexcept {
    return managed_install_scope_shape(s.release) && s.enrollment.generation &&
        nonzero(s.enrollment.install) && nonzero(s.enrollment.slot) &&
        nonzero(s.enrollment.build) && nonzero(s.enrollment.profile) &&
        std::all_of(s.inventory.begin(), s.inventory.end(), nonzero<Digest>);
}
// No production provider is provisioned yet. Importantly, the fixture path
// cannot be enabled by a command, path, environment value, or package asset.
// A real implementation must authenticate the publisher/repo/release and all
// exact roles externally AND vouch for the issuer process on the child side.
bool trusted_issuer(HANDLE issuer, const HeldInstallation& held, const FirstInstallSubject& s) noexcept {
#ifdef PRESSENSE_FIRST_HOST_INERT_FIXTURE
    return live_identity(issuer).has_value() && s.inventory == held.pinned_inventory();
#else
    (void)issuer; (void)held; (void)s;
    return false;
#endif
}
bool file_id(HANDLE h, FILE_ID_INFO& info) noexcept {
    return GetFileInformationByHandleEx(h, FileIdInfo, &info, sizeof(info));
}
bool pipe_server(HANDLE h, DWORD issuer) noexcept {
    DWORD flags{};
    ULONG pid{};
    return GetFileType(h) == FILE_TYPE_PIPE && GetHandleInformation(h, &flags) &&
        (flags & HANDLE_FLAG_INHERIT) && GetNamedPipeServerProcessId(h, &pid) && issuer == pid;
}
bool sealed_job_empty(HANDLE h) noexcept {
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION stats{};
    return QueryInformationJobObject(h, JobObjectBasicAccountingInformation, &stats, sizeof(stats), nullptr) &&
        !stats.ActiveProcesses;
}
bool read_once(HANDLE pipe, void* out, DWORD size, HANDLE peer, const FirstInstallSubject& s,
        EnrollmentCurrent check, void* ctx) noexcept {
    DWORD available{}, used{};
    while (current(s, check, ctx)) {
        if (!PeekNamedPipe(pipe, nullptr, 0, nullptr, &available, nullptr)) {
            return GetLastError() == ERROR_BROKEN_PIPE && used == size &&
                WaitForSingleObject(peer, 0) == WAIT_TIMEOUT && current(s, check, ctx);
        }
        if (available > size - used) return false;
        if (available) {
            DWORD read{};
            if (!ReadFile(pipe, static_cast<unsigned char*>(out) + used, available, &read, nullptr) ||
                !read || read > available) return false;
            used += read;
        } else if (WaitForSingleObject(peer, 5) != WAIT_TIMEOUT) return false;
    }
    return false;
}
// Typed sender only, after irreversible parked custody reservation. The
// exact process handle stays pinned, so a scheduling-delayed read after its
// natural exit can still observe the nonce and true EOF. Never discard data.
bool read_registered_ack(HANDLE pipe, Digest& out, HANDLE exact_peer,const FirstInstallSubject& subject,
    EnrollmentCurrent check,void* ctx) noexcept {
    const auto valid_peer = [&]() noexcept {
        const auto state=WaitForSingleObject(exact_peer,0);
        DWORD code{};
        return state==WAIT_TIMEOUT || (state==WAIT_OBJECT_0 && GetExitCodeProcess(exact_peer,&code) && code==0);
    };
    DWORD used{};
    while(current(subject,check,ctx)){
        DWORD available{};
        if(!PeekNamedPipe(pipe,nullptr,0,nullptr,&available,nullptr)){
            const auto error=GetLastError();
            return error==ERROR_BROKEN_PIPE && used==out.size() && valid_peer() && current(subject,check,ctx);
        }
        if(available>out.size()-used || !valid_peer())return false;
        if(!available){Sleep(1);continue;}
        DWORD read{};
        if(!ReadFile(pipe,out.data()+used,available,&read,nullptr) || !read || read>available)return false;
        used+=read;
    }
    return false;
}
bool write_once(HANDLE pipe, const void* bytes, DWORD n) noexcept {
    DWORD written{};
    return WriteFile(pipe, bytes, n, &written, nullptr) && written == n;
}
}

bool FirstInstallerHost::launch(const std::wstring& root, const FirstInstallSubject& input,
        EnrollmentCurrent check, void* ctx) noexcept {
    return launch_impl(root, input, check, ctx, nullptr);
}

FirstInstallerHost::FirstInstallerHost() = default;

bool FirstInstallerHost::launch_authenticated(InitialIssuerAdmission&& admission, const FirstInstallSubject& input,
        EnrollmentCurrent check, void* ctx,FirstAcknowledgmentCustodian* custodian) noexcept {
    if (authenticated_ || launched_) return false;
    try {
        authenticated_ = std::make_unique<InitialIssuerAdmission>(std::move(admission));
        return launch_impl(authenticated_->target().bound_directory(),input,check,ctx,authenticated_.get(),custodian);
    } catch (...) { return false; }
}

bool FirstInstallerHost::launch_impl(const std::wstring& root, const FirstInstallSubject& input,
        EnrollmentCurrent check, void* ctx, InitialIssuerAdmission* admission,FirstAcknowledgmentCustodian* custodian) noexcept {
    try {
        const auto subject = input;
        const auto self = GetCurrentProcess();
        if (launched_ || !valid(subject) || !current(subject, check, ctx)) return false;
        auto held = HeldInstallation::pin(root, subject.inventory);
        if (!held) return false;
        if (admission) {
            Handle actual;
            if (!DuplicateHandle(self, self, self, &actual.value, PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,
                FALSE, 0) || !admission->matches_issuer(actual.value) ||
                !admission->consume(subject, check, ctx)) return false;
        } else if (!trusted_issuer(self, *held, subject)) return false;
        struct SourceScope {
            const FirstInstallSubject& subject;
            InitialIssuerAdmission* authority;
            EnrollmentCurrent original;
            void* context;
        } lease{subject, admission, check, ctx};
        const auto signed_current = [](void* opaque) noexcept {
            const auto& scope = *static_cast<const SourceScope*>(opaque);
            return scope.authority ? scope.authority->still_current(scope.subject, scope.original, scope.context)
                : current(scope.subject, scope.original, scope.context);
        };
        if (!signed_current(&lease)) return false;
        const auto issuer = live_identity(self);
        const auto issuer_token = logon(self);
        Receipt receipt{};
        if (!issuer || !issuer_token || !file_id(held->image(Role::launcher), receipt.held_image) ||
            !file_id(held->held_directory(), receipt.held_slot) ||
            BCryptGenRandom(nullptr, receipt.nonce.data(), static_cast<ULONG>(receipt.nonce.size()),
                BCRYPT_USE_SYSTEM_PREFERRED_RNG) != 0 || !nonzero(receipt.nonce)) return false;
        receipt.magic = magic;
        receipt.issuer = *issuer;
        receipt.issuer_logon = *issuer_token;
        receipt.subject = subject;

        Handle job(CreateJobObjectW(nullptr, nullptr)), inherited_issuer;
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION policy{};
        policy.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if (!job || !SetInformationJobObject(job.value, JobObjectExtendedLimitInformation, &policy, sizeof(policy)) ||
            !sealed_job_empty(job.value) ||
            !DuplicateHandle(self, self, self, &inherited_issuer.value,
                PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, TRUE, 0)) return false;
        SECURITY_ATTRIBUTES inherit{sizeof(inherit), nullptr, TRUE};
        HANDLE r{}, w{};
        if (!CreatePipe(&r, &w, &inherit, 4096)) return false;
        Handle input_pipe(r), receipt_sink(w);
        if (!SetHandleInformation(w, HANDLE_FLAG_INHERIT, 0) || !CreatePipe(&r, &w, &inherit, 4096)) return false;
        Handle ack(r), output_pipe(w);
        if (!SetHandleInformation(r, HANDLE_FLAG_INHERIT, 0)) return false;
        SIZE_T attr_size{};
        (void)InitializeProcThreadAttributeList(nullptr, 2, 0, &attr_size);
        if (!attr_size || attr_size > 65536) return false;
        std::vector<unsigned char> storage(attr_size);
        auto attrs = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.data());
        if (!InitializeProcThreadAttributeList(attrs, 2, 0, &attr_size)) return false;
        struct AttrDrop {
            LPPROC_THREAD_ATTRIBUTE_LIST ptr;
            ~AttrDrop() { DeleteProcThreadAttributeList(ptr); }
        } drop{attrs};
        HANDLE inherited[]{input_pipe.value, output_pipe.value, inherited_issuer.value};
        if (!UpdateProcThreadAttribute(attrs, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherited,
                sizeof(inherited), nullptr, nullptr) ||
            !UpdateProcThreadAttribute(attrs, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST, &job.value,
                sizeof(HANDLE), nullptr, nullptr)) return false;
        STARTUPINFOEXW startup{};
        startup.StartupInfo.cb = sizeof(startup);
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = inherited[0];
        startup.StartupInfo.hStdOutput = inherited[1];
        startup.StartupInfo.hStdError = inherited[2];
        startup.lpAttributeList = attrs;
        PROCESS_INFORMATION created{};
        struct Gate {
            bool transfer = false;
            ~Gate() { if (!transfer) factory_busy.clear(); }
        };
        if (factory_busy.test_and_set()) return false;
        Gate gate;
        const auto exe = held->bound_directory() + L"\\pressense-launcher.exe";
        auto command = L"\"" + exe + L"\"";
        if (!held->unchanged() || !signed_current(&lease) ||
            !CreateProcessW(exe.c_str(), command.data(), nullptr, nullptr, TRUE,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW,
                nullptr, held->bound_directory().c_str(), &startup.StartupInfo, &created)) return false;

        // All post-create failures share the exact retained root and job.
        child_ = Handle(created.hProcess);
        job_ = std::move(job);
        ack_ = std::move(ack);
        launched_ = true;
        gate.transfer = true;
        held_ = std::move(held);
        Handle thread(created.hThread);
        const auto child_id = held_->corroborate_parked(child_.value, Role::launcher, issuer->session);
        const auto child_token = logon(child_.value);
        BOOL belongs{};
        if (!child_id || child_id->pid != created.dwProcessId || child_id->creation < issuer->creation ||
            !child_token || !equal(*child_token, *issuer_token) || GetProcessIdOfThread(thread.value) != child_id->pid ||
            !IsProcessInJob(child_.value, job_.value, &belongs) || !belongs) return false;
        receipt.launcher = *child_id;
        receipt.launcher_logon = *child_token;
        // Keep the measured parent-side admission in force for both stages.
        // This tuple is captured once while the actual process is parked.
        const auto capture = [&](Handle& peer,Handle& held_job,Handle& endpoint) {
            auto target=held_->retain_verified_readonly();
            FILE_ID_INFO image{},slot{};
            if (!target || !file_id(target->image(Role::launcher),image)
                || !file_id(target->held_directory(),slot) || !equal(image,receipt.held_image)
                || !equal(slot,receipt.held_slot) || !DuplicateHandle(self,child_.value,self,&peer.value,
                    PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,0)
                || !DuplicateHandle(self,job_.value,self,&held_job.value,JOB_OBJECT_QUERY,FALSE,0)
                || !DuplicateHandle(self,ack_.value,self,&endpoint.value,FILE_READ_DATA|SYNCHRONIZE,FALSE,0)
                || !signed_current(&lease))return std::optional<HeldInstallation>{};
            return target;
        };
        Handle observed_peer,observed_job,observed_ack;
        std::optional<HeldInstallation> observed_target;
        if(custodian){
            if(!admission || !signed_current(&lease) || !held_->unchanged())return false;
            Handle parked_peer,parked_job,parked_ack;
            auto parked_target=capture(parked_peer,parked_job,parked_ack);
            observed_target=capture(observed_peer,observed_job,observed_ack);
            if(!parked_target || !observed_target ||
                held_->corroborate_parked(child_.value,Role::launcher,issuer->session)!=child_id)return false;
            auto parked=ParkedFirstAcknowledgment(subject,std::move(*parked_target),receipt.launcher,
                std::move(parked_peer),std::move(parked_job),std::move(parked_ack));
            if(!custodian->retain_parked_first(std::move(parked)) || !signed_current(&lease) ||
                held_->corroborate_parked(child_.value,Role::launcher,issuer->session)!=child_id)return false;
        }
        input_pipe = {};
        output_pipe = {};
        inherited_issuer = {};
        if (!signed_current(&lease) || !write_once(receipt_sink.value, &receipt, sizeof(receipt))) return false;
        receipt_sink = {};
        if (!signed_current(&lease) || ResumeThread(thread.value) != 1) return false;
        Digest proof{};
        const auto received = custodian
            ? read_registered_ack(ack_.value,proof,child_.value,subject,signed_current,&lease)
            : read_once(ack_.value,proof.data(),static_cast<DWORD>(proof.size()),child_.value,subject,signed_current,&lease);
        if (!received || proof!=receipt.nonce || !signed_current(&lease)) return false;
        if (!custodian) return true; // Existing qualification-only ACK path.
        // The issuer saw the real ACK, under the same authentically held
        // original scope. Before returning, pass exact read-only observations
        // to the separately commissioned supervisor, not to the child.
        custody_ack_observed_=true;
        custody_cutoff_=subject.release.original_cutoff;
        if (!observed_target || !observed_target->unchanged() || !signed_current(&lease))return false;
        auto acknowledgment=ObservedFirstAcknowledgment(subject,std::move(*observed_target),receipt.launcher,
            std::move(observed_peer),std::move(observed_job),std::move(observed_ack));
        return custodian->retain_observed_first(std::move(acknowledgment))&&signed_current(&lease);
    } catch (...) { return false; }
}

#ifdef PRESSENSE_FIRST_HOST_INERT_FIXTURE
void fixture_first_host_retirement_blocked(bool value) noexcept { hold_retirement_proof = value; }
#endif

bool ObservedFirstAcknowledgment::original_naturally_retired() const noexcept {
    DWORD exit{},pending{};
    return launcher_ && job_ && ack_ && target_.unchanged()
        && WaitForSingleObject(launcher_.value,0)==WAIT_OBJECT_0
        && GetExitCodeProcess(launcher_.value,&exit) && exit==0 && sealed_job_empty(job_.value)
        && !PeekNamedPipe(ack_.value,nullptr,0,nullptr,&pending,nullptr) && GetLastError()==ERROR_BROKEN_PIPE;
}

bool FirstInstallerHost::retire() noexcept {
#ifdef PRESSENSE_FIRST_HOST_INERT_FIXTURE
    if (child_ && hold_retirement_proof) return false;
#endif
    if (!child_) return !job_ && !ack_;
    if (!custody_ack_observed_ && WaitForSingleObject(child_.value, 0) == WAIT_TIMEOUT)
        (void)TerminateProcess(child_.value, ERROR_CANCELLED);
    const auto started = GetTickCount64();
    bool discarded_ack{};
    for (;;) {
        if (WaitForSingleObject(child_.value, 5) == WAIT_OBJECT_0 && sealed_job_empty(job_.value)) {
            DWORD exit{},pending{};
            if (custody_ack_observed_ && (!GetExitCodeProcess(child_.value,&exit) || exit!=0))return false;
            if (!PeekNamedPipe(ack_.value, nullptr, 0, nullptr, &pending, nullptr)) {
                if (GetLastError() != ERROR_BROKEN_PIPE) return false;
                break;
            }
            if (pending) {
                Digest discarded{};
                DWORD read{};
                if (custody_ack_observed_ || discarded_ack || pending > discarded.size() ||
                    !ReadFile(ack_.value, discarded.data(), pending, &read, nullptr) || read != pending)
                    return false;
                discarded_ack = true;
                continue;
            }
        }
        const auto now=GetTickCount64();
        if (now-started>=350 || (custody_ack_observed_ && now>=custody_cutoff_))return false;
        Sleep(5);
    }
    ack_ = {}; job_ = {}; child_ = {}; held_.reset(); factory_busy.clear();
    return true;
}

FirstInstallerHost::~FirstInstallerHost() {
    if (child_ && !retire()) {
        fenced.installation = std::move(held_);
        fenced.child = std::move(child_);
        fenced.job = std::move(job_);
        fenced.endpoint = std::move(ack_);
    }
}

#ifdef PRESSENSE_FIRST_HOST_INERT_FIXTURE
namespace {
thread_local void (*before_ack_probe)(void*) noexcept = nullptr;
thread_local void* before_ack_context{};
}
void fixture_first_host_before_ack(void (*probe)(void*) noexcept, void* context) noexcept {
    before_ack_probe = probe;
    before_ack_context = context;
}
#endif

static bool consume_first_installer_wire(const HeldInstallation& held, const FirstInstallSubject& expected,
        EnrollmentCurrent check, void* ctx, InitialIssuerAdmission* admission) noexcept {
    static std::atomic_flag consumed;
    const auto subject = expected;
    if (consumed.test_and_set() || !valid(subject) || !current(subject, check, ctx)) return false;
    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    GetStartupInfoW(&startup);
    if (!(startup.dwFlags & STARTF_USESTDHANDLES)) return false;
    const auto parent = startup.hStdError;
    const auto in = startup.hStdInput;
    const auto out = startup.hStdOutput;
    const auto self = GetCurrentProcess();
    const auto issuer = live_identity(parent);
    const auto issuer_logon = logon(parent);
    const auto local_logon = logon(self);
    if (!issuer || !issuer_logon || !local_logon || !equal(*issuer_logon, *local_logon) ||
        issuer->pid == GetCurrentProcessId() || !pipe_server(in, issuer->pid) || !pipe_server(out, issuer->pid) ||
        !current(subject, check, ctx)) return false;
    if (admission) {
        if (!admission->matches_issuer(parent) || !admission->consume(subject, check, ctx)) return false;
    } else if (!trusted_issuer(parent, held, subject)) return false;
    struct LiveReceipt {
        const FirstInstallSubject& subject;
        InitialIssuerAdmission* issuer;
        EnrollmentCurrent original;
        void* context;
    } lease{subject, admission, check, ctx};
    const auto still_live = [](void* opaque) noexcept {
        const auto& live = *static_cast<const LiveReceipt*>(opaque);
        return live.issuer ? live.issuer->still_current(live.subject, live.original, live.context)
            : current(live.subject, live.original, live.context);
    };
    DWORD parent_flags{};
    if (in == out || !GetHandleInformation(parent, &parent_flags) || !(parent_flags & HANDLE_FLAG_INHERIT) ||
        !SetHandleInformation(in, HANDLE_FLAG_INHERIT, 0) ||
        !SetHandleInformation(out, HANDLE_FLAG_INHERIT, 0) ||
        !SetHandleInformation(parent, HANDLE_FLAG_INHERIT, 0)) return false;
    // Take ownership only after the authenticated transport checks. No arbitrary
    // standard handle is closed by an ordinary direct/portable entry point.
    Handle receipt_source(in), ack_sink(out), inherited_parent(parent);
    if (!SetStdHandle(STD_INPUT_HANDLE, INVALID_HANDLE_VALUE) || !SetStdHandle(STD_OUTPUT_HANDLE, INVALID_HANDLE_VALUE) ||
        !SetStdHandle(STD_ERROR_HANDLE, INVALID_HANDLE_VALUE)) return false;
    Receipt receipt{};
    FILE_ID_INFO image{}, slot{};
    Handle real_self;
    if (!DuplicateHandle(self, self, self, &real_self.value,
        PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE, 0)) return false;
    const auto local = held.corroborate_inherited(real_self.value, Role::launcher, issuer->session);
    if (!local || !file_id(held.image(Role::launcher), image) || !file_id(held.held_directory(), slot) ||
        !read_once(in, &receipt, sizeof(receipt), parent, subject, still_live, &lease) ||
        receipt.magic != magic || receipt.subject != subject || !nonzero(receipt.nonce) ||
        !same(receipt.issuer, *issuer) || !same(receipt.launcher, *local) ||
        !equal(receipt.issuer_logon, *issuer_logon) || !equal(receipt.launcher_logon, *local_logon) ||
        !equal(receipt.held_image, image) || !equal(receipt.held_slot, slot) ||
        !still_live(&lease)) return false;
#ifdef PRESSENSE_FIRST_HOST_INERT_FIXTURE
    const auto probe = std::exchange(before_ack_probe, nullptr);
    const auto probe_context = std::exchange(before_ack_context, nullptr);
    if (probe) probe(probe_context);
#endif
    return still_live(&lease) &&
        write_once(out, receipt.nonce.data(), static_cast<DWORD>(receipt.nonce.size())) &&
        still_live(&lease);
}

bool consume_first_installer(const HeldInstallation& held, const FirstInstallSubject& expected,
        EnrollmentCurrent check, void* ctx) noexcept {
    return consume_first_installer_wire(held, expected, check, ctx, nullptr);
}

bool consume_authenticated_first_installer(InitialIssuerAdmission& owned,
    const FirstInstallSubject& expected, EnrollmentCurrent check, void* ctx) noexcept {
    // A single in-process attempt is enforced by the receiver and the claim.
    // The caller keeps the held issuer and target through its continuation.
    return consume_first_installer_wire(owned.target(), expected, check, ctx, &owned);
}
}
