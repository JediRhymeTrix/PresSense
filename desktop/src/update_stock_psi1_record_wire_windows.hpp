#pragma once
#include "update_stock_first_origin_windows.hpp"
#include <aclapi.h>
#include <vector>

namespace pressense::bootstrap {
inline bool stock_admin_protected_record(HANDLE file) noexcept {
    PSID owner{}; PACL acl{}; PSECURITY_DESCRIPTOR desc{};
    if(GetSecurityInfo(file,SE_FILE_OBJECT,OWNER_SECURITY_INFORMATION|DACL_SECURITY_INFORMATION,
        &owner,nullptr,&acl,nullptr,&desc)!=ERROR_SUCCESS)return false;
    struct Release{PSECURITY_DESCRIPTOR desc;~Release(){LocalFree(desc);}} const held{desc};
    SECURITY_DESCRIPTOR_CONTROL control{}; DWORD revision{};
    const auto admin=[](PSID sid){return sid&&IsValidSid(sid)&&
        (IsWellKnownSid(sid,WinLocalSystemSid)||IsWellKnownSid(sid,WinBuiltinAdministratorsSid));};
    if(!admin(owner)||!acl||!IsValidAcl(acl)||!GetSecurityDescriptorControl(desc,&control,&revision)||
        !(control&SE_DACL_PROTECTED))return false;
    constexpr DWORD write=FILE_WRITE_DATA|FILE_APPEND_DATA|FILE_WRITE_EA|FILE_WRITE_ATTRIBUTES|FILE_DELETE_CHILD|
        DELETE|WRITE_DAC|WRITE_OWNER|GENERIC_WRITE|GENERIC_ALL;
    for(DWORD i=0;i<acl->AceCount;++i){
        void* row{}; if(!GetAce(acl,i,&row)||!row)return false;
        const auto* header=static_cast<const ACE_HEADER*>(row);
        if(header->AceType!=ACCESS_ALLOWED_ACE_TYPE||header->AceSize<sizeof(ACCESS_ALLOWED_ACE))return false;
        const auto* ace=static_cast<const ACCESS_ALLOWED_ACE*>(row);
        if((ace->Mask&write)&&!admin(const_cast<DWORD*>(&ace->SidStart)))return false;
    }
    return true;
}
inline std::vector<unsigned char> encode_stock_origin_psi1(const ProtectedStockOriginInput& supplied) {
    // Local portable wire: PSI1, all integers unsigned LE64, fixed raw IDs,
    // release/enrollment fields in declaration order, then profile and lease.
    std::vector<unsigned char> exact{'P','S','I','1'};
    const auto bytes=[&](const auto& a){for(const auto c:a)exact.push_back(static_cast<unsigned char>(c));};
    const auto integer=[&](std::uint64_t n){for(unsigned i=0;i<8;++i)exact.push_back(static_cast<unsigned char>(n>>(8*i)));};
    const auto file=[&](const FILE_ID_INFO& id){integer(id.VolumeSerialNumber);bytes(id.FileId.Identifier);};
    bytes(supplied.issuer_digest); bytes(supplied.verifier_digest); file(supplied.issuer_file); file(supplied.verifier_file);
    integer(supplied.issuer.pid); integer(supplied.issuer.session); integer(supplied.issuer.creation);
    bytes(supplied.immutable_index);bytes(supplied.immutable_first_archive);integer(supplied.first_archive_asset_id);
    const auto& subject=supplied.approved.subject; const auto& e=subject.enrollment; const auto& r=subject.release;
    for(const auto* d:{&e.install,&e.slot,&e.build,&e.profile})bytes(*d);
    integer(e.generation);
    bytes(r.catalog); bytes(r.artifact); bytes(r.source); bytes(r.tag);
    for(const auto n:{r.revision,r.consent,r.size,r.repository_id,r.release_id,r.original_cutoff,r.focus_epoch})integer(n);
    exact.push_back(r.flavor); exact.push_back(r.channel);
    for(const auto& d:subject.inventory)bytes(d);
    const auto& p=supplied.approved;
    bytes(p.issuer_workflow); bytes(p.statement_digest); bytes(p.core_inventory_digest); bytes(p.consent_nonce);
    for(const auto n:{p.signed_at,p.expires_at,supplied.issued,supplied.expires})integer(static_cast<std::uint64_t>(n));
    return exact;
}
}
