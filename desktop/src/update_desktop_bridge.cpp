#include "update_desktop_bridge.hpp"
#include <algorithm>

extern "C" bool ps_update_desktop_validate_frame(const pressense::bootstrap::DesktopInstallFrame* f) noexcept {
    if (!f || f->abi_size != sizeof(*f) || f->protocol != 1 || f->repository_id != 1480203745ULL
        || !f->release_id || !f->artifact_size || !f->authorization.generation
        || !f->authorization.profile_revision || !f->authorization.consent_generation
        || !f->authorization.focus_epoch || !f->authorization.expires_tick || f->track > 2 || f->flavor != 1)
        return false;
    auto zero = [](const auto& a) { return std::all_of(a.begin(), a.end(), [](auto x) { return x == 0; }); };
    if (zero(f->authorization.install) || zero(f->catalog_sha256) || zero(f->artifact_sha256)
        || zero(f->source_commit) || !zero(f->reserved)) return false;
    const auto nul = std::find(f->tag.begin(), f->tag.end(), '\0');
    return f->tag.front() == 'v' && nul != f->tag.end() && nul - f->tag.begin() > 1
        && std::all_of(nul, f->tag.end(), [](char ch) { return ch == '\0'; })
        && std::all_of(f->tag.begin() + 1, nul, [](char ch) {
            return (ch >= '0' && ch <= '9') || (ch >= 'a' && ch <= 'z') || ch == '-' || ch == '.';
        });
}

namespace pressense::bootstrap {
std::optional<InstallScope> translate_desktop_install(const DesktopInstallFrame& f,
    const EnrollmentScope& enrollment, const InstallScope& reserved) noexcept {
    if (!ps_update_desktop_validate_frame(&f) || f.authorization.install != enrollment.install
        || f.authorization.generation != enrollment.generation) return {};
    const InstallScope converted {
        f.catalog_sha256, f.artifact_sha256, f.source_commit, f.tag,
        f.authorization.profile_revision, f.authorization.consent_generation, f.artifact_size,
        f.repository_id, f.release_id, f.authorization.expires_tick, f.authorization.focus_epoch,
        f.flavor, f.track
    };
    if (converted != reserved || GetTickCount64() >= converted.original_cutoff) return {};
    return converted;
}
}
