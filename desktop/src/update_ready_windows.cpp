#include "update_ready_windows.hpp"
#include "update_first_host_windows.hpp"
#include "update_role6_enable_ack_windows.hpp"
#include "update_owner_enable_windows.hpp"
#include "update_transaction_windows.hpp"
#include "update_disposable_launcher_entry_windows.hpp"
#include "update_role6_issuer_pipe_windows.hpp"
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
#include "update_role6_desktop_admission_windows.hpp"
#endif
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
std::uint64_t get(const Wire& wire, size_t at, unsigned count) noexcept {
    std::uint64_t out{};
    for (unsigned i = 0; i != count; ++i) out |= static_cast<std::uint64_t>(wire[at+i]) << (i*8);
    return out;
}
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

std::optional<ReadyPipe> ReadyPipe::create_role6_issuer() noexcept {
#if defined(PRESSENSE_COMMISSIONED_DISPOSABLE_ROLE6_CANDIDATE_OBSERVER)
    auto challenge=Role6IssuerPipe::create_once(true),reply=Role6IssuerPipe::create_once(false);
    if (!challenge || !reply) return {};
    ReadyPipe pipes;
    pipes.input_=challenge->take_writer();
    pipes.input_child_=challenge->take_reader();
    pipes.output_=reply->take_reader();
    pipes.output_child_=reply->take_writer();
    return pipes;
#else
    return {};
#endif
}

std::optional<ReadyObservation> ReadyPipe::observe(const HeldInstallation& held, const PROCESS_INFORMATION& process,
    HANDLE job, DWORD session, const ReadyScope& scope, std::uint64_t cutoff,
    ReadyCurrent current, void* context) noexcept {
    return observe_impl(held,process,job,session,scope,cutoff,current,context,nullptr);
}
std::optional<ReadyObservation> ReadyPipe::observe_impl(const HeldInstallation& held, const PROCESS_INFORMATION& process,
    HANDLE job, DWORD session, const ReadyScope& scope, std::uint64_t cutoff,
    ReadyCurrent current, void* context,const ChildIdentity* admitted_running) noexcept {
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
    if (!id || (admitted_running&&(*admitted_running!=*id||WaitForSingleObject(process.hProcess,0)!=WAIT_TIMEOUT))
        || id->pid != process.dwProcessId || GetProcessIdOfThread(process.hThread) != id->pid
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
    if(admitted_running)v2_challenge_armed_=true;
    if(!allowed())return {};
    if(!admitted_running){
        if(ResumeThread(process.hThread)!=1)return {};
        resumed_child_=*id;
    }
    // An already admitted child ran, but that alone is not evidence of an
    // issuer-owned ResumeThread or a qualified negative readiness trial.
    challenge[8] = 1;
    Wire reply{};
    DWORD total{};
    for (;;) {
        if (!allowed()) return {};
        DWORD available{};
        if (!PeekNamedPipe(output_.value, nullptr, 0, nullptr, &available, nullptr)) {
            if (GetLastError() != ERROR_BROKEN_PIPE || total != reply.size() || reply != challenge) return {};
            ready_record_seen_=true;
            break;
        }
        if(admitted_running&&available)v2_output_seen_=true;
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

namespace {
template<class Current>
bool respond_held_ready_wire(HANDLE input,HANDLE output,ChildIdentity desktop,const ReadyScope& scope,
    Current&& current,bool issuer_configured) noexcept {
    Wire frame{};
    DWORD total{};
    for (;;) {
        if (!current()) return false;
        DWORD available{};
        if (!PeekNamedPipe(input,nullptr,0,nullptr,&available,nullptr)) {
            if (GetLastError()!=ERROR_BROKEN_PIPE || total!=frame.size()) return false;
            break;
        }
        if (available>frame.size()-total) return false;
        if (!available) { Sleep(5); continue; }
        DWORD got{};
        if (!ReadFile(input,frame.data()+total,available,&got,nullptr) || !got || got>available) return false;
        total+=got;
    }
    if (!current() || !std::equal(magic.begin(),magic.end(),frame.begin()) || frame[8]!=0
        || get(frame,9,4)!=desktop.pid || get(frame,13,4)!=desktop.session || get(frame,17,8)!=desktop.creation
        || get(frame,25,8)!=scope.consent
        || !std::equal(scope.install.begin(),scope.install.end(),frame.begin()+33)
        || !std::equal(scope.slot.begin(),scope.slot.end(),frame.begin()+65)
        || !std::equal(scope.build.begin(),scope.build.end(),frame.begin()+97)
        || !std::equal(scope.profile.begin(),scope.profile.end(),frame.begin()+129)
        || std::none_of(frame.begin()+161,frame.end(),[](auto b){ return b!=0; })) return false;
    frame[8]=1;
    DWORD mode=PIPE_NOWAIT;
    const bool valid_mode=issuer_configured
        ? GetNamedPipeHandleStateW(output,&mode,nullptr,nullptr,nullptr,nullptr,0)&&mode==PIPE_NOWAIT
        : SetNamedPipeHandleState(output,&mode,nullptr,nullptr);
    return valid_mode&&current()&&write_exact(output,frame)&&current();
}
}
bool DesktopEnrollment::send_role6_child_enable_ack_once(const PairedReadyEndpoints& streams,
    const VerifiedRole6DesktopAdmission& admission,EnrollmentCurrent guard,void* lease) noexcept {
#if !defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
    (void)streams;(void)admission;(void)guard;(void)lease;return false;
#else
    if (std::exchange(role6_enable_ack_attempted_,true) || !disposable_ready_attempted_ || !reply_ || !streams.enable || !role6_ack_enable_
        || !launcher_handle_ || !guard || !lease || nonce_==Digest{} || !admission.pins()) return false;
    const auto& proof=admission.expected();
    const auto& offer=proof.offer;
    const auto& plan=offer.binding.plan;
    const auto& pins=*admission.pins();
    if (offer.purpose!=disposable_desktop::Purpose::candidate || launcher_!=offer.parent
        || desktop_!=offer.child || desktop_.pid!=GetCurrentProcessId()
        || startup_cutoff_!=offer.effective || !pins.previous || !pins.staged
        || scope_!=EnrollmentScope{plan.installation,plan.next_slot,plan.approved_release,plan.previous_profile,offer.generation})
        return false;
    const auto current=[&]() noexcept {
        return GetTickCount64()<offer.effective && admission.still_current() && guard(lease)
            && WaitForSingleObject(launcher_handle_.value,0)==WAIT_TIMEOUT
            && WaitForSingleObject(pins.physical_issuer.value,0)==WAIT_TIMEOUT
            && admission.still_current() && GetTickCount64()<offer.effective;
    };
    ULONG server{},session{};
    DWORD info{};
    if (!current() || !same_enable_object(role6_ack_enable_.value,streams.enable.value) || WaitForSingleObject(streams.enable.value,0)!=WAIT_OBJECT_0
        || GetFileType(reply_.value)!=FILE_TYPE_PIPE
        || !GetNamedPipeServerProcessId(reply_.value,&server) || server!=proof.issuer.pid
        || !GetNamedPipeServerSessionId(reply_.value,&session) || session!=proof.issuer.session
        || !GetNamedPipeHandleStateW(reply_.value,&info,nullptr,nullptr,nullptr,nullptr,0) || !(info&PIPE_NOWAIT)
        || !corroborate_role6_committed_pair(*pins.previous,*pins.staged,plan,guard,lease)
        || !current() || WaitForSingleObject(streams.enable.value,0)!=WAIT_OBJECT_0) return false;
    // Only this independently confirmed post-Commit Enable edge writes R6E1.
    // The Ready output was already consumed and cannot carry a second verdict.
    const auto exact=role6_enable_ack_frame(nonce_,offer.grant,proof.issuer,launcher_,desktop_,
        offer.original,offer.effective,offer.generation);
    DWORD sent{};
    if (!WriteFile(reply_.value,exact.data(),static_cast<DWORD>(exact.size()),&sent,nullptr)
        || sent!=exact.size() || !current()) return false;
    reply_=Handle{};
    return current();
#endif
}

bool DesktopEnrollment::send_role6_admitted_ready_once(PairedReadyEndpoints& streams,
    const VerifiedRole6DesktopAdmission& grant,const ReadyScope& scope,ReadyCurrent guard,void* context) noexcept {
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
    auto input=std::move(streams.input);
    auto output=std::move(streams.output);
    if(std::exchange(disposable_ready_attempted_,true)||!input||!output||!streams.enable||!grant.still_current()
        ||!guard||!context||!launcher_handle_||!prior_quit_)return false;
    const auto& proof=grant.expected();
    const auto& offer=proof.offer;
    const auto& plan=offer.binding.plan;
    if(offer.purpose!=disposable_desktop::Purpose::candidate||startup_cutoff_!=offer.effective
        ||launcher_!=offer.parent||desktop_!=offer.child||desktop_.pid!=GetCurrentProcessId()
        ||scope!=ReadyScope{plan.installation,plan.next_slot,plan.approved_release,plan.previous_profile,plan.consent_generation}
        ||scope_!=EnrollmentScope{scope.install,scope.slot,scope.build,scope.profile,offer.generation})return false;
    ULONG in_server{},out_server{},in_session{},out_session{};
    if(GetFileType(input.value)!=FILE_TYPE_PIPE||GetFileType(output.value)!=FILE_TYPE_PIPE
        ||!GetNamedPipeServerProcessId(input.value,&in_server)||in_server!=proof.issuer.pid
        ||!GetNamedPipeServerProcessId(output.value,&out_server)||out_server!=proof.issuer.pid
        ||!GetNamedPipeServerSessionId(input.value,&in_session)||in_session!=proof.issuer.session
        ||!GetNamedPipeServerSessionId(output.value,&out_session)||out_session!=proof.issuer.session)return false;
    const auto cap=(std::min)(startup_cutoff_,GetTickCount64()+4500);
    const auto current=[&]() noexcept {
        return GetTickCount64()<cap&&grant.still_current()&&guard(context)&&WaitForSingleObject(launcher_handle_.value,0)==WAIT_TIMEOUT
            &&WaitForSingleObject(grant.pins()->physical_issuer.value,0)==WAIT_TIMEOUT&&grant.still_current()&&GetTickCount64()<cap;
    };
    const auto self=GetCurrentProcess();
    Handle exact_enable;
    if (!DuplicateHandle(self,streams.enable.value,self,&exact_enable.value,SYNCHRONIZE,FALSE,0)
        || !current() || !respond_held_ready_wire(input.value,output.value,desktop_,scope,current,true)) return false;
    role6_ack_enable_=std::move(exact_enable);
    return current();
#else
    (void)streams;(void)grant;(void)scope;(void)guard;(void)context;return false;
#endif
}
bool DesktopEnrollment::send_committed_ready_once(PairedReadyEndpoints& streams,const HeldInstallation& active,
    CommittedActiveEnrollmentAuthority& original,const ReadyScope& requested,EnrollmentCurrent guard,void* context) noexcept {
    struct Lease final {
        const DesktopEnrollment& enrollment;
        const HeldInstallation& active;
        CommittedActiveEnrollmentAuthority& original;
        const ReadyScope& exact;
        static bool holds(void* raw) noexcept {
            auto& x=*static_cast<Lease*>(raw);
            return x.original.retains_committed_ready(x.enrollment.launcher_handle_.value,x.active,x.enrollment.desktop_,
                x.enrollment.scope_,x.exact,x.enrollment.startup_cutoff_);
        }
    } lease{*this,active,original,requested};
    return send_normal_paired_ready(streams,active,active,requested,guard,context,Lease::holds,&lease);
}

bool DesktopEnrollment::send_first_ready_once(PairedReadyEndpoints& streams,const HeldInstallation& active,
    FirstActiveEnrollmentAuthority& original,const FirstInstallSubject& subject,const ReadyScope& requested,
    EnrollmentCurrent guard,void* context) noexcept {
    struct Lease final {
        const DesktopEnrollment& enrollment;
        const HeldInstallation& active;
        FirstActiveEnrollmentAuthority& original;
        const FirstInstallSubject& first;
        const ReadyScope& exact;
        static bool holds(void* raw) noexcept {
            auto& x=*static_cast<Lease*>(raw);
            return x.first.enrollment==x.enrollment.scope_ && x.active.pinned_inventory()==x.first.inventory
                && x.original.retains_first_ready(x.enrollment.launcher_handle_.value,x.active,
                    x.enrollment.desktop_,x.first,x.exact,x.enrollment.startup_cutoff_);
        }
    } lease{*this,active,original,subject,requested};
    return send_normal_paired_ready(streams,active,active,requested,guard,context,Lease::holds,&lease);
}

bool DesktopEnrollment::send_successor_ready_once(PairedReadyEndpoints& streams,const HeldInstallation& prior,
    const HeldInstallation& next,SuccessorEnrollmentAuthority& original,const Plan& plan,const ReadyScope& requested,
    EnrollmentCurrent guard,void* context) noexcept {
    struct Lease final {
        const DesktopEnrollment& self;
        const HeldInstallation &prior,&next;
        SuccessorEnrollmentAuthority& original;
        const Plan& plan;
        const ReadyScope& ready;
        static bool holds(void* opaque) noexcept {
            auto& x=*static_cast<Lease*>(opaque);
            return x.original.retains_successor_ready(x.self.launcher_handle_.value,x.prior,x.next,
                x.self.desktop_,x.plan,x.self.scope_,x.ready,x.self.startup_cutoff_);
        }
    } lease{*this,prior,next,original,plan,requested};
    return send_normal_paired_ready(streams,prior,next,requested,guard,context,Lease::holds,&lease);
}
bool DesktopEnrollment::send_normal_paired_ready(PairedReadyEndpoints& streams,
    const HeldInstallation& launcher,const HeldInstallation& active,
    const ReadyScope& requested,EnrollmentCurrent guard,void* context,EnrollmentCurrent retained,void* custody) noexcept {
    const auto exact=requested;
    auto input=std::move(streams.input);
    auto output=std::move(streams.output);
    if (std::exchange(committed_ready_attempted_,true) || !input || !output || !streams.enable
        || !guard || !context || !retained || !custody || !launcher_handle_ || !prior_quit_
        || desktop_.pid!=GetCurrentProcessId()
        || desktop_.session!=launcher_.session || !scope_.generation || !exact.consent
        || exact!=ReadyScope{scope_.install,scope_.slot,scope_.build,scope_.profile,exact.consent}) return false;
    ULONG in_pid{},out_pid{},in_session{},out_session{};
    if (GetFileType(input.value)!=FILE_TYPE_PIPE || GetFileType(output.value)!=FILE_TYPE_PIPE
        || !GetNamedPipeServerProcessId(input.value,&in_pid) || in_pid!=launcher_.pid
        || !GetNamedPipeServerProcessId(output.value,&out_pid) || out_pid!=launcher_.pid
        || !GetNamedPipeServerSessionId(input.value,&in_session) || in_session!=launcher_.session
        || !GetNamedPipeServerSessionId(output.value,&out_session) || out_session!=launcher_.session
        || WaitForSingleObject(streams.enable.value,0)!=WAIT_TIMEOUT) return false;
    const auto cap=(std::min)(startup_cutoff_,GetTickCount64()+4500);
    const auto current=[&]() noexcept {
        return GetTickCount64()<cap && guard(context) && active.unchanged() && launcher.unchanged()
            && launcher.corroborate_inherited(launcher_handle_.value,Role::launcher,launcher_.session)==launcher_
            && retained(custody)
            && guard(context) && GetTickCount64()<cap;
    };
    return current() && respond_held_ready_wire(input.value,output.value,desktop_,exact,current,false);
}

bool DesktopEnrollment::send_disposable_ready_once(PairedReadyEndpoints& streams,const ApprovedDisposableCapsule& grant,
    const ReadyScope& expected,ReadyCurrent guard,void* context) noexcept {
    // This is the shipped responder for the distinct scratch-only route.
    // The parentâ€™s nonce confirms transport identity, never admission.
    auto input=std::move(streams.input);
    auto output=std::move(streams.output);
    if(std::exchange(disposable_ready_attempted_,true) || !input || !output || !streams.enable
        || !grant.still_current() || !guard || !context || !launcher_handle_ || !prior_quit_) return false;
    const auto scope=expected;
    const auto& binding=grant.binding();
    const auto authority=grant.scope();
    if (!startup_cutoff_ || startup_cutoff_>grant.original_cutoff()
        || authority.original_cutoff!=grant.original_cutoff()
        || launcher_!=ChildIdentity{authority.pid,authority.session,authority.creation}
        || desktop_.pid!=GetCurrentProcessId() || desktop_.session!=authority.session
        || scope!=ReadyScope{binding.plan.installation,binding.plan.next_slot,binding.plan.approved_release,
            binding.plan.previous_profile,binding.plan.consent_generation}
        || scope_.install!=scope.install || scope_.slot!=scope.slot || scope_.build!=scope.build
        || scope_.profile!=scope.profile || !scope_.generation) return false;
    ULONG in_parent{},out_parent{};
    if (GetFileType(input.value)!=FILE_TYPE_PIPE || GetFileType(output.value)!=FILE_TYPE_PIPE
        || !GetNamedPipeServerProcessId(input.value,&in_parent) || in_parent!=launcher_.pid
        || !GetNamedPipeServerProcessId(output.value,&out_parent) || out_parent!=launcher_.pid) return false;
    const auto cap=(std::min)(startup_cutoff_,GetTickCount64()+4500);
    const auto current=[&]() noexcept {
        return GetTickCount64()<cap && grant.still_current() && guard(context) && grant.still_current()
            && WaitForSingleObject(launcher_handle_.value,0)==WAIT_TIMEOUT && GetTickCount64()<cap;
    };
    return respond_held_ready_wire(input.value,output.value,desktop_,scope,current,false);
}
}
