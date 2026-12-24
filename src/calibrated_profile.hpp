#pragma once

#include "calibrated_native.hpp"
#include "calibrated_health.hpp"

#include <string>

namespace pressense::calibrated {

inline constexpr std::array<std::string_view, 5> approval_keys{
    "calibration_v1_approval", "calibration_v1_port", "calibration_v1_board",
    "calibration_v1_firmware", "calibration_v1_timing",
};
using ApprovalFields = std::array<std::optional<std::string>, approval_keys.size()>;
using ModelFieldValues = std::array<std::optional<std::string>, native_model_keys.size()>;

struct ProfileApproval {
    Model model;
    Timing timing;
    std::string port;
    std::string board;
    std::string firmware;
    // Semantic approval shape only; not a signature or proof of a live device.
};

enum class ProfileStatus { absent, incomplete, timing_changed, candidate };
struct ProfileApprovalResult {
    ProfileStatus status = ProfileStatus::absent;
    std::optional<ProfileApproval> candidate;
};

inline bool recognized_calibration_key(std::string_view key) {
    return std::ranges::find(native_model_keys, key) != native_model_keys.end() ||
           std::ranges::find(approval_keys, key) != approval_keys.end();
}

inline ProfileApprovalResult read_profile_approval(const ModelFieldValues& encoded,
                                                   const ApprovalFields& approval,
                                                   Timing timing) {
    NativeModelFields views{};
    for (std::size_t i = 0; i < encoded.size(); ++i)
        if (encoded[i]) views[i] = *encoded[i];
    const auto parsed = parse_native_model(views);
    if (parsed.status == NativeModelStatus::absent &&
        std::none_of(approval.begin(), approval.end(), [](const auto& x) { return bool(x); })) return {};
    if (!parsed.model || !timing.valid() ||
        std::any_of(approval.begin(), approval.end(), [](const auto& x) { return !x || x->empty(); }))
        return {ProfileStatus::incomplete, {}};

    const auto port = std::string_view(*approval[1]);
    const auto token_valid = [](std::string_view text) {
        return text.size() <= 64 && std::all_of(text.begin(), text.end(), [](char c) {
            return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                   c == '.' || c == '_' || c == '+' || c == '-';
        });
    };
    if (*approval[0] != "guided-holdout-v1" || port == "auto" || port.size() > 128 ||
        !std::all_of(port.begin(), port.end(), [](unsigned char c) { return c >= 33 && c <= 126 && c != '#' && c != '='; }) ||
        !token_valid(*approval[2]) || !token_valid(*approval[3])) return {ProfileStatus::incomplete, {}};
    const auto pin = std::to_string(timing.away_ms) + "," + std::to_string(timing.return_ms) + "," +
        std::to_string(timing.stale_ms);
    if (*approval[4] != pin || timing.posture_ms != 250 || timing.return_indication_ms != 1500)
        return {ProfileStatus::timing_changed, {}};
    return {ProfileStatus::candidate, ProfileApproval{*parsed.model, timing, *approval[1], *approval[2], *approval[3]}};
}

class NativeLearnedAttach {
public:
    using Nonce = std::array<char, 8>;

    // Returns true exactly if a diagnostic write was submitted. Status remains
    // diagnostic even after proof. The legacy evaluator remains in control.
    template<class GetNonce, class Write>
    bool attach(const ProfileApprovalResult& profile, std::string_view opened_port,
                std::uint64_t epoch, Time now, GetNonce get_nonce, Write write) {
        if (epoch == 0 || epoch <= last_epoch_) return false;
        last_epoch_ = epoch;
        detach();
        if (profile.status == ProfileStatus::timing_changed) {
            status_ = "timing changed; revalidate the learned profile";
            return false;
        }
        if (!profile.candidate) return false;
        const auto& p = *profile.candidate;
        if (opened_port != p.port || opened_port == "auto") {
            status_ = "selected transport does not match the calibrated route";
            return false;
        }
        const auto nonce = get_nonce();
        if (!nonce || now > UINT64_MAX - RadarHealthProbe::timeout_ms) {
            status_ = "could not prepare a bounded bridge check";
            return false;
        }
        probe_.emplace(HealthRoute{p.port, opened_port, p.board, p.firmware, epoch},
                       std::string_view(nonce->data(), nonce->size()), now);
        if (probe_->status() == HealthProof::unsupported_route) {
            probe_.reset();
            status_ = "bridge identity format is not supported";
            return false;
        }
        const auto request = probe_->take_request(now);
        if (!request || !write(std::span<const char, 14>(*request))) {
            write_failed(epoch);
            return false;
        }
        identity_ = Identity{p.port, p.board, p.firmware};
        deadline_ = now + RadarHealthProbe::timeout_ms;
        status_ = "checking the calibrated bridge";
        return true;
    }

    void observe(std::uint64_t epoch, Time now, std::span<const std::uint8_t> bytes) {
        if (!probe_ || !deadline_ || epoch != last_epoch_) return;
        for (const auto byte : bytes) probe_->observe(epoch, now, byte);
        sync();
    }

    void tick(Time now) {
        if (probe_ && deadline_) {
            probe_->tick(now);
            sync();
        }
    }

    void detach() {
        probe_.reset();
        deadline_.reset();
        identity_.reset();
        status_ = {};
    }

    void write_failed(std::uint64_t epoch) {
        if (epoch != last_epoch_) return;
        detach();
        status_ = "bridge health request could not be sent";
    }

    std::optional<Time> deadline() const { return deadline_; }
    std::optional<std::uint64_t> attested_epoch() const {
        if (!probe_ || probe_->status() != HealthProof::attested) return std::nullopt;
        return last_epoch_;
    }
    std::string_view status() const { return status_; }

    // Only a previously proven still-owned physical transport can support
    // a new logical policy epoch during an intentional pause/resume. This
    // never licenses a different port, expected firmware, or board.
    bool matches_verified_source(const ProfileApprovalResult& next, std::string_view opened,
                                 std::uint64_t transport) const {
        if (attested_epoch() != transport || !identity_ || !next.candidate) return false;
        return identity_->port == opened && identity_->port == next.candidate->port &&
            identity_->board == next.candidate->board && identity_->firmware == next.candidate->firmware;
    }

private:
    struct Identity { std::string port, board, firmware; };
    void sync() {
        switch (probe_->status()) {
        case HealthProof::awaiting_reply: return;
        case HealthProof::awaiting_report:
            status_ = "bridge matched; waiting for a fresh radar report";
            return;
        case HealthProof::radar_waiting:
            status_ = "bridge is waiting for radar data; recheck after radar recovery";
            break;
        case HealthProof::board_mismatch: status_ = "bridge board does not match calibration"; break;
        case HealthProof::firmware_mismatch: status_ = "bridge firmware does not match calibration"; break;
        case HealthProof::attested: status_ = "bridge and radar verified; waiting for safe synchronization"; break;
        case HealthProof::timeout: status_ = "calibrated bridge check timed out"; break;
        case HealthProof::unsupported_route: status_ = "bridge identity format is not supported"; break;
        }
        deadline_.reset();
    }

    std::uint64_t last_epoch_ = 0;
    std::optional<RadarHealthProbe> probe_;
    std::optional<Identity> identity_;
    std::optional<Time> deadline_;
    std::string_view status_;
};

// Windows has two independent epochs: source proof is tied to the live COM
// handle; the policy epoch also changes on intentional same-handle resets.
// Bind and publish the very same policy epoch, never the transport generation.
template<class Bind>
std::optional<std::uint64_t> bind_verified_windows_policy(const NativeLearnedAttach& proof,
    const ProfileApprovalResult& profile, std::string_view port, std::uint64_t transport,
    std::uint64_t policy, bool write_pending, Bind bind) {
    if (!policy || policy == UINT64_MAX || write_pending ||
        !proof.matches_verified_source(profile, port, transport)) return std::nullopt;
    return bind(policy) ? std::optional(policy) : std::nullopt;
}

} // namespace pressense::calibrated
