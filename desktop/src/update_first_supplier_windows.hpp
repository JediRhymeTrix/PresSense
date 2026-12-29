#pragma once

#include "update_measured_first_ingress_windows.hpp"

namespace pressense::bootstrap {
enum class FirstStartupIntake { ordinary, staged, denied };

// Kernel-derived identity and borrowed pipe ends; no authority comes from
// their contents. The compiled supplier must bind an independently reviewed
// stock-FIRST original and its retained verifier/candidate to these endpoints.
struct FirstInheritedTransport {
    Handle exact_issuer;
    ChildIdentity identity{};
    HANDLE input{}, output{};
};
struct MeasuredFirstStartupSupply {
    MeasuredFirstInputs inputs;
    EnrollmentCurrent current{};
    FirstEnrollmentContinue continuation{};
    std::shared_ptr<void> original;
};
std::optional<MeasuredFirstStartupSupply> acquire_measured_first_startup(
    const FirstInheritedTransport&) noexcept;
FirstStartupIntake stage_measured_first_from_native_entry() noexcept;
}
