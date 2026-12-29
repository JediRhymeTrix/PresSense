#pragma once
#include "update_desktop_owner_abi_windows.hpp"
namespace pressense::bootstrap {
struct RuntimeBrokerScope {
    Digest challenge;
    EnrollmentScope enrolled;
};
enum class RuntimeReceiptKind : std::uint8_t { active=1, check=2, submit=3, quit=4, submit_review=5 };
struct RuntimeReceiptRequest {
    RuntimeReceiptKind purpose;
    std::uint8_t channel;
    std::uint64_t consent, deadline;
};
struct NativeSubmitReview final {
    std::uint64_t repository, release, artifact_size, session_epoch, enrolled_generation, profile_revision,
        focus_epoch, consent, action_cutoff, review_cutoff;
    Digest nonce, artifact;
    std::array<unsigned char,20> source;
    std::array<unsigned char,128> asset;
    std::uint8_t channel;
    std::array<unsigned char,3> reserved;
    bool operator==(const NativeSubmitReview&) const noexcept = default;
};
static_assert(sizeof(NativeSubmitReview)==296);
static_assert(offsetof(NativeSubmitReview,nonce)==80);
struct NativeSubmitReviewProof final {
    NativeActiveSessionView active;
    NativeSubmitReview review;
};
static_assert(sizeof(NativeSubmitReviewProof)==472);

class RuntimeBrokerOriginal {
public:
    virtual ~RuntimeBrokerOriginal()=default;
    virtual bool current(const RuntimeBrokerScope&,const ChildIdentity& launcher,const ChildIdentity& desktop) noexcept=0;
    // Existing owner-supplied authenticated wake route only. A false result
    // poisons the exchange after send; the client never retries it.
    virtual bool wake_peer(const RuntimeBrokerScope&,const ChildIdentity&,const ChildIdentity&) noexcept {return false;}
    virtual std::optional<NativeActiveSessionView> read_existing(const RuntimeBrokerScope&,const RuntimeReceiptRequest&) noexcept=0;
    // Returns independent already-authorized exact approved local review +
    // release and runtime route scope, not data echoed from the request.
    virtual std::optional<NativeSubmitReviewProof> take_original_submit_review(
        const RuntimeBrokerScope&,const NativeSubmitReview&) noexcept { return {}; }
};
class RuntimeBrokerPipe final {
public:
    RuntimeBrokerPipe(RuntimeBrokerPipe&&) noexcept=default;
    RuntimeBrokerPipe(const RuntimeBrokerPipe&)=delete;
    static std::optional<RuntimeBrokerPipe> attach(Handle exact_pipe,Handle exact_peer,
        HeldInstallation local_image,HeldInstallation peer_image,
        ChildIdentity launcher,ChildIdentity desktop,bool server,RuntimeBrokerScope,
        std::uint64_t original_startup_cutoff,std::shared_ptr<RuntimeBrokerOriginal>) noexcept;
    // Open in the actual measured connector process; never inherit a
    // preconnected client or accept a literal name from argv/environment.
    static std::optional<RuntimeBrokerPipe> open_local(Handle exact_peer,HeldInstallation local_image,
        HeldInstallation peer_image,ChildIdentity launcher,ChildIdentity desktop,bool server,
        RuntimeBrokerScope,std::uint64_t original_startup_cutoff,std::shared_ptr<RuntimeBrokerOriginal>,
        HANDLE cancel=nullptr) noexcept;
    std::optional<NativeActiveSessionView> read_once(const RuntimeReceiptRequest&,std::uint64_t cutoff) noexcept;
    bool serve_once(std::uint64_t cutoff) noexcept;
    std::optional<NativeSubmitReviewProof> read_submit_review_once(const NativeSubmitReview&,std::uint64_t cutoff) noexcept;
    bool matches_peers(const ChildIdentity& launcher,const ChildIdentity& desktop) const noexcept {
        return !server_&&launcher==launcher_&&desktop==desktop_;
    }
private:
    RuntimeBrokerPipe(Handle,Handle,HeldInstallation,HeldInstallation,
        ChildIdentity,ChildIdentity,bool,RuntimeBrokerScope,std::shared_ptr<RuntimeBrokerOriginal>) noexcept;
    bool current(std::uint64_t cutoff,bool startup=false) noexcept;
    Handle pipe_,peer_;
    HeldInstallation local_image_,peer_image_;
    ChildIdentity launcher_,desktop_;
    bool server_,poisoned_{},review_attempted_{};
    RuntimeBrokerScope scope_;
    std::shared_ptr<RuntimeBrokerOriginal> original_;
    std::uint64_t completed_{};
};

// Active-reader implementation for the already measured native supplier.
// The original provider still owns pending startup and external companions;
// the active observation must come from the authenticated broker transport.
class RuntimeBrokerWorker final {
public:
    explicit RuntimeBrokerWorker(RuntimeBrokerPipe&& pipe) noexcept : pipe_(std::move(pipe)) {}
    bool matches_peers(const ChildIdentity& launcher,const ChildIdentity& desktop) const noexcept {
        return pipe_.matches_peers(launcher,desktop);
    }
    std::optional<NativeActiveSessionView> read(const RuntimeReceiptRequest&,std::uint64_t cutoff) noexcept;
    std::optional<NativeSubmitReviewProof> read_submit_review(const NativeSubmitReview&,std::uint64_t cutoff) noexcept;
private:
    RuntimeBrokerPipe pipe_;
    SRWLOCK guard_=SRWLOCK_INIT;
};

class RuntimeBrokerActiveReader final : public DesktopActiveSessionAuthority {
public:
    RuntimeBrokerActiveReader(std::shared_ptr<RuntimeBrokerWorker> endpoint,
        std::unique_ptr<DesktopActiveSessionAuthority> pending) noexcept
        : endpoint_(std::move(endpoint)), pending_(std::move(pending)) {}
    bool matches_pending(const ChildIdentity&,const ChildIdentity&,
        const DesktopOwnerView&) noexcept override;
    std::optional<DesktopRuntimeCompanionSources> held_companions(
        const ChildIdentity&,const ChildIdentity&,const DesktopOwnerView&) noexcept override;
    bool read_acknowledged_active(const ChildIdentity&,const ChildIdentity&,
        const DesktopOwnerView&,NativeActiveSessionView&) noexcept override;
    std::shared_ptr<RuntimeBrokerWorker> take_worker(
        const ChildIdentity&,const ChildIdentity&,const DesktopOwnerView&) noexcept override;
private:
    std::shared_ptr<RuntimeBrokerWorker> endpoint_;
    std::unique_ptr<DesktopActiveSessionAuthority> pending_;
};
}
extern "C" bool ps_update_runtime_broker_read(void*,std::uint8_t kind,std::uint8_t channel,
    std::uint64_t consent,std::uint64_t action_deadline,std::uint64_t io_deadline,
    pressense::bootstrap::NativeActiveSessionView*) noexcept;
extern "C" void ps_update_runtime_broker_release(void*) noexcept;
extern "C" bool ps_update_runtime_broker_submit_review(void*,const pressense::bootstrap::NativeSubmitReview*,
    std::uint64_t io_cutoff,pressense::bootstrap::NativeSubmitReviewProof*) noexcept;
