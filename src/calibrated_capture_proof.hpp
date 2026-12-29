#pragma once

#include "calibrated_health.hpp"

namespace pressense::calibrated {

// Shared admission gate for an operator-owned preview or holdout acquisition.
// Scope is one opened handle. This verifies reported metadata and a fresh
// engineering frame, NOT physical identity, authentication, or an OS action.
class OwnedCaptureProof {
public:
    enum class Admission { discard, accept, terminate };
    enum class State { verifying, ready, rejected };
    enum class WriteStatus { pending, complete, failed };

    OwnedCaptureProof(HealthRoute route, std::string_view nonce, std::uint64_t now)
        : epoch_(route.epoch), started_(now), latest_(now), probe_(route, nonce, now),
          state_(probe_.status() == HealthProof::unsupported_route ? State::rejected : State::verifying) {}

    std::optional<RadarHealthProbe::Request> request(std::uint64_t epoch, std::uint64_t now) {
        if (!current(epoch, now) || state_ != State::verifying) return std::nullopt;
        auto packet = probe_.take_request(now);
        started_write_ = started_write_ || packet.has_value();
        return packet;
    }

    void service(std::uint64_t epoch, std::uint64_t now, WriteStatus write) {
        if (!current(epoch, now)) return;
        if (write == WriteStatus::failed || (write == WriteStatus::complete && !started_write_)) {
            state_ = State::rejected;
            return;
        }
        if (state_ != State::verifying) return;
        if (write == WriteStatus::complete) settled_write_ = true;
        refresh();
    }

    Admission receive(std::uint64_t epoch, std::uint64_t now, std::span<const std::uint8_t> bytes) {
        if (state_ == State::rejected) return Admission::terminate;
        if (!current(epoch, now)) {
            return state_ == State::rejected ? Admission::terminate : Admission::discard;
        }
        if (state_ == State::ready) return Admission::accept;
        // Drop the entire proof-completing batch, including any bytes after
        // the engineering report. Consumers start with a clean frame parser.
        for (auto byte : bytes) probe_.observe(epoch, now, byte);
        refresh();
        return state_ == State::rejected ? Admission::terminate : Admission::discard;
    }

    void retire(std::uint64_t epoch) {
        if (epoch == epoch_) state_ = State::rejected; // Connection never re-arms itself.
    }

    State state() const { return state_; }
    BridgeBoard verified_board() const {
        return state_ == State::ready ? probe_.attested_board() : BridgeBoard::unknown;
    }
    bool verified_alpha13() const { return state_ == State::ready && probe_.attested_alpha13(); }
    HealthProof reported_health() const { return probe_.status(); }

    // Negative evidence only, after the nonce request is known written. A
    // pending or failed write must never produce a device-specific diagnosis.
    std::optional<HealthProof> settled_rejection() const {
        if (state_ != State::rejected || !settled_write_) return std::nullopt;
        switch (probe_.status()) {
        case HealthProof::firmware_mismatch:
        case HealthProof::board_mismatch:
        case HealthProof::radar_waiting: return probe_.status();
        default: return std::nullopt;
        }
    }

private:
    bool current(std::uint64_t epoch, std::uint64_t now) {
        if (epoch != epoch_ || now < latest_ || state_ == State::rejected) return false;
        latest_ = now;
        if (state_ == State::verifying && now - started_ >= RadarHealthProbe::timeout_ms) {
            probe_.tick(now);
            state_ = State::rejected; // Includes a proven reply with an incomplete writer.
            return false;
        }
        return true;
    }

    void refresh() {
        switch (probe_.status()) {
        case HealthProof::awaiting_reply:
        case HealthProof::awaiting_report:
            break;
        case HealthProof::attested:
            if (settled_write_) state_ = State::ready;
            break;
        default:
            state_ = State::rejected;
            break;
        }
    }

    std::uint64_t epoch_, started_, latest_;
    RadarHealthProbe probe_;
    State state_;
    bool started_write_{};
    bool settled_write_{};
};
// Setup discards the proof-completing batch and requires two new reports.
class FreshSetupRadar {
public:
    static constexpr std::uint64_t timeout_ms = 1500;

    FreshSetupRadar(std::uint64_t epoch, std::uint64_t proof_at) : epoch_(epoch), proof_at_(proof_at) {}

    void receive(std::uint64_t epoch, std::uint64_t now, std::span<const std::uint8_t> bytes) {
        if (retired_ || epoch != epoch_ || now <= proof_at_ || now - proof_at_ >= timeout_ms) return;
        for (auto byte : bytes) {
            if (reports_ == 2) break;
            if (radar_.push(byte)) ++reports_;
        }
    }

    void retire() { retired_ = true; }
    bool ready() const { return !retired_ && reports_ == 2; }

private:
    const std::uint64_t epoch_, proof_at_;
    RadarParser radar_;
    unsigned reports_ = 0;
    bool retired_ = false;
};

} // namespace pressense::calibrated
