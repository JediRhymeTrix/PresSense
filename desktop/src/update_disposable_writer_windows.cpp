#include "update_disposable_launcher_entry_windows.hpp"
#include "update_disposable_candidate_windows.hpp"
#include "update_predecessor_lease_windows.hpp"
#include <algorithm>
#include <iterator>
#include <utility>

namespace pressense::bootstrap {
namespace {
bool same(const FILE_ID_INFO& a, const FILE_ID_INFO& b) noexcept {
    return a.VolumeSerialNumber==b.VolumeSerialNumber
        && std::equal(std::begin(a.FileId.Identifier),std::end(a.FileId.Identifier),std::begin(b.FileId.Identifier));
}
bool plain(HANDLE h, const FILE_ID_INFO& expected, bool directory) noexcept {
    FILE_ID_INFO actual{};
    FILE_ATTRIBUTE_TAG_INFO attr{};
    FILE_STANDARD_INFO standard{};
    return h && h!=INVALID_HANDLE_VALUE && GetFileType(h)==FILE_TYPE_DISK
        && GetFileInformationByHandleEx(h,FileIdInfo,&actual,sizeof(actual)) && same(actual,expected)
        && GetFileInformationByHandleEx(h,FileAttributeTagInfo,&attr,sizeof(attr))
        && !(attr.FileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)
        && bool(attr.FileAttributes&FILE_ATTRIBUTE_DIRECTORY)==directory
        && GetFileInformationByHandleEx(h,FileStandardInfo,&standard,sizeof(standard))
        && !standard.DeletePending && (directory || standard.NumberOfLinks==1);
}
std::wstring kernel_path(HANDLE h) {
    std::wstring path(32768,L'\0');
    const auto count=GetFinalPathNameByHandleW(h,path.data(),static_cast<DWORD>(path.size()),VOLUME_NAME_GUID);
    if (!count || count>=path.size()) return {};
    path.resize(count);
    return path;
}
std::size_t volume_root_length(const std::wstring& path) noexcept {
    if (!path.starts_with(L"\\\\?\\Volume{")) return 0;
    const auto end=path.find(L'}');
    return end!=path.npos && end+1<path.size() && path[end+1]==L'\\' ? end+2 : 0;
}
Handle open_immediate_parent(HANDLE child) {
    const auto path=kernel_path(child);
    const auto base=volume_root_length(path);
    const auto slash=path.find_last_of(L'\\');
    if (!base || path.size()<=base || slash==path.npos || slash<base-1 || slash+1==path.size()) return {};
    const auto parent_path=path.substr(0,(std::max)(base,slash));
    Handle result(CreateFileW(parent_path.c_str(),FILE_READ_ATTRIBUTES,FILE_SHARE_READ|FILE_SHARE_WRITE,nullptr,
        OPEN_EXISTING,FILE_FLAG_BACKUP_SEMANTICS|FILE_FLAG_OPEN_REPARSE_POINT,nullptr));
    // The spelling comes from the held child. Reopen only that parent and
    // corroborate the same kernel names without case folding or user input.
    FILE_ID_INFO id{};
    if (!result || !GetFileInformationByHandleEx(result.value,FileIdInfo,&id,sizeof(id))
        || !plain(result.value,id,true) || kernel_path(result.value)!=parent_path || kernel_path(child)!=path) return {};
    return result;
}
Handle exact_parent(HANDLE child,const FILE_ID_INFO& root) {
    auto held=open_immediate_parent(child);
    if (!held || !plain(held.value,root,true)) return {};
    return held;
}
bool outside_ancestor(HANDLE start,const FILE_ID_INFO& excluded,std::vector<Handle>& retained) {
    auto current=start;
    for (unsigned depth=0;depth<64;++depth) {
        FILE_ID_INFO id{};
        if (!GetFileInformationByHandleEx(current,FileIdInfo,&id,sizeof(id)) || same(id,excluded)) return false;
        const auto path=kernel_path(current);
        const auto base=volume_root_length(path);
        if (!base) return false;
        if (path.size()==base) return true;
        auto next=open_immediate_parent(current);
        if (!next) return false;
        retained.push_back(std::move(next));
        current=retained.back().value;
    }
    return false;
}
#if !defined(PRESSENSE_DISPOSABLE_PARENT_INERT_FIXTURE) && !defined(PRESSENSE_DISPOSABLE_PREDECESSOR_ONLY_BUILD)
bool equal_scope(const disposable_ingress::Scope& a,const disposable_ingress::Scope& b) noexcept {
    return a.challenge==b.challenge && a.catalog==b.catalog && a.profile==b.profile
        && a.original_cutoff==b.original_cutoff && a.pid==b.pid && a.session==b.session && a.creation==b.creation;
}

class BoundWriter final : public ProtectedDisposableWriter {
public:
    BoundWriter(Handle root,Handle previous_parent,Handle candidate_parent,Handle installed_root,Handle installed_profile,
        std::vector<Handle> ancestors,
        HeldInstallation previous,HeldInstallation candidate,std::unique_ptr<DisposableOwnerAuthority> port,
        DisposableWriterBinding binding,disposable_ingress::Scope scope,
        std::shared_ptr<DisposableCandidateActivation> activation) noexcept
        : root_(std::move(root)),previous_parent_(std::move(previous_parent)),candidate_parent_(std::move(candidate_parent)),
          installed_root_(std::move(installed_root)),installed_profile_(std::move(installed_profile)),
          ancestors_(std::move(ancestors)),
          previous_(std::move(previous)),candidate_(std::move(candidate)),
          port_(std::move(port)),binding_(binding),scope_(scope),activation_(std::move(activation)) {}

    bool current_exact(const disposable_ingress::Scope& scope,HANDLE profile) noexcept override {
        try {
            if (!equal_scope(scope_,scope) || !scope_.original_cutoff || GetTickCount64()>=scope_.original_cutoff
                || binding_.plan.previous_profile!=scope_.profile
                || !plain(root_.value,binding_.scratch_root,true)
                || !plain(previous_parent_.value,binding_.scratch_root,true)
                || !plain(candidate_parent_.value,binding_.scratch_root,true)
                || !plain(installed_root_.value,binding_.installed_root,true)
                || !plain(installed_profile_.value,binding_.installed_profile_record,false)
                || !plain(previous_.held_directory(),binding_.previous,true)
                || !plain(candidate_.held_directory(),binding_.candidate,true)
                || !plain(profile,binding_.profile_record,false)
                || !previous_.directory_unchanged() || !candidate_.directory_unchanged()) return false;
            const auto profile_parent=exact_parent(profile,binding_.scratch_root);
            return profile_parent && HeldInstallation::digest_small_profile(profile)==scope_.profile
                && port_->exact_disposable_lease(binding_,root_.value,profile)
                && port_->exact_current_scope(binding_.plan) && GetTickCount64()<scope_.original_cutoff;
        } catch (...) { return false; }
    }

    DisposableLaunchExit run_once(const ApprovedDisposableCapsule& capsule,
        const disposable_ingress::Scope& scope,HANDLE profile,EnrollmentCurrent current,void* ctx) noexcept override {
        if (std::exchange(attempted_,true) || !activation_ || !current || !ctx
            || !capsule.still_current() || !current_exact(scope,profile) || !current(ctx))
            return DisposableLaunchExit::denied;
        const auto result=activation_->promote_once(capsule,previous_,candidate_,*port_,current,ctx);
        if (!current(ctx)) return DisposableLaunchExit::fenced;
        if (result==Activation::enabled) return DisposableLaunchExit::private_transaction_completed;
        if (result==Activation::fenced && activation_->recover_precommit_once(capsule,previous_,candidate_,*port_,
                root_.value,profile,installed_root_.value,installed_profile_.value,current,ctx) && current(ctx)) {
            // The typed disposition is not installation or external issuer acknowledgement.
            return DisposableLaunchExit::private_precommit_reverted;
        }
        return result==Activation::refused ? DisposableLaunchExit::denied : DisposableLaunchExit::fenced;
    }
private:
    Handle root_,previous_parent_,candidate_parent_,installed_root_,installed_profile_;
    std::vector<Handle> ancestors_; // pins the positive disjoint ancestry without delete sharing
    HeldInstallation previous_,candidate_;
    std::unique_ptr<DisposableOwnerAuthority> port_;
    const DisposableWriterBinding binding_;
    const disposable_ingress::Scope scope_;
    std::shared_ptr<DisposableCandidateActivation> activation_;
    bool attempted_{};
};
#endif
}

bool verify_predecessor_scratch_binding(HANDLE scratch,HANDLE profile,HANDLE excluded_root,
    HANDLE excluded_profile,const PredecessorScope& s) noexcept {
    try {
        if (!plain(scratch,s.scratch,true) || !plain(profile,s.profile,false)
            || !plain(excluded_root,s.excluded_root,true) || !plain(excluded_profile,s.excluded_profile,false)
            || same(s.scratch,s.excluded_root) || same(s.profile,s.excluded_profile)
            || !exact_parent(profile,s.scratch)) return false;
        std::vector<Handle> held;
        return outside_ancestor(scratch,s.excluded_root,held)
            && outside_ancestor(excluded_root,s.scratch,held) && outside_ancestor(excluded_profile,s.scratch,held)
            && HeldInstallation::digest_small_profile(profile)==s.scratch_profile_digest;
    } catch (...) { return false; }
}

Handle hold_predecessor_scratch_writer(HANDLE scratch,HANDLE profile,HANDLE excluded_root,
    HANDLE excluded_profile,const PredecessorScope& scope) noexcept {
    try {
        if (GetTickCount64()>=scope.cutoff ||
            !verify_predecessor_scratch_binding(scratch,profile,excluded_root,excluded_profile,scope)) return {};
        const auto root=kernel_path(scratch);
        if (root.empty()) return {};
        const auto path=root+L"\\.profile-writer.lock";
        // Must be the exact already staged scratch lock; never create it.
        Handle writer{CreateFileW(path.c_str(),GENERIC_READ|GENERIC_WRITE,0,nullptr,OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,nullptr)};
        FILE_ID_INFO id{};
        if (!writer || !GetFileInformationByHandleEx(writer.value,FileIdInfo,&id,sizeof(id))
            || !plain(writer.value,id,false) || kernel_path(writer.value)!=path
            || !exact_parent(writer.value,scope.scratch) || GetTickCount64()>=scope.cutoff
            || !verify_predecessor_scratch_binding(scratch,profile,excluded_root,excluded_profile,scope)) return {};
        return writer;
    } catch (...) { return {}; }
}

std::optional<HeldDisposableBaselineExclusions> HeldDisposableBaselineExclusions::open_reviewed(
    const HeldInstallation& baseline,const std::wstring& root_path,const std::wstring& profile_path,const FILE_ID_INFO& root_id,
    const FILE_ID_INFO& profile_id,const Digest& profile_digest) noexcept {
    try {
        // Clean runner only. Do not expand environment or known folders and
        // never create, execute, or open these files for write. Pin the
        // approved root before opening the exact associated profile record.
        if (root_path.size()>=32768 || profile_path.size()>=32768
            || root_path.find(L'\0')!=root_path.npos || profile_path.find(L'\0')!=profile_path.npos
            || !volume_root_length(root_path) || !volume_root_length(profile_path)
            || !root_id.VolumeSerialNumber || !profile_id.VolumeSerialNumber
            || same(root_id,profile_id) || profile_digest==Digest{} || !baseline.unchanged()
            || !plain(baseline.held_directory(),root_id,true)) return {};
        Handle root{CreateFileW(root_path.c_str(),FILE_READ_ATTRIBUTES|FILE_LIST_DIRECTORY|SYNCHRONIZE,
            FILE_SHARE_READ,nullptr,OPEN_EXISTING,FILE_FLAG_BACKUP_SEMANTICS|FILE_FLAG_OPEN_REPARSE_POINT,nullptr)};
        if (!plain(root.value,root_id,true) || kernel_path(root.value)!=root_path) return {};
        Handle profile{CreateFileW(profile_path.c_str(),FILE_READ_DATA|FILE_READ_ATTRIBUTES|SYNCHRONIZE,
            FILE_SHARE_READ,nullptr,OPEN_EXISTING,FILE_FLAG_OPEN_REPARSE_POINT,nullptr)};
        if (!plain(profile.value,profile_id,false) || kernel_path(profile.value)!=profile_path
            || HeldInstallation::digest_small_profile(profile.value)!=profile_digest) return {};
        auto parent=exact_parent(profile.value,root_id);
        if (!parent || !plain(root.value,root_id,true)
            || kernel_path(root.value)!=root_path || kernel_path(profile.value)!=profile_path
            || !baseline.unchanged() || !plain(baseline.held_directory(),root_id,true)) return {};
        return HeldDisposableBaselineExclusions(std::move(root),std::move(profile),std::move(parent));
    } catch (...) { return {}; }
}

std::optional<DisposableWriterBinding> observe_disposable_writer_binding(
    HANDLE root,HANDLE previous,HANDLE candidate,HANDLE profile,
    HANDLE installed_root,HANDLE installed_profile,const Plan& proposed) noexcept {
    try {
        DisposableWriterBinding result{};
        result.plan=proposed;
        const auto& plan=result.plan;
        if (plan.installation==Digest{} || plan.approved_release==Digest{} || plan.previous_profile==Digest{}
            || plan.previous_slot==Digest{} || plan.next_slot==Digest{} || plan.previous_slot==plan.next_slot
            || !plan.consent_generation) return {};
        struct Measured { HANDLE handle; FILE_ID_INFO* id; bool directory; };
        const std::array inputs{
            Measured{root,&result.scratch_root,true},Measured{previous,&result.previous,true},
            Measured{candidate,&result.candidate,true},Measured{profile,&result.profile_record,false},
            Measured{installed_root,&result.installed_root,true},Measured{installed_profile,&result.installed_profile_record,false}
        };
        for (std::size_t i=0;i<inputs.size();++i) {
            const auto& item=inputs[i];
            if (!GetFileInformationByHandleEx(item.handle,FileIdInfo,item.id,sizeof(*item.id))
                || !item.id->VolumeSerialNumber || !plain(item.handle,*item.id,item.directory)) return {};
            for(std::size_t j=0;j<i;++j) if(same(*item.id,*inputs[j].id)) return {};
        }
        const auto prior_parent=exact_parent(previous,result.scratch_root);
        const auto next_parent=exact_parent(candidate,result.scratch_root);
        const auto profile_parent=exact_parent(profile,result.scratch_root);
        std::vector<Handle> ancestors;
        if (!prior_parent || !next_parent || !profile_parent
            || !outside_ancestor(root,result.installed_root,ancestors)
            || !outside_ancestor(installed_root,result.scratch_root,ancestors)
            || !outside_ancestor(installed_profile,result.scratch_root,ancestors)
            || HeldInstallation::digest_small_profile(profile)!=plan.previous_profile) return {};
        return result;
    } catch(...) { return {}; }
}

#ifdef PRESSENSE_DISPOSABLE_PARENT_INERT_FIXTURE
bool fixture_disposable_parent(HANDLE scratch,HANDLE child,HANDLE excluded) noexcept {
    try {
        FILE_ID_INFO expected{}, forbidden{};
        std::vector<Handle> retain;
        return GetFileInformationByHandleEx(scratch,FileIdInfo,&expected,sizeof(expected))
            && GetFileInformationByHandleEx(excluded,FileIdInfo,&forbidden,sizeof(forbidden))
            && exact_parent(child,expected) && outside_ancestor(scratch,forbidden,retain)
            && outside_ancestor(excluded,expected,retain);
    } catch (...) { return false; }
}
#elif !defined(PRESSENSE_DISPOSABLE_PREDECESSOR_ONLY_BUILD)
std::unique_ptr<ProtectedDisposableWriter> make_disposable_transaction_writer(
    const ApprovedDisposableCapsule& capsule,Handle root,HeldInstallation previous,
    HeldInstallation candidate,Handle installed_root,Handle installed_profile,
    std::unique_ptr<DisposableOwnerAuthority> backing,std::shared_ptr<DisposableCandidateActivation> activation) noexcept {
    try {
        const auto pins=capsule.binding();
        const auto scope=capsule.scope();
        if (!backing || !activation || !capsule.still_current() || !capsule.original_cutoff() || capsule.original_cutoff()!=scope.original_cutoff
            || GetTickCount64()>=scope.original_cutoff
            || !plain(root.value,pins.scratch_root,true)
            || !plain(installed_root.value,pins.installed_root,true)
            || !plain(installed_profile.value,pins.installed_profile_record,false)
            || same(pins.scratch_root,pins.installed_root)
            || same(pins.previous,pins.installed_root) || same(pins.candidate,pins.installed_root)
            || same(pins.profile_record,pins.installed_profile_record)
            || !plain(previous.held_directory(),pins.previous,true) || !plain(candidate.held_directory(),pins.candidate,true)
            || same(pins.previous,pins.candidate)
            || pins.previous.VolumeSerialNumber!=pins.scratch_root.VolumeSerialNumber
            || pins.candidate.VolumeSerialNumber!=pins.scratch_root.VolumeSerialNumber
            || pins.profile_record.VolumeSerialNumber!=pins.scratch_root.VolumeSerialNumber
            || pins.plan.previous_profile!=scope.profile || scope.profile==Digest{})
            return {};
        auto previous_parent=exact_parent(previous.held_directory(),pins.scratch_root);
        auto candidate_parent=exact_parent(candidate.held_directory(),pins.scratch_root);
        std::vector<Handle> ancestors;
        if (!previous_parent || !candidate_parent
            || !outside_ancestor(root.value,pins.installed_root,ancestors)
            || !outside_ancestor(installed_root.value,pins.scratch_root,ancestors)
            || !outside_ancestor(installed_profile.value,pins.scratch_root,ancestors)
            || !previous.unchanged() || !candidate.unchanged() || GetTickCount64()>=scope.original_cutoff) return {};
        return std::make_unique<BoundWriter>(std::move(root),std::move(previous_parent),std::move(candidate_parent),
            std::move(installed_root),std::move(installed_profile),std::move(ancestors),std::move(previous),std::move(candidate),
            std::move(backing),pins,scope,std::move(activation));
    } catch (...) { return {}; }
}
#endif
}
