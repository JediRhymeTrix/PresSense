#include "update_native_first_issuer_pins.hpp"
#include "update_standard_interactive_windows.hpp"
#include "update_disposable_capsule_reader_windows.hpp"
#include <algorithm>
#include <bcrypt.h>
#include <charconv>
#include <iterator>
#include "update_disposable_capsule_snapshot_windows.hpp"
#include <wincrypt.h>

namespace pressense::bootstrap {
namespace {
// Build the independent issuer before freezing its exact image hash.
// The issuer measures the separately built Go verifier, never its own
// future SHA. Consumers independently pin the issuer and use the existing
// four-domain predicate. Build modes are mutually exclusive.
#if defined(PRESSENSE_STANDALONE_DISPOSABLE_VERIFIER_SHA256)
#if defined(PRESSENSE_DISPOSABLE_ALPHA_ISSUER_SHA256) || defined(PRESSENSE_DISPOSABLE_ALPHA_VERIFIER_SHA256) || defined(PRESSENSE_COMMISSIONED_ALPHA_ISSUER_SHA256) || defined(PRESSENSE_COMMISSIONED_ALPHA_VERIFIER_SHA256)
#error "Standalone disposable issuer and consumer image pins are distinct build modes"
#endif
constexpr std::string_view standalone_verifier=PRESSENSE_STANDALONE_DISPOSABLE_VERIFIER_SHA256;
static_assert(first_issuer_pins::canonical_pin(standalone_verifier));
#endif

bool measured_reader_role(const HeldInstallation& tools,HANDLE verifier,HANDLE exact_issuer) noexcept {
#if defined(PRESSENSE_STANDALONE_DISPOSABLE_VERIFIER_SHA256)
    // This branch must be compiled only into the independently approved
    // issuer. Its role still relies on the retained covered process/job and
    // standard-token gate, rather than an executable name or a selector.
    const auto digest=HeldInstallation::digest_held_regular(verifier);
    return standard_interactive_token() && exact_issuer && GetProcessId(exact_issuer)==GetCurrentProcessId()
        && digest && tools.unchanged()
        && first_issuer_pins::exact_pin(standalone_verifier,*digest);
#else
    (void)exact_issuer;
    return measured_disposable_first_images(tools,verifier);
#endif
}

template<class Bytes> std::string hex(const Bytes& bytes) {
    constexpr char digits[]="0123456789abcdef";
    std::string out;
    for (unsigned char c:bytes) { out.push_back(digits[c>>4]); out.push_back(digits[c&15]); }
    return out;
}
std::optional<Digest> hash(std::span<const unsigned char> bytes) noexcept {
    if (bytes.empty() || bytes.size()>256*1024) return {};
    BCRYPT_ALG_HANDLE alg{};
    if (BCryptOpenAlgorithmProvider(&alg,BCRYPT_SHA256_ALGORITHM,nullptr,0)<0) return {};
    Digest digest{};
    const auto rc=BCryptHash(alg,nullptr,0,const_cast<PUCHAR>(bytes.data()),
        static_cast<ULONG>(bytes.size()),digest.data(),static_cast<ULONG>(digest.size()));
    BCryptCloseAlgorithmProvider(alg,0);
    if (rc<0) return {};
    return digest;
}
std::string b64(std::span<const unsigned char> input) {
    DWORD size{};
    constexpr DWORD flags=CRYPT_STRING_BASE64|CRYPT_STRING_NOCRLF;
    if (!CryptBinaryToStringA(input.data(),static_cast<DWORD>(input.size()),flags,nullptr,&size) || !size) return {};
    std::string result(size,'\0');
    if (!CryptBinaryToStringA(input.data(),static_cast<DWORD>(input.size()),flags,result.data(),&size)) return {};
    result.resize(size);
    return result;
}
bool observed(HANDLE handle,const FILE_ID_INFO& expected,bool directory) noexcept {
    FILE_ID_INFO actual{};
    FILE_ATTRIBUTE_TAG_INFO attr{};
    return handle && GetFileType(handle)==FILE_TYPE_DISK && expected.VolumeSerialNumber
        && GetFileInformationByHandleEx(handle,FileIdInfo,&actual,sizeof(actual))
        && GetFileInformationByHandleEx(handle,FileAttributeTagInfo,&attr,sizeof(attr))
        && actual.VolumeSerialNumber==expected.VolumeSerialNumber
        && std::equal(std::begin(actual.FileId.Identifier),std::end(actual.FileId.Identifier),
            std::begin(expected.FileId.Identifier))
        && !(attr.FileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)
        && bool(attr.FileAttributes&FILE_ATTRIBUTE_DIRECTORY)==directory;
}
bool held(const NativeDisposableObservations& o) noexcept {
    return observed(o.root,o.writer.scratch_root,true) && observed(o.previous,o.writer.previous,true)
        && observed(o.candidate,o.writer.candidate,true) && observed(o.profile,o.writer.profile_record,false)
        && observed(o.installed_root,o.writer.installed_root,true)
        && observed(o.installed_profile,o.writer.installed_profile_record,false)
        && HeldInstallation::digest_small_profile(o.profile)==o.scope.profile
        && HeldInstallation::digest_held_regular(o.launcher_image)==o.launcher
        && HeldInstallation::digest_held_regular(o.catalog)==o.scope.catalog;
}

std::optional<Digest> installed_exclusion(const DisposableWriterBinding& w) noexcept {
    // Two ordered kernel File IDs: the installed root and profile. The exact
    // independently approved input binds this domain-separated hash to them.
    constexpr std::string_view domain="presense-disposable-installed-exclusion-v1";
    std::array<unsigned char,domain.size()+48> encoded{};
    std::copy(domain.begin(),domain.end(),encoded.begin());
    auto out=encoded.begin()+domain.size();
    for (const auto* id:{&w.installed_root,&w.installed_profile_record}) {
        for(unsigned i=0;i<8;++i) *out++=static_cast<unsigned char>(id->VolumeSerialNumber>>(8*i));
        out=std::copy(std::begin(id->FileId.Identifier),std::end(id->FileId.Identifier),out);
    }
    return hash(encoded);
}
std::string native_id(const FILE_ID_INFO& id) {
    return "{\"Volume\":"+std::to_string(id.VolumeSerialNumber)+",\"File\":\""+hex(id.FileId.Identifier)+"\"}";
}
std::string expected_scope(const NativeDisposableObservations& o,const Digest& excluded,bool pending=false) {
    // Fixed Go struct field order; all values here are typed native data.
    std::string out="{";
    auto str=[&](std::string_view key,const std::string& value) {
        if (out.size()!=1) out+=',';
        out+='"';out+=key;out+="\":\"";out+=value;out+='"';
    };
    auto raw=[&](std::string_view key,const std::string& value) {
        out+=",\"";out+=key;out+="\":";out+=value;
    };
    str("SourceCommit",hex(o.source));str("SourceTree",hex(o.tree));str("Challenge",hex(o.scope.challenge));
    str("Catalog",hex(o.scope.catalog));str("Profile",hex(o.scope.profile));str("Launcher",hex(o.launcher));
    str("InstallationExclusion",hex(excluded));str("ApprovalArtifactDigest",hex(o.approval_artifact));
    str("OwnerRunWitnessDigest",pending?std::string{}:hex(o.kickoff_witness));
    raw("Root",native_id(o.writer.scratch_root));raw("Previous",native_id(o.writer.previous));
    raw("Candidate",native_id(o.writer.candidate));raw("ProfileRecord",native_id(o.writer.profile_record));
    const auto& p=o.writer.plan;
    str("Installation",hex(p.installation));str("ApprovedRelease",hex(p.approved_release));
    str("PreviousSlot",hex(p.previous_slot));str("NextSlot",hex(p.next_slot));
    raw("OriginalCutoff",std::to_string(o.scope.original_cutoff));raw("Creation",std::to_string(o.scope.creation));
    raw("ConsentGeneration",std::to_string(p.consent_generation));raw("PID",std::to_string(o.scope.pid));
    raw("Session",std::to_string(o.scope.session));raw("WorkflowRun",std::to_string(o.workflow_run));
    raw("KickoffRun",std::to_string(o.kickoff_run));raw("ApprovalEnvironment",std::to_string(o.approval_environment));
    out+='}';return out;
}
std::optional<std::int64_t> decode_reply(std::string_view reply,const Digest& grant,
    const std::array<unsigned char,20>& workflow) {
    const auto prefix=R"json({"protocol":"windows-disposable-capsule-v1","grant_sha256":")json"+hex(grant)
        +R"json(","workflow_commit":")json"+hex(workflow)+R"json(","expires_at":)json";
    if (!reply.starts_with(prefix) || !reply.ends_with('}')) return {};
    reply.remove_prefix(prefix.size()); reply.remove_suffix(1);
    if (reply.empty() || reply.front()<'1'||reply.front()>'9') return {};
    std::int64_t expiry{};
    const auto parsed=std::from_chars(reply.data(),reply.data()+reply.size(),expiry);
    return parsed.ec==std::errc{} && parsed.ptr==reply.data()+reply.size() ? std::optional(expiry) : std::nullopt;
}
}
std::optional<Digest> digest_disposable_preapproval(std::string_view text) noexcept {
    if (text.empty() || text.size()>4096) return {};
    return hash(std::span(reinterpret_cast<const unsigned char*>(text.data()),text.size()));
}

std::optional<std::string> encode_disposable_preapproval_template(
    const NativeDisposableObservations& captured,const Digest& approval_artifact,
    std::uint64_t approval_environment,std::int64_t issued,std::int64_t expires) noexcept {
    try {
        const auto now=disposable_utc_now();
        if (issued<=0 || issued>now || now>=expires || expires-issued>900
            || !captured.scope.original_cutoff || GetTickCount64()>=captured.scope.original_cutoff
            || captured.workflow_run || captured.kickoff_run || captured.approval_environment
            || captured.approval_artifact!=Digest{} || captured.kickoff_witness!=Digest{}
            || !approval_environment || approval_artifact==Digest{} || !held(captured)) return {};
        auto o=captured;
        o.approval_artifact=approval_artifact;
        o.approval_environment=approval_environment;
        const auto excluded=installed_exclusion(o.writer);
        if (!excluded || *excluded==Digest{}) return {};
        auto text=R"json({"Mode":"windows-disposable-qualification-v1","Scope":)json"+
            expected_scope(o,*excluded,true)+",\"Issued\":"+std::to_string(issued)+",\"Expires\":"+std::to_string(expires)+"}";
        if (text.size()>4096 || GetTickCount64()>=captured.scope.original_cutoff
            || disposable_utc_now()>=expires || !held(captured)) return {};
        return text;
    } catch (...) { return {}; }
}

std::optional<ApprovedDisposableCapsule> ProvisionedDisposableCapsuleReader::verify_once(
    const NativeDisposableObservations& observed,std::shared_ptr<const HeldInstallation> tools_owner,
    HANDLE held_verifier,HANDLE actual_issuer,
    ChildIdentity who,std::span<const unsigned char> grant,std::span<const unsigned char> bundle,
    EnrollmentCurrent check,std::shared_ptr<void> protection) noexcept {
    try {
        if (std::exchange(used_,true) || !tools_owner || !check || !protection) return {};
        auto o=observed;
        // Freeze data and retain independent HANDLE values before invoking broker code.
        const auto frozen=disposable_detail::Snapshot::capture(grant,bundle,
            {held_verifier,actual_issuer,o.root,o.previous,o.candidate,o.profile,
                o.installed_root,o.installed_profile,o.launcher_image,o.catalog});
        if (!frozen) return {};
        const auto& handles=frozen->handles;
        const auto verifier=handles[0].value, issuer=handles[1].value;
        o.root=handles[2].value; o.previous=handles[3].value; o.candidate=handles[4].value;
        o.profile=handles[5].value; o.installed_root=handles[6].value; o.installed_profile=handles[7].value;
        o.launcher_image=handles[8].value; o.catalog=handles[9].value;
        const auto& tools=*tools_owner;
        const auto cutoff=o.scope.original_cutoff;
        auto current=[&]() noexcept {
            return cutoff && check && protection && GetTickCount64()<cutoff && check(protection.get())
                && tools.corroborate_inherited(issuer,Role::launcher,who.session)==who && GetTickCount64()<cutoff;
        };
        if (!current() || o.writer.plan.previous_profile!=o.scope.profile
            || !measured_reader_role(tools,verifier,issuer) || !held(o)) return {};
        const auto grant_sha=hash(frozen->grant),bundle_sha=hash(frozen->bundle);
        const auto exclusion=installed_exclusion(o.writer);
        const auto grant64=b64(frozen->grant), bundle64=b64(frozen->bundle);
        if (!grant_sha || !bundle_sha || !exclusion || grant64.empty() || bundle64.empty()) return {};
        const auto request=R"json({"operation":"windows-disposable-capsule-v1","expected":)json"+expected_scope(o,*exclusion)
            +R"json(,"grant":")json"+grant64+R"json(","bundle":")json"+bundle64+"\"}";
        if (request.size()>256*1024 || !current()) return {};
        const auto& directory=tools.bound_directory();
        if (directory.size()<3) return {};
        const auto executable=directory+L"\\pressense-update-verifier.exe";
        const auto no_late=[](void* p) noexcept { return (*static_cast<decltype(current)*>(p))(); };
        auto run=AlphaVerifierRun::park_disposable(executable.c_str(),directory.c_str(),directory[0],
            tools.image(Role::launcher),verifier,no_late,&current);
        if (!run) return {};
        const auto bytes=std::span(reinterpret_cast<const unsigned char*>(request.data()),request.size());
        auto reply=run->exchange_disposable(bytes,verifier,issuer,who,cutoff,no_late,
            &current);
        if (!reply || !current() || !measured_reader_role(tools,verifier,issuer) || !held(o)) return {};
        const auto expiry=decode_reply(*reply,*grant_sha,o.workflow);
        const auto now=disposable_utc_now();
        if (!expiry || now<=0 || *expiry-now<=1 || *expiry-now>900 || !current()) return {};
        const auto until=(std::min)(cutoff,GetTickCount64()+static_cast<std::uint64_t>(*expiry-now-1)*1000);
        if (GetTickCount64()>=until) return {};
        return ApprovedDisposableCapsule{o.scope,o.writer,*expiry,until,{*grant_sha,*bundle_sha},o.launcher};
    } catch(...) { return {}; }
}

bool DisposableIssuerWriterEndpoint::issue_once(Handle pipe,Handle& writer,HANDLE issuer,ChildIdentity exact_issuer,
    HANDLE launcher,HANDLE desktop,HANDLE job,const HeldInstallation& launcher_slot,const HeldInstallation& desktop_slot,
    disposable_desktop::OfferScope offer,const NativeDisposableObservations& local,
    std::shared_ptr<const HeldInstallation> issuer_tools,HANDLE verifier,std::span<const unsigned char> grant,
    std::span<const unsigned char> bundle,EnrollmentCurrent current,std::shared_ptr<void> retained) noexcept {
    if (std::exchange(used_,true)) return false;
#if defined(PRESSENSE_STANDALONE_DISPOSABLE_VERIFIER_SHA256)
    if (!issuer_tools || !current || !retained || !pipe || !writer || !offer.effective
        || !measured_reader_role(*issuer_tools,verifier,issuer)
        || issuer_tools->corroborate_inherited(issuer,Role::launcher,exact_issuer.session)!=exact_issuer
        || !current(retained.get())) return false;
    auto proof=verifier_.verify_once(local,issuer_tools,verifier,issuer,exact_issuer,grant,bundle,current,retained);
    if (!proof || !proof->still_current() || !current(retained.get())) return false;
    if (offer.effective>proof->effective_cutoff()) return false;
    return disposable_desktop::send_writer_offer_once(std::move(pipe),writer,issuer,exact_issuer,
        launcher,desktop,job,launcher_slot,desktop_slot,*proof,offer,current,retained.get());
#else
    (void)pipe;(void)writer;(void)issuer;(void)exact_issuer;(void)launcher;(void)desktop;(void)job;
    (void)launcher_slot;(void)desktop_slot;(void)offer;(void)local;(void)issuer_tools;(void)verifier;
    (void)grant;(void)bundle;(void)current;(void)retained;
    return false;
#endif
}
}
