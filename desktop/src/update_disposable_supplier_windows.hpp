#pragma once
#include "update_disposable_broker_windows.hpp"
#include "update_disposable_startup_transport_windows.hpp"

namespace pressense::bootstrap {
// Only owned duplicates of the actual OS-inherited handles are provided.
// They identify the transport and Job, but confer no writer/issuer authority.
struct DisposableInheritedTransport final {
    Handle startup_read, issuer, exact_job;
    std::optional<ReceivedDisposableStartup> received;
    DWORD issuer_pid{}, session{};
};
struct DisposableInheritedSupply final {
    DisposableBrokerInputs scoped;
    std::shared_ptr<const HeldInstallation> measured_launcher;
};

// Internal link-time supplier. It must authenticate the actual protected
// issuer, owned scratch writer/generation and independently read-only
// installed exclusions before returning any value. The ordinary binary
// links only a denying implementation. No runtime discovery or substitute.
std::optional<DisposableInheritedSupply> acquire_disposable_inherited_supply(
    const DisposableInheritedTransport&) noexcept;

enum class DisposableStartupIntake { ordinary, denied, staged };
DisposableStartupIntake stage_disposable_from_native_entry() noexcept;
}
