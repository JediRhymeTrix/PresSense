#include "update_canonical_alpha_decoder_windows.hpp"
#include <algorithm>
#include <charconv>
#include <utility>

namespace pressense::bootstrap {
namespace {
bool decimal(std::string_view& input,std::int64_t& out) noexcept {
    if(input.empty() || input.front()<'1' || input.front()>'9') return false;
    const auto res=std::from_chars(input.data(),input.data()+input.size(),out);
    if(res.ec!=std::errc{} || out<=0) return false;
    input.remove_prefix(static_cast<size_t>(res.ptr-input.data()));
    return true;
}
bool consume_token(std::string_view& v,std::string_view prefix) noexcept {
    if(!v.starts_with(prefix))return false;
    v.remove_prefix(prefix.size());return true;
}
bool identifier(std::string_view& v,std::string_view& value) noexcept {
    if(!consume_token(v,"\""))return false;
    const auto end=v.find('"');
    if(end==0||end==std::string_view::npos)return false;
    for(char b:v.substr(0,end)) if(!((b>='a'&&b<='z')||(b>='A'&&b<='Z')||
        (b>='0'&&b<='9')||b=='-'||b=='_'||b=='.'))return false;
    value=v.substr(0,end);
    v.remove_prefix(end+1);return true;
}
template <typename Bytes>
bool hex_matches(std::string_view v,const Bytes& bytes) noexcept {
    constexpr char digits[]="0123456789abcdef";
    if(v.size()!=bytes.size()*2) return false;
    for(size_t i=0;i<bytes.size();++i)
        if(v[2*i]!=digits[bytes[i]>>4] || v[2*i+1]!=digits[bytes[i]&15])return false;
    return true;
}
bool fields(std::string_view v,const VerifiedIssuerProfile& scope,
    const std::optional<FirstRole4ArchiveBinding>& archive) noexcept {
    if(archive&&(archive->index_sha256==Digest{}||archive->enrollment_sha256==Digest{}||
        archive->index_sha256==archive->enrollment_sha256||!archive->enrollment_asset_id))return false;
    constexpr std::string_view protocol=R"({"protocol":"initial-alpha-enrollment-v1")";
    if(!consume_token(v,protocol))return false;
    struct field {std::string_view key; unsigned kind;};
    constexpr field expected[]{
        {R"(,"repository_id":)",0},{R"(,"release_id":)",0},{R"(,"tag":)",1},
        {R"(,"source_commit":)",1},{R"(,"target":)",1},{R"(,"index_sha256":)",1},
        {R"(,"managed_asset":)",1},{R"(,"managed_asset_id":)",0},{R"(,"managed_sha256":)",1},
        {R"(,"managed_size":)",0},{R"(,"enrollment_asset":)",1},{R"(,"enrollment_asset_id":)",0},
        {R"(,"enrollment_sha256":)",1},{R"(,"enrollment_size":)",0},{R"(,"core_manifest_sha256":)",1},
        {R"(,"core_inventory_sha256":)",1},{R"(,"core_roles":)",4},{R"(,"companion_manifest_sha256":)",1},
        {R"(,"companion_roles":)",3},{R"(,"issuer_workflow_commit":)",1},{R"(,"issuer_statement_sha256":)",1}
    };
    const auto& release=scope.subject.release;
    if(release.flavor!=1 || release.channel!=2) return false;
    const auto end=std::find(release.tag.begin(),release.tag.end(),'\0');
    if(end==release.tag.end())return false;
    const std::string_view tag(release.tag.data(),static_cast<size_t>(end-release.tag.begin()));
    unsigned index=0;
    for(const auto& f:expected) {
        if(!consume_token(v,f.key))return false;
        std::int64_t n{};
        std::string_view value;
        if(f.kind==0) {
            if(!decimal(v,n))return false;
            const auto u=static_cast<std::uint64_t>(n);
            if((index==0&&u!=release.repository_id)||(index==1&&u!=release.release_id)||
                (index==9&&u!=release.size)||(archive&&index==11&&u!=archive->enrollment_asset_id))return false;
        }
        else if(f.kind==1) {
            if(!identifier(v,value))return false;
            if((index==2&&value!=tag)||(index==3&&!hex_matches(value,release.source))||
                (index==4&&value!="windows-x64-managed-v1")||(index==8&&!hex_matches(value,release.artifact))||
                (index==15&&(!hex_matches(value,release.catalog)||!hex_matches(value,scope.core_inventory_digest)))||
                (archive&&index==5&&!hex_matches(value,archive->index_sha256))||
                (archive&&index==12&&!hex_matches(value,archive->enrollment_sha256))||
                (index==19&&!hex_matches(value,scope.issuer_workflow))||
                (index==20&&!hex_matches(value,scope.statement_digest)))return false;
            if(index==6 || index==10) {
                constexpr std::string_view start="PresSense-";
                const std::string_view suffix = index==6 ? "-windows-x64-managed.zip" : "-windows-x64-first-enrollment.zip";
                if(!consume_token(value,start)||!consume_token(value,tag)||value!=suffix)return false;
            }
        }
        else {
            if(!consume_token(v,"["))return false;
            for(unsigned i=0;i<f.kind;++i) {
                if((i&&!consume_token(v,","))||!identifier(v,value))return false;
                if(index==16&&!hex_matches(value,scope.subject.inventory[i]))return false;
            }
            if(!consume_token(v,"]"))return false;
        }
        ++index;
    }
    return v==R"(,"signed_at":)";
}

}
CanonicalAlphaDecoder::CanonicalAlphaDecoder(std::string prefix,VerifiedIssuerProfile independent,
    std::uint64_t cutoff) noexcept : CanonicalAlphaDecoder(std::move(prefix),independent,cutoff,{}) {}

CanonicalAlphaDecoder::CanonicalAlphaDecoder(std::string prefix,VerifiedIssuerProfile independent,
    std::uint64_t cutoff,std::optional<FirstRole4ArchiveBinding> archive) noexcept :
    prefix_(std::move(prefix)),expected_(independent),cutoff_(cutoff),archive_(std::move(archive)) {}

std::optional<VerifiedIssuerProfile> CanonicalAlphaDecoder::decode_verified(
    std::span<const unsigned char> raw,const Digest& challenge) noexcept {
    constexpr std::string_view expires=R"(,"expires":)";
    if(std::exchange(used_,true)||!cutoff_||cutoff_!=expected_.subject.release.original_cutoff||
        GetTickCount64()>=cutoff_||expected_.consent_nonce!=challenge||
        raw.empty()||raw.size()>4096||!fields(prefix_,expected_,archive_)||
        expected_.signed_at<=0||expected_.expires_at<=expected_.signed_at) return {};
    std::string_view input{reinterpret_cast<const char*>(raw.data()),raw.size()};
    if(!input.starts_with(prefix_)) return {};
    input.remove_prefix(prefix_.size());
    std::int64_t signed_epoch{}, expire_epoch{};
    if(!decimal(input,signed_epoch)||!input.starts_with(expires)) return {};
    input.remove_prefix(expires.size());
    if(!decimal(input,expire_epoch)||input!="}"||signed_epoch!=expected_.signed_at||
        expire_epoch>expected_.expires_at||expire_epoch<=signed_epoch||GetTickCount64()>=cutoff_)return {};
    auto bounded=expected_;
    bounded.expires_at=expire_epoch;
    return bounded;
}
}
