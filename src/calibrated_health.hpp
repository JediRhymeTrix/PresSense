#pragma once

#include "radar.hpp"
#include <string_view>

namespace pressense::calibrated {

// A diagnostic proof over a caller's already-open verified USB transport.
// This class has no I/O. It neither reopens a port nor changes control lines.
enum class HealthProof {
    unsupported_route, awaiting_reply, radar_waiting, board_mismatch,
    firmware_mismatch, awaiting_report, attested, timeout,
};

enum class BridgeBoard : std::uint32_t { unknown = 0, esp32c3 = 1, esp32s3 = 2 };
enum class BoardRule { require_expected, observe_supported_setup_board };

struct HealthRoute {
    std::string_view configured_port;
    std::string_view opened_port;
    std::string_view board;
    std::string_view firmware;
    std::uint64_t epoch;
    BoardRule board_rule = BoardRule::require_expected;
    bool setup_legacy_s3_alpha13 = false;
};

class RadarHealthProbe {
public:
    static constexpr std::uint64_t timeout_ms = 1500;
    using Request = std::array<char, 14>;

    static bool supports_route(const HealthRoute& route) {
        return route.epoch != 0 && route.configured_port == route.opened_port &&
            port_valid(route.opened_port) &&
            (route.board == "esp32s3" || route.board == "esp32c3" ||
             (route.board.empty() && route.board_rule == BoardRule::observe_supported_setup_board)) &&
            version_valid(route.firmware);
    }

    RadarHealthProbe(HealthRoute route, std::string_view nonce, std::uint64_t now)
        : epoch_(route.epoch), started_(now), watermark_(now),
          setup_legacy_s3_alpha13_(route.setup_legacy_s3_alpha13 && route.firmware == "0.2.0-alpha.18") {
        if (!supports_route(route) || nonce.size() != nonce_.size() ||
            !std::all_of(nonce.begin(), nonce.end(), [](char c) {
                return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f');
            })) return;
        std::copy(nonce.begin(), nonce.end(), nonce_.begin());
        expected_board_ = board_family(route.board);
        std::copy(route.firmware.begin(), route.firmware.end(), version_.begin());
        expected_version_size_ = route.firmware.size();
        proof_ = HealthProof::awaiting_reply;
    }

    // The host must ensure a fresh unpredictable nonce per attempt. Once this
    // is taken, failure to send it is a proof timeout, never a fallback match.
    std::optional<Request> take_request(std::uint64_t now) {
        tick(now);
        if (requested_ || now < watermark_ || proof_ != HealthProof::awaiting_reply) return std::nullopt;
        requested_ = true;
        Request result{'P', 'S', 'H', '?', ' '};
        std::copy(nonce_.begin(), nonce_.end(), result.begin() + 5);
        result.back() = '\n';
        return result;
    }

    HealthProof status() const { return proof_; }
    bool attested_alpha13() const { return proof_ == HealthProof::attested && reported_alpha13_; }
    BridgeBoard attested_board() const {
        return proof_ == HealthProof::attested ? reported_board_ : BridgeBoard::unknown;
    }

    void tick(std::uint64_t now) {
        if (now < watermark_) return;
        watermark_ = now;
        if ((proof_ == HealthProof::awaiting_reply || proof_ == HealthProof::awaiting_report) &&
            now - started_ >= timeout_ms) proof_ = HealthProof::timeout;
    }

    // Observe exact stream order. Old epochs and backwards times do not mutate
    // this proof. Caller separately keeps the legacy radar parser in service.
    void observe(std::uint64_t epoch, std::uint64_t now, std::uint8_t byte) {
        if (epoch != epoch_ || now < watermark_) return;
        tick(now);
        if (!requested_) return;
        if (proof_ == HealthProof::awaiting_report) {
            if (radar_.push(byte)) proof_ = HealthProof::attested;
            return;
        }
        if (proof_ != HealthProof::awaiting_reply || in_unsupported_envelope_) return;
        // Never search for a reply within the declared body of a radar frame.
        // On unknown lengths leave this proof unavailable; legacy parsing is independent.
        if (binary_byte(byte)) {
            used_ = 0;
            line_start_ = skip_ == 0 && header_ == 0;
            return;
        }
        if (byte == '\n') {
            if (used_ != 0) read_reply(std::string_view(line_.data(), used_));
            used_ = 0;
            line_start_ = true;
            return;
        }
        if (line_start_) {
            line_start_ = false;
            if (byte == 'P') line_[used_++] = 'P';
        } else if (used_) {
            if (byte < 32 || byte > 126 || used_ == line_.size()) used_ = 0;
            else line_[used_++] = static_cast<char>(byte);
        }
    }

private:
    static BridgeBoard board_family(std::string_view board) {
        if (board == "esp32c3") return BridgeBoard::esp32c3;
        if (board == "esp32s3") return BridgeBoard::esp32s3;
        return BridgeBoard::unknown;
    }

    static bool port_valid(std::string_view text) {
        return !text.empty() && text != "auto" && text.size() <= 128 &&
            std::all_of(text.begin(), text.end(), [](unsigned char c) { return c >= 33 && c <= 126; });
    }

    static bool version_valid(std::string_view text) {
        return !text.empty() && text.size() <= 31 && std::all_of(text.begin(), text.end(), [](char c) {
            return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') ||
                   (c >= 'A' && c <= 'Z') || c == '.' || c == '+' || c == '-';
        });
    }

    bool binary_byte(std::uint8_t byte) {
        constexpr std::array<std::uint8_t, 4> prefix{0xf4, 0xf3, 0xf2, 0xf1};
        if (skip_ != 0) { --skip_; return true; }
        if (header_ == 4) {
            size_ = byte;
            ++header_;
            return true;
        }
        if (header_ == 5) {
            size_ += static_cast<unsigned>(byte) * 256;
            header_ = 0;
            if (size_ != 13 && size_ != 33 && size_ != 35) in_unsupported_envelope_ = true;
            else skip_ = size_ + 4; // body plus trailer
            return true;
        }
        if (byte == prefix[header_]) { ++header_; return true; }
        if (header_ != 0) {
            header_ = byte == prefix.front() ? 1 : 0;
            line_start_ = false;
            return true;
        }
        return false;
    }

    void read_reply(std::string_view line) {
        if (!line.starts_with("PSH1 ") || line.size() <= 14 ||
            line.substr(5, nonce_.size()) != std::string_view(nonce_.data(), nonce_.size()) ||
            line[13] != ' ') return;
        const auto tail = line.substr(14);
        const auto board_end = tail.find(' ');
        if (board_end == std::string_view::npos) return;
        const auto board = tail.substr(0, board_end);
        const auto version_and_mode = tail.substr(board_end + 1);
        const auto version_end = version_and_mode.find(' ');
        if (version_end == std::string_view::npos) return;
        const auto version = version_and_mode.substr(0, version_end);
        const auto mode = version_and_mode.substr(version_end + 1);
        const auto family = board_family(board);
        if (family == BridgeBoard::unknown || !version_valid(version) ||
            (mode != "ready" && mode != "waiting")) return;
        const bool compatible_alpha13 = setup_legacy_s3_alpha13_ && family == BridgeBoard::esp32s3 &&
            version == "0.2.0-alpha.13";
        if (expected_board_ != BridgeBoard::unknown && family != expected_board_) proof_ = HealthProof::board_mismatch;
        else if (version != std::string_view(version_.data(), expected_version_size_) && !compatible_alpha13)
            proof_ = HealthProof::firmware_mismatch;
        else if (mode == "waiting") proof_ = HealthProof::radar_waiting;
        else {
            reported_board_ = family;
            reported_alpha13_ = compatible_alpha13;
            radar_.reset();
            proof_ = HealthProof::awaiting_report;
        }
    }

    const std::uint64_t epoch_;
    const std::uint64_t started_;
    std::uint64_t watermark_;
    bool setup_legacy_s3_alpha13_ = false, reported_alpha13_ = false;
    HealthProof proof_ = HealthProof::unsupported_route;
    std::array<char, 8> nonce_{};
    BridgeBoard expected_board_{};
    BridgeBoard reported_board_{};
    std::array<char, 31> version_{};
    std::size_t expected_version_size_ = 0;
    std::array<char, 80> line_{};
    std::size_t used_ = 0;
    unsigned header_ = 0;
    unsigned size_ = 0;
    unsigned skip_ = 0;
    bool requested_ = false;
    bool line_start_ = true;
    bool in_unsupported_envelope_ = false;
    RadarParser radar_;
};

} // namespace pressense::calibrated
