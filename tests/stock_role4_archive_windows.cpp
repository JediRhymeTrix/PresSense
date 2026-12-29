#include "../desktop/src/update_canonical_alpha_decoder_windows.hpp"
#include <algorithm>
#include <string>

namespace {
using namespace pressense::bootstrap;
std::string hex(unsigned char v,std::size_t width=32) {
    constexpr auto chars="0123456789abcdef";
    std::string text;
    for(std::size_t i=0;i<width;++i) {text.push_back(chars[v>>4]);text.push_back(chars[v&15]);}
    return text;
}
VerifiedIssuerProfile profile(){
    VerifiedIssuerProfile p{};
    auto& r=p.subject.release;
    r.repository_id=1480203745;r.release_id=18;r.size=512;r.flavor=1;r.channel=2;
    r.original_cutoff=GetTickCount64()+5000;
    constexpr std::string_view tag="v0.2.0-alpha.18";
    std::copy(tag.begin(),tag.end(),r.tag.begin());
    r.source.fill(0x11);r.artifact.fill(0x12);r.catalog.fill(0x13);
    p.core_inventory_digest=r.catalog;p.issuer_workflow.fill(0x14);
    p.statement_digest.fill(0x15);p.consent_nonce.fill(0x16);
    p.signed_at=100;p.expires_at=200;
    for(unsigned int i=0;i<4;++i)p.subject.inventory[i].fill(static_cast<unsigned char>(0x20+i));
    return p;
}
std::string prefix(unsigned char index,unsigned char outer,unsigned int outer_id){
    return R"({"protocol":"initial-alpha-enrollment-v1","repository_id":1480203745,"release_id":18,"tag":"v0.2.0-alpha.18","source_commit":")"+
        hex(0x11,20)+R"(","target":"windows-x64-managed-v1","index_sha256":")"+hex(index)+
        R"(","managed_asset":"PresSense-v0.2.0-alpha.18-windows-x64-managed.zip","managed_asset_id":19,"managed_sha256":")"+
        hex(0x12)+R"(","managed_size":512,"enrollment_asset":"PresSense-v0.2.0-alpha.18-windows-x64-first-enrollment.zip","enrollment_asset_id":)"+
        std::to_string(outer_id)+R"(,"enrollment_sha256":")"+hex(outer)+R"(","enrollment_size":1024,"core_manifest_sha256":")"+
        hex(0x30)+R"(","core_inventory_sha256":")"+hex(0x13)+R"(","core_roles":[")"+
        hex(0x20)+R"(",")"+hex(0x21)+R"(",")"+hex(0x22)+R"(",")"+hex(0x23)+R"("],"companion_manifest_sha256":")"+
        hex(0x31)+R"(","companion_roles":[")"+hex(0x32)+R"(",")"+hex(0x33)+R"(",")"+hex(0x34)+
        R"("],"issuer_workflow_commit":")"+hex(0x14,20)+R"(","issuer_statement_sha256":")"+hex(0x15)+R"(","signed_at":)";
}
bool accepted(const VerifiedIssuerProfile& p,const std::optional<FirstRole4ArchiveBinding>& binding,
    unsigned char index,unsigned char outer,unsigned int outer_id) {
    auto expect=prefix(index,outer,outer_id);
    auto raw=expect+R"(100,"expires":180})";
    CanonicalAlphaDecoder decoder(std::move(expect),p,p.subject.release.original_cutoff,binding);
    return decoder.decode_verified({reinterpret_cast<const unsigned char*>(raw.data()),raw.size()},p.consent_nonce).has_value();
}
}
int main(){
    const auto p=profile();
    FirstRole4ArchiveBinding b{};
    b.index_sha256.fill(0x51);b.enrollment_sha256.fill(0x52);b.enrollment_asset_id=20;
    if(!accepted(p,b,0x51,0x52,20))return 1;
    if(accepted(p,b,0x53,0x52,20))return 2;
    if(accepted(p,b,0x51,0x53,20))return 3;
    if(accepted(p,b,0x51,0x52,21))return 4;
    if(accepted(p,FirstRole4ArchiveBinding{},0x51,0x52,20))return 5;
    if(!accepted(p,std::nullopt,0x53,0x52,20))return 6;
    return 0;
}
