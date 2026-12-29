#include "update_reviewed_stock_local_supply_windows.hpp"
#include "update_owner_enable_windows.hpp"
#include "update_standard_interactive_windows.hpp"

#include <algorithm>
#include <atomic>
#include <utility>

namespace pressense::bootstrap {
namespace {
std::atomic_flag attempted;
thread_local std::optional<ApprovedStockLocalBundle> retained;

bool stock_file_id_same(const FILE_ID_INFO& a,const FILE_ID_INFO& b) noexcept {
    return a.VolumeSerialNumber&&a.VolumeSerialNumber==b.VolumeSerialNumber&&
        std::any_of(std::begin(a.FileId.Identifier),std::end(a.FileId.Identifier),[](auto v){return v!=0;})&&
        std::memcmp(a.FileId.Identifier,b.FileId.Identifier,sizeof(a.FileId.Identifier))==0;
}
bool current(const ApprovedStockLocalBundle& value) noexcept {
    const auto& p=value.origin;
    const auto end=p.approved.subject.release.original_cutoff;
    const auto now=GetTickCount64();
    return p.current&&p.original&&now<end&&end-now<=5000&&
        stock_bootstrap_cancel(p.original_cancel.value)&&p.current(p.original.get())&&GetTickCount64()<end;
}
bool holds_sealed_namespace(const ApprovedStockLocalBundle& value) noexcept {
    if(!value.prepared_record_namespace||value.origin.record||value.origin.reviewed_record==Digest{})return false;
    const auto& ns=*value.prepared_record_namespace;
    FILE_ID_INFO got{};
    FILE_STANDARD_INFO info{};
    FILE_ATTRIBUTE_TAG_INFO tag{};
    return stock_bootstrap_access(ns.directory.value,stock_first_psi1_namespace_rights)
        &&GetFileInformationByHandleEx(ns.directory.value,FileIdInfo,&got,sizeof(got))
        &&stock_file_id_same(got,ns.directory_id)&&got.VolumeSerialNumber==value.origin.record_id.VolumeSerialNumber
        &&!stock_file_id_same(got,value.origin.record_id)
        &&std::any_of(std::begin(value.origin.record_id.FileId.Identifier),
            std::end(value.origin.record_id.FileId.Identifier),[](auto v){return v!=0;})
        &&GetFileInformationByHandleEx(ns.directory.value,FileStandardInfo,&info,sizeof(info))
        &&info.Directory&&!info.DeletePending
        &&GetFileInformationByHandleEx(ns.directory.value,FileAttributeTagInfo,&tag,sizeof(tag))
        &&!(tag.FileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)&&stock_admin_protected_record(ns.directory.value);
}
bool congruent(const AlreadyHeldReviewedStockIssuerOriginal& source) noexcept {
    const auto& peer=source.supervisor;
    const auto& bundle=source.local;
    const auto& program=bundle.program;
    const auto& input=bundle.origin;
    const auto& owner=program.owner;
    if(peer.endpoint||!peer.image||!peer.process||peer.server.pid==GetCurrentProcessId()
        ||!peer.current||!same_stock_bootstrap_lease(peer.lease,input.original)
        ||!same_stock_bootstrap_lease(owner.original,input.original)||owner.current!=input.current||peer.current!=input.current
        ||!stock_bootstrap_cancel(peer.original_cancel.value)
        ||!same_enable_object(peer.original_cancel.value,input.original_cancel.value)
        ||peer.cutoff!=input.approved.subject.release.original_cutoff||owner.expected.subject!=input.approved.subject
        ||owner.expected.statement_digest!=input.approved.statement_digest
        ||input.issuer.pid!=GetCurrentProcessId()||!input.issuer_tools||!input.issuer_process
        ||!input.issuer_image||!input.verifier_image||!owner.issuer_tools.unchanged()||!owner.target.unchanged()
        ||!current(bundle)||!holds_sealed_namespace(bundle)||source.challenge==Digest{}||source.binding==Digest{}
        ||bundle.request_sha256==Digest{}||bundle.prefix_sha256==Digest{}
        ||program.purpose!=StockFirstProgramPurpose::handoff_original_to_supervisor||program.complete||!program.supervisor_pipe)
        return false;
    const auto& custody=*program.supervisor_pipe;
    if(custody.endpoint||!custody.local_image||!custody.peer_image||
        !same_stock_bootstrap_lease(custody.held_original,input.original)
        ||custody.current!=input.current||custody.challenge!=source.challenge||custody.original_binding!=source.binding
        ||custody.original!=input.approved.subject||custody.local!=input.issuer||custody.peer!=peer.server
        ||!same_enable_object(custody.peer_process.value,peer.process.value)
        ||!same_enable_object(custody.peer_image->image(Role::launcher),peer.image->image(Role::launcher))
        ||!same_enable_object(custody.local_image->image(Role::launcher),input.issuer_tools->image(Role::launcher)))
        return false;
    Handle real_self;
    const auto self=GetCurrentProcess();
    constexpr DWORD query=PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE;
    return DuplicateHandle(self,self,self,&real_self.value,query,FALSE,0)
        &&same_enable_object(input.issuer_process.value,real_self.value)
        &&corroborate_approved_cross_token_process(real_self.value,*input.issuer_tools,input.issuer,true)
        &&corroborate_approved_cross_token_process(peer.process.value,*peer.image,peer.server,true)
        &&current(bundle);
}
}
std::optional<ApprovedStockBootstrapPeer> take_approved_stock_bootstrap_peer_once() noexcept {
    if(attempted.test_and_set()||!standard_interactive_token())return {};
    auto source=take_already_held_reviewed_stock_issuer_original_once();
    if(!source||!congruent(*source))return {};
    retained.emplace(std::move(source->local));
    return std::move(source->supervisor);
}
std::optional<ApprovedStockLocalBundle> take_prepared_stock_local_bundle_once() noexcept {
    // The reviewed entry verifies actual inherited supervisor and pipe first.
    // A failed/stale take consumes the original, never opens a fresh scope.
    auto value=std::exchange(retained,std::nullopt);
    if(!value||!current(*value)||!holds_sealed_namespace(*value))return {};
    return value;
}
}
