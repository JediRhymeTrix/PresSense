#pragma once
#include "update_disposable_launcher_entry_windows.hpp"

namespace pressense::bootstrap {
struct ReceivedDisposableMaterial final {
    std::vector<unsigned char> grant,bundle;
};

bool matches_disposable_material(const ApprovedDisposableCapsule&,
    std::span<const unsigned char> grant,std::span<const unsigned char> bundle) noexcept;

// Transport is not authority. Child re-runs the independently pinned reader
// against these exact, bounded bytes before any writer construction.
std::optional<ReceivedDisposableMaterial> receive_disposable_material_once(
    const HeldInstallation& issuer_image,HANDLE verifier,HANDLE actual_issuer,ChildIdentity issuer,
    const disposable_ingress::Scope& independently_held,std::uint64_t cap,
    EnrollmentCurrent current,std::shared_ptr<void> protection) noexcept;
}
