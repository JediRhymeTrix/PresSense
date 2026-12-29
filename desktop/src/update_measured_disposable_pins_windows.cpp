#include "update_measured_first_ingress_windows.hpp"
#include "update_native_first_issuer_pins.hpp"

namespace pressense::bootstrap {
namespace {
#if defined(PRESSENSE_COMMISSIONED_ALPHA_VERIFIER_SHA256) || defined(PRESSENSE_COMMISSIONED_ALPHA_ISSUER_SHA256) || \
    defined(PRESSENSE_DISPOSABLE_ALPHA_VERIFIER_SHA256) || defined(PRESSENSE_DISPOSABLE_ALPHA_ISSUER_SHA256)
#if defined(PRESSENSE_MEASURED_FIRST_INERT_FIXTURE)
#error "An inert fixture cannot select either commissioned native issuer domain"
#endif
#if !defined(PRESSENSE_COMMISSIONED_ALPHA_VERIFIER_SHA256) || !defined(PRESSENSE_COMMISSIONED_ALPHA_ISSUER_SHA256) || \
    !defined(PRESSENSE_DISPOSABLE_ALPHA_VERIFIER_SHA256) || !defined(PRESSENSE_DISPOSABLE_ALPHA_ISSUER_SHA256)
#error "Both independently provisioned native issuer domains must be sealed in the same Release image"
#endif
constexpr first_issuer_pins::BuildPins build_pins{
    {PRESSENSE_COMMISSIONED_ALPHA_ISSUER_SHA256, PRESSENSE_COMMISSIONED_ALPHA_VERIFIER_SHA256},
    {PRESSENSE_DISPOSABLE_ALPHA_ISSUER_SHA256, PRESSENSE_DISPOSABLE_ALPHA_VERIFIER_SHA256}
};
static_assert(first_issuer_pins::separated(build_pins),
    "Malformed, missing, or overlapping native issuer domain pins");
#else
constexpr first_issuer_pins::BuildPins build_pins{};
#endif
}
bool measured_disposable_first_images(const HeldInstallation& tools,HANDLE image) noexcept {
    if(!image || image==INVALID_HANDLE_VALUE || !tools.unchanged())return false;
    const auto digest=HeldInstallation::digest_held_regular(image);
    return digest && first_issuer_pins::matches_disposable(build_pins,
        tools.pinned_inventory()[static_cast<unsigned>(Role::launcher)], *digest);
}

bool measured_role6_issuer_readiness_tools(const HeldInstallation& tools,HANDLE image) noexcept {
#if defined(PRESSENSE_PRIVATE_ROLE6_READINESS_ENTRY) && defined(PRESSENSE_STANDALONE_DISPOSABLE_VERIFIER_SHA256)
    // The separately measured Collector anchors the post-link issuer kit.
    // The isolated issuer pins only the independently built verifier.
    constexpr std::string_view pin=PRESSENSE_STANDALONE_DISPOSABLE_VERIFIER_SHA256;
    static_assert(first_issuer_pins::canonical_pin(pin));
    DWORD session{};
    const auto self=GetCurrentProcessId();
    const auto digest=HeldInstallation::digest_held_regular(image);
    return digest && first_issuer_pins::exact_pin(pin,*digest) && tools.unchanged()
        && ProcessIdToSessionId(self,&session) && session
        && tools.corroborate_inherited(GetCurrentProcess(),Role::launcher,session).has_value();
#else
    return measured_disposable_first_images(tools,image);
#endif
}
}
