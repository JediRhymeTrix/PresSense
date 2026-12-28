#include "update_measured_first_ingress_windows.hpp"
#include "update_native_first_issuer_pins.hpp"
#include <atomic>
#include <utility>

namespace pressense::bootstrap {
namespace {
std::atomic_flag attempted;
constexpr DWORD query = PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE;
bool current(std::uint64_t cutoff,EnrollmentCurrent check,void* context) noexcept {
    return cutoff && check && GetTickCount64()<cutoff && check(context) && GetTickCount64()<cutoff;
}
bool inherited(HANDLE h) noexcept {
    DWORD flags{};
    return h && h!=INVALID_HANDLE_VALUE && GetHandleInformation(h,&flags) && (flags&HANDLE_FLAG_INHERIT);
}
bool from_issuer(HANDLE h,DWORD issuer) noexcept {
    ULONG server{};
    return inherited(h) && GetFileType(h)==FILE_TYPE_PIPE && GetNamedPipeServerProcessId(h,&server) && server==issuer;
}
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
bool measured_first_images_commissioned(const HeldInstallation& tools,HANDLE image) noexcept {
    if(!image || image==INVALID_HANDLE_VALUE || !tools.unchanged())return false;
    const auto digest=HeldInstallation::digest_held_regular(image);
#if defined(PRESSENSE_MEASURED_FIRST_INERT_FIXTURE)
    // Separate native fixtures only; cannot coexist with compiled authority pins.
    return digest.has_value();
#else
    return digest && first_issuer_pins::matches_production(build_pins,
        tools.pinned_inventory()[static_cast<unsigned>(Role::launcher)], *digest);
#endif
}

bool measured_disposable_first_images(const HeldInstallation& tools,HANDLE image) noexcept {
    if(!image || image==INVALID_HANDLE_VALUE || !tools.unchanged())return false;
    const auto digest=HeldInstallation::digest_held_regular(image);
    return digest && first_issuer_pins::matches_disposable(build_pins,
        tools.pinned_inventory()[static_cast<unsigned>(Role::launcher)], *digest);
}

std::optional<MeasuredFirstVerifier> MeasuredFirstVerifier::park(const HeldInstallation& tools,
    const HeldInstallation& target,std::uint64_t cutoff,EnrollmentCurrent check,void* p) noexcept {
    try {
        if(!current(cutoff,check,p)||!target.unchanged())return {};
        const auto& directory=target.bound_directory();
        if(directory.size()<3)return {};
        const auto path=directory+L"\\pressense-update-verifier.exe";
        Handle image(CreateFileW(path.c_str(),GENERIC_READ,FILE_SHARE_READ,nullptr,OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,nullptr));
        if(!image || !measured_first_images_commissioned(tools,image.value)||!current(cutoff,check,p))return {};
        struct Gate { std::uint64_t until; EnrollmentCurrent check; void* opaque; };
        Gate gate{cutoff,check,p};
        const auto within=[](void* opaque) noexcept {
            const auto& same=*static_cast<const Gate*>(opaque);
            return current(same.until,same.check,same.opaque);
        };
        auto run=AlphaVerifierRun::park(path.c_str(),directory.c_str(),directory[0],target.image(Role::launcher),
            image.value,within,&gate);
        if(!run)return {};
        return MeasuredFirstVerifier(std::move(image),std::move(*run),cutoff);
    } catch(...) { return {}; }
}

bool MeasuredFirstVerifier::resume_once(EnrollmentCurrent check,void* p) noexcept {
    return current(cutoff_,check,p) && run_.resume_once();
}

bool publish_measured_first_launcher(MeasuredFirstInputs&& supplied,EnrollmentCurrent check,
    FirstEnrollmentContinue next,std::shared_ptr<void> context) noexcept {
    auto input=std::move(supplied);
    if(attempted.test_and_set() || !next || !context)return false;
    const auto subject=input.expected_profile.subject;
    const auto cutoff=subject.release.original_cutoff;
    if(input.verifier.cutoff_!=cutoff || subject.release.channel!=2 || subject.release.flavor!=1 ||
        !managed_install_scope_shape(subject.release) || subject.inventory!=input.first_launcher.pinned_inventory() ||
        input.exact_response_prefix.empty() || input.exact_response_prefix.size()>4096 ||
        !current(cutoff,check,context.get()) ||
        !measured_first_images_commissioned(input.issuer_tools,input.verifier.image_.value) ||
        !current(cutoff,check,context.get()))return false;
    STARTUPINFOW start{}; start.cb=sizeof(start);
    GetStartupInfoW(&start);
    const auto inherited_issuer=start.hStdError;
    if(!(start.dwFlags&STARTF_USESTDHANDLES) || start.hStdInput==start.hStdOutput ||
        start.hStdInput==inherited_issuer || start.hStdOutput==inherited_issuer ||
        !inherited(inherited_issuer) || !from_issuer(start.hStdInput,input.expected_issuer.pid) ||
        !from_issuer(start.hStdOutput,input.expected_issuer.pid) ||
        input.issuer_tools.corroborate_inherited(inherited_issuer,Role::launcher,input.expected_issuer.session)!=input.expected_issuer)
        return false;
    const auto self=GetCurrentProcess();
    Handle actual, verifier_copy;
    if(!DuplicateHandle(self,self,self,&actual.value,query,FALSE,0) ||
        !DuplicateHandle(self,input.verifier.image_.value,self,&verifier_copy.value,0,FALSE,DUPLICATE_SAME_ACCESS))
        return false;
    const auto launcher=input.first_launcher.corroborate_inherited(actual.value,Role::launcher,input.expected_issuer.session);
    if(!launcher || launcher->pid==input.expected_issuer.pid || launcher->creation<input.expected_issuer.creation ||
        !current(cutoff,check,context.get()))return false;

    CanonicalAlphaDecoder decoder(std::move(input.exact_response_prefix),input.expected_profile,cutoff);
    ExactSupervisedAlphaReader reader(std::move(verifier_copy),input.expected_issuer,std::move(input.verifier.run_),decoder);
    PinnedInitialIssuerProvider trust(std::move(input.issuer_tools),std::move(input.verifier.image_),
        input.expected_issuer,*launcher,input.expected_profile.issuer_workflow,input.expected_profile.consent_nonce,reader);
    InitialIssuerFactory factory(trust);
    auto admitted=factory.authorize_once(inherited_issuer,std::move(input.first_launcher),subject,check,context.get());
    if(!admitted || !admitted->still_current(subject,check,context.get()) ||
        !current(cutoff,check,context.get()))return false;
    return publish_protected_first_enrollment(std::move(*admitted),subject,check,next,std::move(context));
}
}
