#pragma once
#include "update_pinned_initial_issuer_windows.hpp"
#include <span>
namespace pressense::bootstrap {
class ProvisionedDisposableCapsuleReader;
class PredecessorPermitVerifier;
class PredecessorSetupVerifier;
// Only the protected launcher can hand over this private run, created with
// exact pinned image, atomic one-member job, and explicit inherited pipe list.
// Caller completes bounded input and closes it; this object owns output.
class AlphaVerifierRun {
public:
    AlphaVerifierRun(AlphaVerifierRun&&) noexcept = default;
    AlphaVerifierRun(const AlphaVerifierRun&) = delete;
    static std::optional<AlphaVerifierRun> park(const wchar_t* exact_image, const wchar_t* protected_cwd,
        wchar_t volume, HANDLE exact_owner, HANDLE exact_verifier, EnrollmentCurrent, void*) noexcept;
    HANDLE borrowed_input() const noexcept { return input_.value; }
    bool resume_once() noexcept;
    bool submit_initial_once(std::span<const unsigned char>,std::uint64_t,EnrollmentCurrent,void*) noexcept;
    void close_input() noexcept { input_={}; }
private:
    AlphaVerifierRun() = default;
    friend class ExactSupervisedAlphaReader;
    friend class ProvisionedDisposableCapsuleReader;
    friend class Role6V2BlindedCommitment;
    friend class PredecessorPermitVerifier;
    friend class PredecessorSetupVerifier;
    static std::optional<AlphaVerifierRun> park_predecessor_setup(const wchar_t*,const wchar_t*,wchar_t,
        HANDLE,HANDLE,EnrollmentCurrent,void*) noexcept;
    std::optional<std::string> exchange_predecessor_setup(std::span<const unsigned char>,HANDLE,
        HANDLE,ChildIdentity,std::uint64_t,EnrollmentCurrent,void*) noexcept;
    static std::optional<AlphaVerifierRun> park_predecessor(const wchar_t*,const wchar_t*,wchar_t,
        HANDLE,HANDLE,EnrollmentCurrent,void*) noexcept;
    std::optional<std::string> exchange_predecessor(std::span<const unsigned char>,HANDLE held_image,
        HANDLE issuer,ChildIdentity,std::uint64_t original_cutoff,EnrollmentCurrent,void*) noexcept;
    std::optional<std::string> exchange_supervised(unsigned,std::span<const unsigned char>,HANDLE held_image,
        HANDLE issuer,ChildIdentity,std::uint64_t original_cutoff,EnrollmentCurrent,void*) noexcept;
    static std::optional<AlphaVerifierRun> park_disposable(const wchar_t*,const wchar_t*,wchar_t,
        HANDLE,HANDLE,EnrollmentCurrent,void*) noexcept;
    std::optional<std::string> exchange_disposable(std::span<const unsigned char>,HANDLE held_image,
        HANDLE issuer,ChildIdentity exact_issuer,std::uint64_t original_cutoff,EnrollmentCurrent,void*) noexcept;
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_MEASURED_LAUNCHER)
    // Only the commitment exchange can park this role after validating the
    // live original Collector evidence and the independently linked pin.
    static std::optional<AlphaVerifierRun> park_disposable_v2(
        const wchar_t*,const wchar_t*,wchar_t,HANDLE,HANDLE,EnrollmentCurrent,void*) noexcept;
#endif
    // Only an exact suspended role-9 child may complete this exchange.
    std::optional<std::string> exchange_disposable_v2(std::span<const unsigned char>,HANDLE held_image,
        HANDLE issuer,ChildIdentity,std::uint64_t effective_cutoff,EnrollmentCurrent,void*) noexcept;
    unsigned scoped_role_{};
    bool exchanged_{};
    Handle process, job, output, thread_, input_;
    bool resumed_{};
};
class AlphaVerifiedDecoder {
public:
    virtual ~AlphaVerifiedDecoder() = default;
    virtual std::optional<VerifiedIssuerProfile> decode_verified(
        std::span<const unsigned char>, const Digest& challenge) noexcept = 0;
};
class ExactSupervisedAlphaReader final : public SupervisedAlphaRole {
public:
    ExactSupervisedAlphaReader(Handle&& independently_pinned_verifier,
        ChildIdentity issuer, AlphaVerifierRun&&, AlphaVerifiedDecoder&) noexcept;
    std::optional<VerifiedIssuerProfile> verify(HANDLE issuer, HANDLE held_verifier,
        const Digest& challenge, std::uint64_t cutoff) noexcept override;
private:
    Handle image_;
    ChildIdentity issuer_{};
    AlphaVerifierRun run_;
    AlphaVerifiedDecoder& decoder_;
    bool used_{};
};
}
