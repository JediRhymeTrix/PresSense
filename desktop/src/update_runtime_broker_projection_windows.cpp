#include "update_runtime_broker_projection_windows.hpp"
#include <utility>

namespace pressense::bootstrap {
namespace {
constexpr DWORD readonly_peer=PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE;
Handle retain_native_process(HANDLE process,DWORD access) noexcept {
    if(!process||process==INVALID_HANDLE_VALUE)return {};
    Handle hold;
    const auto self=GetCurrentProcess();
    if(!DuplicateHandle(self,process,self,&hold.value,access,FALSE,0)||
        !same_enable_object(hold.value,process))return {};
    return hold;
}
}
std::shared_ptr<MeasuredRuntimeProjection> MeasuredRuntimeProjection::issuer(
    std::shared_ptr<RuntimeBrokerParkedOriginal> original) noexcept {
    try {
        if(!original)return {};
        return std::shared_ptr<MeasuredRuntimeProjection>(new MeasuredRuntimeProjection(std::move(original),{}));
    }catch(...){return {};}
}
std::shared_ptr<MeasuredRuntimeProjection> MeasuredRuntimeProjection::desktop(
    std::shared_ptr<RuntimeBrokerOriginal> original) noexcept {
    try {
        if(!original)return {};
        return std::shared_ptr<MeasuredRuntimeProjection>(new MeasuredRuntimeProjection({},std::move(original)));
    }catch(...){return {};}
}
std::optional<std::uint64_t> MeasuredRuntimeProjection::prepare(const ParkedRegularRuntime& source) noexcept {
    if(std::exchange(spent_,true)||!host_policy_||client_policy_||host_||
        source.launcher.pid!=GetCurrentProcessId()||source.desktop.pid==source.launcher.pid)return {};
    const auto scope=RuntimeBrokerScope{source.challenge,source.enrolled};
    const auto exact=source.parked_desktop_for_signal_transfer;
    auto p=retain_native_process(exact,readonly_peer|PROCESS_DUP_HANDLE);
    const auto& issuer=source.issuing_launcher;
    const auto& target=source.exact_child_images;
    // Never re-pin after CreateProcess: preserved pinned_after proves this
    // parked child was created after the original exact image was held.
    auto l=issuer.retain_verified_readonly(),d=target.retain_verified_readonly();
    BOOL member{};
    if(!p||!l||!d||!source.job_query||!IsProcessInJob(p.value,source.job_query,&member)||!member||
        !host_policy_->current(scope,source.launcher,source.desktop))return {};
    HANDLE signal{};
    host_=RuntimeBrokerHost::start(std::move(p),source.parked_thread_query,std::move(*l),std::move(*d),
        source.launcher,source.desktop,scope,source.original_cutoff,host_policy_,signal);
    if(!host_||!signal||signal==INVALID_HANDLE_VALUE)return {};
    return reinterpret_cast<ULONG_PTR>(signal);
}
std::shared_ptr<RuntimeBrokerWorker> MeasuredRuntimeProjection::admit(Handle&& signal,HANDLE exact_launcher,
    const HeldInstallation& issuer,const HeldInstallation& current,const ChildIdentity& launcher,
    const ChildIdentity& desktop,const EnrollmentScope& enrolled,const Digest& challenge,std::uint64_t cutoff) noexcept {
    if(std::exchange(spent_,true)||!client_policy_||host_policy_||desktop.pid!=GetCurrentProcessId()||
        launcher.pid==desktop.pid||!signal)return {};
    auto p=retain_native_process(exact_launcher,readonly_peer);
    auto l=issuer.retain_verified_readonly(),d=current.retain_verified_readonly();
    const RuntimeBrokerScope scope{challenge,enrolled};
    if(!p||!l||!d||!client_policy_->current(scope,launcher,desktop))return {};
    return open_runtime_broker_client(HeldRuntimeBrokerDesktopBoot{std::move(signal),std::move(p),
        std::move(*d),std::move(*l),launcher,desktop,scope,cutoff,client_policy_});
}
}