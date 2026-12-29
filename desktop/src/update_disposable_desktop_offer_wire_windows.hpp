#pragma once
#include "update_disposable_launcher_entry_windows.hpp"
#include <algorithm>

namespace pressense::bootstrap::disposable_desktop {
// The frame carries observations, not an ApprovedDisposableCapsule. Only
// the measured parent/child channel may issue or admit it.
enum class Purpose : unsigned char { predecessor=1, candidate=2 };

struct OfferScope final {
    Purpose purpose{};
    ChildIdentity parent{}, child{};
    Digest nonce{}, slot{}, build{}, grant{}, bundle{};
    DisposableWriterBinding binding{};
    FILE_ID_INFO writer{};
    std::uint64_t generation{}, original{}, effective{}, logon{};
};

using Frame=std::array<unsigned char,565>;

inline std::optional<Frame> encode_offer(const OfferScope& scope) noexcept {
    const auto nonzero=[](const Digest& value) noexcept { return value!=Digest{}; };
    const auto file=[](const FILE_ID_INFO& value) noexcept {
        return std::any_of(std::begin(value.FileId.Identifier),std::end(value.FileId.Identifier),
            [](unsigned char b) noexcept { return b!=0; });
    };
    const auto& plan=scope.binding.plan;
    if ((scope.purpose!=Purpose::predecessor && scope.purpose!=Purpose::candidate)
        || !scope.parent.pid || !scope.child.pid || scope.child.pid==scope.parent.pid
        || !scope.parent.session || scope.parent.session!=scope.child.session
        || !scope.parent.creation || scope.child.creation<scope.parent.creation
        || !scope.generation || !scope.logon || !scope.effective || scope.effective>scope.original
        || !nonzero(scope.nonce) || !nonzero(scope.grant) || !nonzero(scope.bundle)
        || !nonzero(scope.slot) || !nonzero(scope.build)
        || scope.slot!=(scope.purpose==Purpose::predecessor?plan.previous_slot:plan.next_slot)
        || (scope.purpose==Purpose::candidate && scope.build!=plan.approved_release)
        || !nonzero(plan.installation) || !nonzero(plan.approved_release) || !nonzero(plan.previous_profile)
        || !nonzero(plan.previous_slot) || !nonzero(plan.next_slot) || plan.previous_slot==plan.next_slot
        || !plan.consent_generation || !file(scope.writer)) return {};
    const FILE_ID_INFO ids[]{scope.binding.scratch_root,scope.binding.previous,scope.binding.candidate,
        scope.binding.profile_record,scope.binding.installed_root,scope.binding.installed_profile_record,scope.writer};
    for (const auto& id:ids) if (!file(id)) return {};

    Frame frame{};
    std::size_t offset{};
    const auto octet=[&](unsigned char b) noexcept { frame[offset++]=b; };
    const auto le=[&](std::uint64_t n,unsigned bytes) noexcept {
        for (unsigned i=0;i<bytes;++i) octet(static_cast<unsigned char>(n>>(8*i)));
    };
    const auto identity=[&](ChildIdentity who) noexcept { le(who.pid,4); le(who.session,4); le(who.creation,8); };
    for (auto b : {'D','D','O','1'}) octet(static_cast<unsigned char>(b));
    octet(static_cast<unsigned char>(scope.purpose));
    identity(scope.parent); identity(scope.child);
    le(scope.generation,8); le(scope.original,8); le(scope.effective,8); le(plan.consent_generation,8); le(scope.logon,8);
    for (auto* digest : {&scope.nonce,&scope.slot,&scope.build,&scope.grant,&scope.bundle,
        &plan.installation,&plan.approved_release,&plan.previous_profile,&plan.previous_slot,&plan.next_slot})
        for (auto byte : *digest) octet(byte);
    for (const auto& id:ids) {
        le(id.VolumeSerialNumber,8);
        for (auto byte:id.FileId.Identifier) octet(byte);
    }
    return frame;
}
// Both endpoints require independently held expected scope and measured peers.
// Sender only hands off the actual open writer: no reopen or path authority.
// A failed post-duplication attempt leaves the exact child fenced for reap.
bool send_writer_offer_once(Handle pipe,Handle& exclusive_writer,
    HANDLE exact_issuer,ChildIdentity issuer,HANDLE exact_parent,HANDLE parked_child,HANDLE exact_job,const HeldInstallation& parent,
    const HeldInstallation& child,const ApprovedDisposableCapsule&,const OfferScope&,EnrollmentCurrent,void*) noexcept;
std::optional<Handle> receive_writer_offer_once(Handle pipe,HANDLE exact_issuer,ChildIdentity issuer,
    const HeldInstallation& issuer_tools,HANDLE verifier,HANDLE exact_parent,HANDLE own_child,
    HANDLE exact_job,const HeldInstallation& parent,const HeldInstallation& child,const OfferScope&) noexcept;
}
