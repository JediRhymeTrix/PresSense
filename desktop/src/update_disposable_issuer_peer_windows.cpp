#include "update_disposable_issuer_peer_windows.hpp"
#include "update_disposable_native_owner_windows.hpp"
#include "update_launcher_dispatch_windows.hpp"
#include <algorithm>
#include <span>
#include <utility>

namespace pressense::bootstrap {
namespace {
bool within(std::uint64_t cutoff, EnrollmentCurrent current, void* context) noexcept {
    return cutoff && current && context && GetTickCount64() < cutoff && current(context)
        && GetTickCount64() < cutoff;
}

bool private_client_of(HANDLE client, const ChildIdentity& issuer) noexcept {
    const auto self = GetCurrentProcessId();
    if (!issuer.pid || issuer.pid == self || GetFileType(client) != FILE_TYPE_PIPE) return false;

    DWORD flags{}, handle_flags{};
    ULONG server_pid{}, client_pid{}, server_session{}, client_session{};
    return GetHandleInformation(client, &handle_flags) && !(handle_flags & HANDLE_FLAG_INHERIT)
        && GetNamedPipeInfo(client, &flags, nullptr, nullptr, nullptr) && !(flags & PIPE_SERVER_END)
        && GetNamedPipeServerProcessId(client, &server_pid) && server_pid == issuer.pid
        && GetNamedPipeClientProcessId(client, &client_pid) && client_pid == self
        && GetNamedPipeServerSessionId(client, &server_session) && server_session == issuer.session
        && GetNamedPipeClientSessionId(client, &client_session) && client_session == issuer.session
        && !(flags & PIPE_TYPE_MESSAGE) && PeekNamedPipe(client, nullptr, 0, nullptr, nullptr, nullptr);
}

// WPR1 is a disposable retirement observation only. All numeric fields
// are LE: magic, challenge, sealed scope digest, cutoff, pid, session, creation.
constexpr std::size_t receipt_size=4+32+32+8+4+4+8;
template<class T> T le(std::span<const unsigned char> bytes) noexcept {
    T value{};
    for (std::size_t i=0;i<sizeof(T);++i) value |= static_cast<T>(bytes[i]) << (i*8);
    return value;
}
bool record_matches(std::span<const unsigned char,receipt_size> frame, const Digest& challenge,
    const Digest& scope, std::uint64_t cutoff, ChildIdentity exact) noexcept {
    constexpr std::array<unsigned char,4> magic{'W','P','R','1'};
    return std::equal(magic.begin(),magic.end(),frame.begin())
        && std::equal(challenge.begin(),challenge.end(),frame.begin()+4)
        && std::equal(scope.begin(),scope.end(),frame.begin()+36)
        && le<std::uint64_t>(frame.subspan(68,8))==cutoff
        && le<DWORD>(frame.subspan(76,4))==exact.pid
        && le<DWORD>(frame.subspan(80,4))==exact.session
        && le<std::uint64_t>(frame.subspan(84,8))==exact.creation;
}
bool exact_retirement(HANDLE process, HANDLE job, ChildIdentity exact,DWORD expected_exit) noexcept {
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION count{};
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    DWORD exit_code{};
    FILETIME create{}, exit{}, kernel{}, user{};
    constexpr DWORD required=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    return exact.pid && exact.session && exact.creation && GetProcessId(process)==exact.pid
        && GetProcessTimes(process,&create,&exit,&kernel,&user)
        && ((std::uint64_t{create.dwHighDateTime} << 32)|create.dwLowDateTime)==exact.creation
        && WaitForSingleObject(process,0)==WAIT_OBJECT_0
        && GetExitCodeProcess(process,&exit_code) && exit_code==expected_exit
        && QueryInformationJobObject(job,JobObjectBasicAccountingInformation,&count,sizeof(count),nullptr)
        && count.TotalProcesses==1 && !count.ActiveProcesses
        && QueryInformationJobObject(job,JobObjectExtendedLimitInformation,&limits,sizeof(limits),nullptr)
        && limits.BasicLimitInformation.LimitFlags==required
        && limits.BasicLimitInformation.ActiveProcessLimit==1;
}
}

ProtectedDisposablePeer::ProtectedDisposablePeer(HeldInstallation&& tools, Handle&& verifier,
    Handle&& issuer, Handle&& client, ChildIdentity expected, const Digest& challenge,
    std::uint64_t cutoff, EnrollmentCurrent current, std::shared_ptr<void> context) noexcept
    : tools_(std::move(tools)), verifier_image_(std::move(verifier)), issuer_(std::move(issuer)),
      client_(std::move(client)), expected_(expected), challenge_(challenge), cutoff_(cutoff),
      current_(current), context_(std::move(context)) {}

bool ProtectedDisposablePeer::live() const noexcept {
    return issuer_ && client_ && verifier_image_ && expected_.creation && expected_.session
        && within(cutoff_, current_, context_.get())
        && measured_disposable_first_images(tools_, verifier_image_.value)
        && tools_.corroborate_inherited(issuer_.value, Role::launcher, expected_.session) == expected_
        && private_client_of(client_.value, expected_)
        && tools_.corroborate_inherited(issuer_.value, Role::launcher, expected_.session) == expected_
        && within(cutoff_, current_, context_.get());
}

std::optional<ProtectedDisposablePeer> ProtectedDisposablePeer::capture(HeldInstallation&& tools,
    Handle&& verifier, Handle&& issuer, Handle&& client, ChildIdentity expected, const Digest& challenge,
    std::uint64_t cutoff, EnrollmentCurrent current, std::shared_ptr<void> context) noexcept {
    ProtectedDisposablePeer peer(std::move(tools), std::move(verifier), std::move(issuer),
        std::move(client), expected, challenge, cutoff, current, std::move(context));
    if (challenge == Digest{} || !peer.live()) return {};
    return peer;
}

bool ProtectedDisposablePeer::verify_inherited_ingress_once(
    const disposable_ingress::Scope held, const Handle profile, std::uint64_t cap) noexcept {
    const auto deadline=std::min(cutoff_,cap);
    const auto timely=[&]() noexcept { return within(deadline,current_,context_.get()); };
    if(std::exchange(attempted_,true) || !profile || cutoff_!=held.original_cutoff || challenge_!=held.challenge
        || !timely() || !live() || !timely()) return false;
    DWORD session{};
    FILETIME birth{},exit{},kernel{},user{};
    const auto self=GetCurrentProcess();
    if (held.pid!=GetCurrentProcessId() || !ProcessIdToSessionId(held.pid,&session) || held.session!=session
        || !GetProcessTimes(self,&birth,&exit,&kernel,&user)
        || held.creation!=((std::uint64_t{birth.dwHighDateTime}<<32)|birth.dwLowDateTime)
        || HeldInstallation::digest_held_regular(profile.value)!=held.profile || !timely()) return false;
    std::array<unsigned char,disposable_ingress::size> record{};
    std::size_t filled{};
    while(timely()) {
        DWORD available{};
        if(!PeekNamedPipe(client_.value,nullptr,0,nullptr,&available,nullptr)) {
            if(GetLastError()!=ERROR_BROKEN_PIPE || filled!=record.size()
                || !disposable_ingress::matches(record,held,cap,GetTickCount64())
                || !measured_disposable_first_images(tools_,verifier_image_.value)
                || tools_.corroborate_inherited(issuer_.value,Role::launcher,expected_.session)!=expected_
                || HeldInstallation::digest_held_regular(profile.value)!=held.profile) return false;
            return timely();
        }
        if(available>record.size()-filled) return false;
        if(!available) { Sleep(5); continue; }
        DWORD received{};
        if(!ReadFile(client_.value,record.data()+filled,available,&received,nullptr)
            || !received || received>available) return false;
        filled+=received;
    }
    return false;
}

std::optional<ProtectedDisposableReceipt> ProtectedDisposablePeer::read_retirement_once(
    const Digest& challenge, std::uint64_t cutoff, const Digest& scope,
    HANDLE process, HANDLE job, ChildIdentity expected) noexcept {
    return read_retirement_impl(challenge,cutoff,scope,process,job,expected,0);
}
std::optional<ProtectedDisposableReceipt> ProtectedDisposablePeer::read_precommit_reverted_retirement_once(
    const disposable_ingress::Scope& requested,const DisposableRevertedObservation& independently_observed,
    HANDLE process,HANDLE job,ChildIdentity exact) noexcept {
    const auto scope=requested;
    if (!independently_observed.matches_original(scope) || exact!=ChildIdentity{scope.pid,scope.session,scope.creation}) {
        attempted_=true;
        return {};
    }
    auto receipt=read_retirement_impl(scope.challenge,scope.original_cutoff,independently_observed.signed_scope(),
        process,job,exact,static_cast<DWORD>(LauncherExit::disposable_precommit_reverted));
    return receipt && independently_observed.matches_original(scope)?std::move(receipt):std::nullopt;
}
std::optional<ProtectedDisposableReceipt> ProtectedDisposablePeer::read_retirement_impl(
    const Digest& challenge,std::uint64_t cutoff,const Digest& scope,HANDLE process,HANDLE job,ChildIdentity expected,
    DWORD expected_exit) noexcept {
    DWORD session{};
    BOOL member{};
    if (std::exchange(attempted_, true) || cutoff != cutoff_ || challenge != challenge_
        || scope == Digest{} || expected.session!=expected_.session || expected.pid==expected_.pid
        || !expected.pid || GetProcessId(process)!=expected.pid
        || !ProcessIdToSessionId(expected.pid,&session) || session!=expected.session
        || !IsProcessInJob(process,job,&member) || !member || !live()) return {};
    std::array<unsigned char,receipt_size> record{};
    std::size_t filled{};
    while (within(cutoff_,current_,context_.get())) {
        DWORD available{};
        if (!PeekNamedPipe(client_.value,nullptr,0,nullptr,&available,nullptr)) {
            if (GetLastError()!=ERROR_BROKEN_PIPE || filled!=record.size()
                || !record_matches(record,challenge,scope,cutoff,expected)
                || !within(cutoff_,current_,context_.get())) return {};
            // The issuer can close its pipe before the exact launcher has
            // signaled termination. Wait on that retained process only.
            for (;;) {
                if (!within(cutoff_,current_,context_.get())) return {};
                const auto now=GetTickCount64();
                if (now>=cutoff_) return {};
                const auto ready=WaitForSingleObject(process,static_cast<DWORD>((std::min)(cutoff_-now,std::uint64_t{20})));
                if (ready==WAIT_OBJECT_0) break;
                if (ready!=WAIT_TIMEOUT) return {};
            }
            if (!within(cutoff_,current_,context_.get()) || !exact_retirement(process,job,expected,expected_exit)
                || !within(cutoff_,current_,context_.get())) return {};
            return ProtectedDisposableReceipt{expected,challenge,scope,cutoff};
        }
        if (available>record.size()-filled) return {};
        if (!available) { Sleep(5); continue; }
        DWORD received{};
        if (!ReadFile(client_.value,record.data()+filled,available,&received,nullptr)
            || !received || received>available) return {};
        filled+=received;
    }
    return {};
}

}
