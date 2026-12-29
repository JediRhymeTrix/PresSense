#include "update_committed_desktop_bootstrap_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#include "update_active_broker_windows.hpp"
#include <new>

#include <algorithm>
#include <atomic>
#include <cstring>
#include <iterator>
#include <utility>

namespace pressense::bootstrap {
class SuccessorDesktopImageHold final {
public:
    static std::optional<HeldInstallation> retain(const HeldInstallation& held) noexcept {
        return held.retain_verified_readonly();
    }
};

namespace {
bool same_held_file(HANDLE first,HANDLE second) noexcept {
    FILE_ID_INFO a{},b{};
    return first&&second
        && GetFileInformationByHandleEx(first,FileIdInfo,&a,sizeof(a))
        && GetFileInformationByHandleEx(second,FileIdInfo,&b,sizeof(b))
        && a.VolumeSerialNumber && a.VolumeSerialNumber==b.VolumeSerialNumber
        && std::any_of(std::begin(a.FileId.Identifier),std::end(a.FileId.Identifier),[](auto item){return item!=0;})
        && std::memcmp(a.FileId.Identifier,b.FileId.Identifier,sizeof(a.FileId.Identifier))==0;
}
bool same_held_slot(const HeldInstallation& launcher,const HeldInstallation& desktop) noexcept {
    if(!launcher.unchanged() || !desktop.unchanged()
        || !same_held_file(launcher.held_directory(),desktop.held_directory())) return false;
    for(unsigned item=0;item<static_cast<unsigned>(Role::count);++item) {
        const auto role=static_cast<Role>(item);
        if(!same_held_file(launcher.image(role),desktop.image(role)))return false;
    }
    return launcher.unchanged()&&desktop.unchanged();
}
}
std::optional<CommittedDesktopStartup> acquire_first_desktop_startup_once(bool& claimed) noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set()){claimed=true;return {};}
    auto supplied=take_independent_first_desktop_boot_once(claimed);
    if(!supplied)return {};
    claimed=true;
    if(!standard_interactive_token())return {};
    auto& input=*supplied;
    struct Original final {
        HeldFirstDesktopBoot& boot;
        static bool current(void* opaque) noexcept {
            auto& x=static_cast<Original*>(opaque)->boot;
            const auto now=GetTickCount64();
            return x.original && now<x.startup_cutoff && x.startup_cutoff-now<=5000
                && x.original->original_first_startup_current(x.first,x.ready,x.startup_cutoff)
                && GetTickCount64()<x.startup_cutoff;
        }
    } original{input};
    if(!input.continuation || !input.check || !input.stage || !input.active
        || !Original::current(&original) || !same_held_slot(input.launcher,input.desktop)
        || !Original::current(&original))return {};
    PairedReadyEndpoints endpoints;
    auto enrolled=DesktopEnrollment::attach_authenticated_first_active(input.desktop,input.first,input.ready,
        input.startup_cutoff,Original::current,&original,*input.original,endpoints);
    if(!enrolled || !enrolled->is_authenticated_first() || !Original::current(&original))return {};
    OwnerEnable gate(*input.original);
    auto enabled=gate.acquire(std::move(input.launcher),std::move(input.desktop),enrolled->launcher_process(),
        endpoints.enable.value,input.ready,input.startup_cutoff,Original::current,&original);
    if(!enabled || !Original::current(&original))return {};
    auto worker=enrolled->take_authenticated_regular_broker();
    if(!worker||!Original::current(&original))return {};
    std::unique_ptr<DesktopActiveSessionAuthority> readback(
        new(std::nothrow) RuntimeBrokerActiveReader(std::move(worker),std::move(input.active)));
    if(!readback)return {};
    return CommittedDesktopStartup{std::move(*enabled),std::move(*enrolled),std::move(input.continuation),
        std::move(input.check),std::move(input.stage),std::move(readback)};
}

std::optional<CommittedDesktopStartup> acquire_successor_desktop_startup_once(bool& claimed) noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set()){claimed=true;return {};}
    auto supplied=take_independent_successor_desktop_boot_once(claimed);
    if(!supplied)return {};
    claimed=true;
    if(!standard_interactive_token())return {};
    auto& x=*supplied;
    struct Original final {
        HeldSuccessorDesktopBoot& input;
        static bool current(void* opaque) noexcept {
            auto& b=static_cast<Original*>(opaque)->input;
            const auto now=GetTickCount64();
            return b.original && now<b.cutoff && b.cutoff-now<=5000
                && b.original->original_successor_startup_current(b.plan,b.enrolled,b.ready,b.cutoff)
                && GetTickCount64()<b.cutoff;
        }
    } original{x};
    if(!x.continuation||!x.check||!x.stage||!x.active||!Original::current(&original)
        ||!x.prior.unchanged()||!x.candidate.unchanged()
        ||same_held_file(x.prior.held_directory(),x.candidate.held_directory()))return {};
    // Retain measured views before Ready. No additional file reads between
    // accepted Ready and the launcher's durable Commit/Enable.
    auto prior=SuccessorDesktopImageHold::retain(x.prior);
    auto target=SuccessorDesktopImageHold::retain(x.candidate);
    if(!prior||!target||!same_held_slot(x.prior,*prior)||!same_held_slot(x.candidate,*target)
        ||!Original::current(&original))return {};
    PairedReadyEndpoints endpoints;
    auto enrolled=DesktopEnrollment::attach_verified_runtime_successor_authorized(x.prior,x.candidate,x.plan,x.enrolled,
        x.ready,x.cutoff,Original::current,&original,*x.original,endpoints);
    if(!enrolled||!enrolled->is_authenticated_successor()||!Original::current(&original))return {};
    OwnerEnable gate(*x.original);
    auto enabled=gate.acquire(std::move(x.prior),std::move(x.candidate),enrolled->launcher_process(),
        endpoints.enable.value,x.ready,x.cutoff,Original::current,&original);
    if(!enabled||!Original::current(&original)||!x.original->matches_committed_successor(x.plan,x.enrolled,x.ready,
        enrolled->launcher_process(),*prior,*target,x.cutoff)||!Original::current(&original))return {};
    auto worker=enrolled->take_authenticated_regular_broker();
    if(!worker||!Original::current(&original))return {};
    std::unique_ptr<DesktopActiveSessionAuthority> active(
        new(std::nothrow) RuntimeBrokerActiveReader(std::move(worker),std::move(x.active)));
    if(!active||!Original::current(&original))return {};
    return CommittedDesktopStartup{std::move(*enabled),std::move(*enrolled),std::move(x.continuation),
        std::move(x.check),std::move(x.stage),std::move(active)};
}
std::optional<CommittedDesktopStartup> acquire_committed_desktop_startup_once() noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set() || !standard_interactive_token())return {};
    auto supplied=take_independent_committed_desktop_boot_once();
    if(!supplied)return {};
    auto& input=*supplied;
    struct Original final {
        HeldCommittedDesktopBoot& boot;
        static bool current(void* opaque) noexcept {
            auto& x=static_cast<Original*>(opaque)->boot;
            const auto now=GetTickCount64();
            return x.original && now<x.original_cutoff && x.original_cutoff-now<=5000
                && x.original->original_startup_current(x.enrolled,x.ready,x.original_cutoff)
                && GetTickCount64()<x.original_cutoff;
        }
    } original{input};
    if(!input.continuation || !input.check || !input.stage || !input.active || !input.committed_ack
        || !Original::current(&original) || !same_held_slot(input.launcher,input.desktop)
        || !Original::current(&original)) return {};
    PairedReadyEndpoints endpoints;
    auto enrolled=DesktopEnrollment::attach_committed_active_authorized(input.desktop,input.enrolled,input.ready,
        input.original_cutoff,Original::current,&original,*input.original,endpoints);
    if(!enrolled || !Original::current(&original))return {};
    // The existing Enable acquisition repeats actual local launcher and
    // desktop proof, and the same protected source approves the one-time event.
    OwnerEnable gate(*input.original);
    auto enabled=gate.acquire(std::move(input.launcher),std::move(input.desktop),enrolled->launcher_process(),
        endpoints.enable.value,input.ready,input.original_cutoff,Original::current,&original);
    if(!enabled || !Original::current(&original))return {};
    auto worker=enrolled->take_authenticated_regular_broker();
    if(!worker||!Original::current(&original))return {};
    std::unique_ptr<DesktopActiveSessionAuthority> readback(
        new(std::nothrow) RuntimeBrokerActiveReader(std::move(worker),std::move(input.active)));
    if(!readback)return {};
    return CommittedDesktopStartup{std::move(*enabled),std::move(*enrolled),std::move(input.continuation),
        std::move(input.check),std::move(input.stage),std::move(readback),std::move(input.committed_ack)};
}
}
