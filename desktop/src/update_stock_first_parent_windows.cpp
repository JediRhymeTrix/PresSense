#include "update_stock_first_parent_windows.hpp"
#include "update_native_first_issuer_pins.hpp"
#include "update_standard_interactive_windows.hpp"
#if defined(PRESSENSE_PRIVATE_STOCK_ORIGIN)
#include "update_stock_first_origin_windows.hpp"
#elif defined(PRESSENSE_STOCK_FIRST_VERIFIER_SHA256)
#error "A pinned stock FIRST parent requires the dedicated protected stock origin"
#endif
#include <atomic>
#include <cstring>
#include <utility>

namespace pressense::bootstrap {
namespace {
#ifdef PRESSENSE_STOCK_FIRST_VERIFIER_SHA256
constexpr std::string_view verifier_pin=PRESSENSE_STOCK_FIRST_VERIFIER_SHA256;
static_assert(first_issuer_pins::canonical_pin(verifier_pin));
#else
constexpr std::string_view verifier_pin;
#endif

bool distinct_roots(const HeldInstallation& issuer,const HeldInstallation& target) noexcept {
    FILE_ID_INFO a{},b{};
    return GetFileInformationByHandleEx(issuer.held_directory(),FileIdInfo,&a,sizeof(a))&&
        GetFileInformationByHandleEx(target.held_directory(),FileIdInfo,&b,sizeof(b))&&
        (a.VolumeSerialNumber!=b.VolumeSerialNumber||
        std::memcmp(a.FileId.Identifier,b.FileId.Identifier,sizeof(a.FileId.Identifier))!=0);
}

class ParentIssuerTrust final : public InitialIssuerTrust {
public:
    ParentIssuerTrust(const HeldInstallation& tools,const ChildIdentity& issuer,HANDLE pinned,
        const VerifiedIssuerProfile& expected,ExactSupervisedAlphaReader& verifier) noexcept
        :tools_(tools),issuer_(issuer),pinned_(pinned),expected_(expected),verifier_(verifier){}
    std::int64_t authenticate(HANDLE actual,const HeldInstallation& target,
        const FirstInstallSubject& subject,std::uint64_t cutoff) noexcept override {
        if(std::exchange(attempted_,true)||expected_.subject!=subject||
            target.pinned_inventory()!=subject.inventory||!target.unchanged()||
            tools_.corroborate_inherited(actual,Role::launcher,issuer_.session)!=issuer_||
            !tools_.unchanged()||GetTickCount64()>=cutoff)return 0;
        const auto proof=verifier_.verify(actual,pinned_,expected_.consent_nonce,cutoff);
        if(!proof||proof->subject!=expected_.subject||proof->issuer_workflow!=expected_.issuer_workflow||
            proof->statement_digest!=expected_.statement_digest||proof->core_inventory_digest!=expected_.core_inventory_digest||
            proof->consent_nonce!=expected_.consent_nonce||proof->signed_at<=0||
            proof->expires_at<=proof->signed_at||GetTickCount64()>=cutoff||
            !tools_.unchanged()||!target.unchanged()||
            tools_.corroborate_inherited(actual,Role::launcher,issuer_.session)!=issuer_)return 0;
        return proof->expires_at; // Factory rechecks UTC freshness and exact live process.
    }
private:
    const HeldInstallation& tools_;
    ChildIdentity issuer_{};
    HANDLE pinned_{};
    const VerifiedIssuerProfile& expected_;
    ExactSupervisedAlphaReader& verifier_;
    bool attempted_{};
};
}

std::unique_ptr<StockFirstParent> StockFirstParent::launch_once(StockFirstParentOriginal&& value,
        std::shared_ptr<FirstAcknowledgmentCustodian> custodian) noexcept {
    static std::atomic_flag attempted;
    if(attempted.test_and_set()||!first_issuer_pins::canonical_pin(verifier_pin)||
        !standard_interactive_token())return {};
    try{
        auto input=std::move(value);
        const auto& expected=input.expected;
        const auto& subject=expected.subject;
        const auto cutoff=subject.release.original_cutoff;
        const auto live=[&]() noexcept {
            return cutoff&&input.current&&input.original&&GetTickCount64()<cutoff&&
                input.current(input.original.get())&&GetTickCount64()<cutoff;
        };
        DWORD session{};
        const auto self=GetCurrentProcess();
        const auto& directory=input.issuer_tools.bound_directory();
        const auto target_dir=input.target.bound_directory();
        if(!live()||!ProcessIdToSessionId(GetCurrentProcessId(),&session)||!session||
            !input.issuer_tools.unchanged()||!input.target.unchanged()||
            directory.size()<3||directory==target_dir||!distinct_roots(input.issuer_tools,input.target)||
            subject.inventory!=input.target.pinned_inventory()||
            subject.inventory==input.issuer_tools.pinned_inventory()||
            expected.statement_digest==Digest{}||expected.consent_nonce==Digest{}||
            expected.issuer_workflow==std::array<unsigned char,20>{}||
            expected.core_inventory_digest!=subject.release.catalog||
            input.reviewed_response_prefix.empty()||input.reviewed_response_prefix.size()>4096)return {};
        const auto issuer=input.issuer_tools.corroborate_inherited(self,Role::launcher,session);
        if(!issuer||issuer->pid!=GetCurrentProcessId())return {};
        const auto path=directory+L"\\pressense-update-verifier.exe";
        Handle pinned{CreateFileW(path.c_str(),GENERIC_READ,FILE_SHARE_READ,nullptr,OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,nullptr)};
        if(!pinned)return {};
        const auto digest=HeldInstallation::digest_held_regular(pinned.value);
        if(!digest||!first_issuer_pins::exact_pin(verifier_pin,*digest)||!live())return {};
        auto retained=input.original;
        auto current=input.current;
        std::optional<FirstRole4ArchiveBinding> archive;
#if defined(PRESSENSE_PRIVATE_STOCK_ORIGIN)
        auto origin=StockFirstOrigin::open_once();
        if(!origin||!origin->confirms(self,input.issuer_tools,pinned.value,expected,input.current,input.original))return {};
        archive=origin->confirmed_archive();
        if(!archive)return {};
        retained=std::make_shared<StockFirstOrigin>(std::move(*origin));
        current=[](void* branch) noexcept {return static_cast<StockFirstOrigin*>(branch)->current();};
#endif
        Handle image;
        if(!DuplicateHandle(self,pinned.value,self,&image.value,0,FALSE,DUPLICATE_SAME_ACCESS))return {};
        auto run=AlphaVerifierRun::park(path.c_str(),directory.c_str(),directory[0],
            input.issuer_tools.image(Role::launcher),pinned.value,current,retained.get());
        if(!run||!run->submit_initial_once(input.bounded_verifier_request,cutoff,
            current,retained.get())||!live()||!current(retained.get()))return {};
        CanonicalAlphaDecoder decoder(std::move(input.reviewed_response_prefix),expected,cutoff,std::move(archive));
        ExactSupervisedAlphaReader verifier(std::move(image),*issuer,std::move(*run),decoder);
        ParentIssuerTrust trust(input.issuer_tools,*issuer,pinned.value,expected,verifier);
        InitialIssuerFactory factory(trust);
        auto authority=factory.authorize_once(self,std::move(input.target),subject,current,retained.get());
        if(!authority||!live()||!current(retained.get()))return {};
        auto session_owner=std::unique_ptr<StockFirstParent>(new StockFirstParent(retained,current,
            std::move(input.issuer_tools),std::move(pinned),std::move(custodian)));
        if(!session_owner->host_.launch_authenticated(std::move(*authority),subject,current,retained.get(),
            session_owner->acknowledgment_.get()))return {};
        return session_owner;
    }catch(...){return {};}
}
}
