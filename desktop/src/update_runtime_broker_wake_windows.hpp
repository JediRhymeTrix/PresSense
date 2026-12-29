#pragma once
#include "update_active_broker_windows.hpp"
#include <thread>

namespace pressense::bootstrap {
// Existing protected launch owner witnesses original process and thread.
// The broker is a consumer of that parked authorization, not its source.
class RuntimeBrokerParkedOriginal : public RuntimeBrokerOriginal {
public:
    virtual bool admits_parked(HANDLE exact_process,HANDLE exact_thread,const ChildIdentity& launcher,
        const ChildIdentity& desktop,const RuntimeBrokerScope&,std::uint64_t original_cutoff) noexcept=0;
};

class RuntimeBrokerHost final {
public:
    RuntimeBrokerHost(const RuntimeBrokerHost&)=delete;
    ~RuntimeBrokerHost();
    // Called before Resume. On success target_signal belongs ONLY to the
    // exact parked Desktop. Deliver using the already authenticated handoff,
    // never argv/env; the existing launch owner reaps on handoff refusal.
    static std::unique_ptr<RuntimeBrokerHost> start(Handle parked,HANDLE exact_thread,
        HeldInstallation launcher_image,HeldInstallation desktop_image,ChildIdentity launcher,
        ChildIdentity desktop,RuntimeBrokerScope,std::uint64_t original_cutoff,
        std::shared_ptr<RuntimeBrokerParkedOriginal>,HANDLE& target_signal) noexcept;
private:
    RuntimeBrokerHost()=default;
    Handle cancel_;
    std::thread worker_;
};

// Transfers the already verified, signal-only event into the Desktop
// endpoint's existing measured scope. This creates no action consent.
std::shared_ptr<RuntimeBrokerOriginal> adopt_runtime_broker_wake(Handle signal,
    RuntimeBrokerScope,ChildIdentity launcher,ChildIdentity desktop,
    std::shared_ptr<RuntimeBrokerOriginal>) noexcept;
// Already measured native pre-Ready intake. The caller supplies the
// adapter's independently admitted original and the actual received Event.
struct HeldRuntimeBrokerDesktopBoot final {
    Handle signal, exact_launcher_process;
    HeldInstallation desktop_image, launcher_image;
    ChildIdentity launcher, desktop;
    RuntimeBrokerScope scope;
    std::uint64_t original_cutoff;
    std::shared_ptr<RuntimeBrokerOriginal> original;
};
std::shared_ptr<RuntimeBrokerWorker> open_runtime_broker_client(
    HeldRuntimeBrokerDesktopBoot&&) noexcept;
}
