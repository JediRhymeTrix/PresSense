#include "update_stock_bootstrap_receipt_windows.hpp"
#include "update_stock_psi1_record_wire_windows.hpp"
#include "update_owner_enable_windows.hpp"

#include <atomic>
#include <bcrypt.h>
#include <limits>

namespace pressense::bootstrap {
namespace {
thread_local std::optional<ProtectedStockOriginInput> admitted;
std::atomic_flag attempted;
bool same_lease(const std::shared_ptr<void>& a,const std::shared_ptr<void>& b) noexcept {
    return a&&a==b&&!a.owner_before(b)&&!b.owner_before(a);
}
bool hash_is(std::span<const unsigned char> bytes,const Digest& expected,std::size_t maximum) noexcept {
    if(bytes.empty()||bytes.size()>maximum||expected==Digest{})return false;
    BCRYPT_ALG_HANDLE alg{};
    if(BCryptOpenAlgorithmProvider(&alg,BCRYPT_SHA256_ALGORITHM,nullptr,0)<0)return false;
    Digest output{};
    const auto status=BCryptHash(alg,nullptr,0,const_cast<PUCHAR>(bytes.data()),static_cast<ULONG>(bytes.size()),
        output.data(),static_cast<ULONG>(output.size()));
    BCryptCloseAlgorithmProvider(alg,0);
    return status>=0&&output==expected;
}
bool read_exact_psi1(const ApprovedStockBootstrapPeer& peer,HANDLE cancel,
        const std::vector<unsigned char>& expected) {
    if(expected.empty()||expected.size()>4096||!approved_stock_bootstrap_peer(peer,false)
        ||!cancel||WaitForSingleObject(cancel,0)!=WAIT_TIMEOUT)return false;
    const auto pipe=peer.endpoint.value;
    DWORD info{},state{};
    if(!GetNamedPipeInfo(pipe,&info,nullptr,nullptr,nullptr)||!(info&PIPE_TYPE_MESSAGE)
        ||!GetNamedPipeHandleStateW(pipe,&state,nullptr,nullptr,nullptr,nullptr,0)
        ||!(state&PIPE_READMODE_MESSAGE)||!(state&PIPE_NOWAIT))return false;
    // The supervisor sends the complete message before issuer resume.
    // A missing or partial message denies; no async drain or retry.
    std::vector<unsigned char> got(expected.size()+1);
    DWORD n{};
    if(!ReadFile(pipe,got.data(),static_cast<DWORD>(got.size()),&n,nullptr))return false;
    return n==expected.size()&&std::equal(expected.begin(),expected.end(),got.begin())
        &&approved_stock_bootstrap_peer(peer,false)&&WaitForSingleObject(cancel,0)==WAIT_TIMEOUT;
}
}
std::optional<StockFirstProgram> acquire_stock_first_program(const ApprovedStockBootstrapPeer& peer) noexcept {
    if(attempted.test_and_set()||!approved_stock_bootstrap_peer(peer,false))return {};
    try {
        auto approved=take_prepared_stock_local_bundle_once();
        if(!approved)return {};
        auto& program=approved->program;
        auto& input=approved->origin;
        const auto& owner=program.owner;
        if(program.purpose!=StockFirstProgramPurpose::handoff_original_to_supervisor||program.complete
            ||!program.supervisor_pipe||static_cast<bool>(input.record)==approved->prepared_record_namespace.has_value()
            ||!input.issuer_image||!input.verifier_image
            ||!input.issuer_process||!input.original_cancel||!input.issuer_tools
            ||!same_enable_object(peer.original_cancel.value,input.original_cancel.value)
            ||!same_lease(owner.original,peer.lease)||!same_lease(input.original,peer.lease)
            ||owner.current!=peer.current||input.current!=peer.current
            ||!same_lease(program.supervisor_pipe->held_original,peer.lease)||program.supervisor_pipe->current!=peer.current
            ||owner.expected.subject!=input.approved.subject||program.supervisor_pipe->original!=input.approved.subject
            ||input.approved.subject.release.original_cutoff!=peer.cutoff
            ||owner.expected.statement_digest!=input.approved.statement_digest
            ||input.issuer.pid!=GetCurrentProcessId()||!owner.issuer_tools.unchanged()
            ||!owner.target.unchanged()||!input.issuer_tools->unchanged()
            ||!hash_is(owner.bounded_verifier_request,approved->request_sha256,7u*256u*1024u)
            ||!hash_is({reinterpret_cast<const unsigned char*>(owner.reviewed_response_prefix.data()),
                owner.reviewed_response_prefix.size()},approved->prefix_sha256,4096))return {};
        const auto expected=encode_stock_origin_psi1(input);
        if(!hash_is(expected,input.reviewed_record,4096))return {};
        if(approved->prepared_record_namespace){
            input.record=reopen_prepared_stock_psi1(*approved->prepared_record_namespace,input.record_id,input.reviewed_record);
            if(!input.record||!approved_stock_bootstrap_peer(peer,false))return {};
        }
        if(!read_exact_psi1(peer,input.original_cancel.value,expected))return {};
        admitted.emplace(std::move(input));
        return std::move(program);
    }catch(...){return {};}
}
std::optional<ProtectedStockOriginInput> take_independent_stock_origin_once() noexcept {
    return std::exchange(admitted,std::nullopt);
}
}
