#include "update_private_stock_supervisor_windows.hpp"
#include "update_standard_interactive_windows.hpp"
#include "update_owner_enable_windows.hpp"
#include <atomic>

#if !defined(PRESSENSE_PRIVATE_STOCK_SUPERVISOR) || defined(PRESSENSE_PRIVATE_STOCK_ADMIN_RECORD_WORKER)
#error "The private medium FIRST supervisor must not link the privileged PSI1 writer"
#endif

namespace pressense::bootstrap {
std::optional<FirstEnrollmentRuntimeResult> run_reviewed_stock_supervisor_once(
    ApprovedFirstStockRuntimeSupply&& input) noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set()||!standard_interactive_token()||!input.regular||!input.custody)return {};
    if(!input.independently_held_bootstrap||
        !same_enable_object(input.original_bootstrap_cancel.value,input.protected_record_channel.original_cancel.value)||
        !same_enable_object(input.independently_held_bootstrap->original_cancel.value,
            input.protected_record_channel.original_cancel.value))return {};
    auto pair=PreparedStockBootstrapSend::bind_once(std::move(*input.independently_held_bootstrap),
        std::move(input.original_bootstrap_cancel),input.stock);
    if(!pair)return {};
    RemoteAwardedStockOriginController controller(std::move(input.protected_record_channel),std::move(*pair));
    if(!controller.permits(input.stock))return {};
    return run_protected_first_to_regular_once(std::move(input.stock),controller,*input.regular);
}
}
int WINAPI wWinMain(HINSTANCE,HINSTANCE,PWSTR command,int) {
    using namespace pressense::bootstrap;
    const auto denied=static_cast<int>(LauncherExit::denied);
    const auto fenced=static_cast<int>(LauncherExit::fenced);
    if(!command||*command||!standard_interactive_token())return denied;
    auto plan=take_reviewed_stock_supervisor_boot_once();
    if(!plan||!plan->regular||!plan->custody)return denied;
    auto custody=plan->custody;
    auto result=run_reviewed_stock_supervisor_once(std::move(*plan));
    if(!result)return fenced;
    const bool confirmed=result->regular.effect==FirstRegularEffect::confirmed;
    return custody->retain_original_runtime_outcome(std::move(*result))&&confirmed
        ?static_cast<int>(LauncherExit::completed):fenced;
}
