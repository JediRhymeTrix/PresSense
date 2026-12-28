#pragma once
#include "update_first_host_windows.hpp"

namespace pressense::bootstrap {

// Private compiled integration seam. An implementation must corroborate actual
// issuer handle to independently retained protected executable/boot evidence,
// exact signed Alpha receipt + held inventory, and current explicit first
// installation consent. A package, registry mark, or caller hash cannot supply it.
class InitialIssuerTrust {
public:
    virtual ~InitialIssuerTrust() = default;
    // Returns authenticated effective expiry (UTC seconds), or zero on denial.
    virtual std::int64_t authenticate(HANDLE actual, const HeldInstallation& target,
        const FirstInstallSubject& expected, std::uint64_t cutoff) noexcept = 0;
};

class InitialIssuerFactory;
class InitialIssuerAdmission final {
public:
    InitialIssuerAdmission(InitialIssuerAdmission&&) noexcept = default;
    InitialIssuerAdmission(const InitialIssuerAdmission&) = delete;
    InitialIssuerAdmission& operator=(InitialIssuerAdmission&&) = delete;
    // Exact same subject; successful use retires this capability. The original
    // pins stay held until destruction, including on an uncertain result.
    bool consume(const FirstInstallSubject&, EnrollmentCurrent, void*) noexcept;
    // A non-authorizing recheck for the same held transaction after consumption.
    bool still_current(const FirstInstallSubject&, EnrollmentCurrent, void*) const noexcept;
    bool matches_issuer(HANDLE actual) const noexcept;
    const HeldInstallation& target() const noexcept { return target_; }
private:
    friend class InitialIssuerFactory;
    InitialIssuerAdmission(Handle&&, HeldInstallation&&, ChildIdentity,
        const FirstInstallSubject&, std::int64_t expiry) noexcept;
    Handle issuer_;
    HeldInstallation target_;
    ChildIdentity identity_{};
    FirstInstallSubject subject_{};
    std::int64_t expiry_{};
    bool spent_{};
};

class InitialIssuerFactory final {
public:
    // No default provider and no fallback. This module provisions no trust.
    explicit InitialIssuerFactory(InitialIssuerTrust& provider) noexcept : provider_(provider) {}
    InitialIssuerFactory(const InitialIssuerFactory&) = delete;
    InitialIssuerFactory& operator=(const InitialIssuerFactory&) = delete;
    std::optional<InitialIssuerAdmission> authorize_once(HANDLE actual,
        HeldInstallation&&, const FirstInstallSubject&, EnrollmentCurrent, void*) noexcept;
private:
    InitialIssuerTrust& provider_;
    bool attempted_{}; // exclusively used by the host-transaction thread
};
}
