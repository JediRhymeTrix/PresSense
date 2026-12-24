#pragma once

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <span>

namespace pressense {

inline constexpr std::size_t gate_count = 9;

struct Sample {
    std::array<std::uint8_t, gate_count> motion{};
    std::array<std::uint8_t, gate_count> still{};
};

class RadarParser {
public:
    // A returned span aliases the internal buffer until the next input byte.
    struct Report {
        Sample sample;
        std::span<const std::uint8_t> wire;
    };

    struct Decode {
        std::optional<Report> engineering;
        bool basic = false;
        bool discarded = false;
    };

    std::optional<Report> push(std::uint8_t byte) {
        return push_decode(byte).engineering;
    }

    // Bridge mode detection uses the complete typed wire frame. The public
    // engineering interface still never emits Basic data or invented gates.
    Decode push_decode(std::uint8_t byte) {
        Decode decoded;
        if (consumed_ != 0) {
            std::move(buffer_.begin() + consumed_, buffer_.begin() + size_, buffer_.begin());
            size_ -= consumed_;
            consumed_ = 0;
        }
        buffer_[size_++] = byte;
        while (size_ != 0) {
            const auto prefix = std::min(size_, head.size());
            if (!std::equal(buffer_.begin(), buffer_.begin() + prefix, head.begin())) {
                decoded.discarded = true;
                discard_first();
                continue;
            }
            if (size_ < 6) {
                break;
            }
            const auto length = static_cast<std::size_t>(buffer_[5]) * 256 + buffer_[4];
            if (length != 13 && length != 33 && length != 35) {
                decoded.discarded = true;
                discard_first();
                continue;
            }
            if (size_ < length + 10) {
                break;
            }
            const auto* payload = buffer_.data() + 6;
            if (length == 13) {
                if (payload[0] == 2 && payload[1] == 0xaa && payload[2] <= 3 &&
                    payload[5] <= 100 && payload[8] <= 100 && payload[11] == 0x55 && payload[12] == 0 &&
                    std::equal(tail.begin(), tail.end(), payload + length)) {
                    consumed_ = length + 10;
                    decoded.basic = true;
                    return decoded;
                }
                decoded.discarded = true;
                discard_first();
                continue;
            }
            Sample sample;
            std::copy_n(payload + 13, gate_count, sample.motion.begin());
            std::copy_n(payload + 22, gate_count, sample.still.begin());
            if (payload[0] != 1 || payload[1] != 0xaa || payload[2] > 3 ||
                payload[11] >= gate_count || payload[12] >= gate_count ||
                payload[length - 2] != 0x55 || payload[length - 1] != 0 ||
                !std::equal(tail.begin(), tail.end(), payload + length) ||
                !valid_energy(sample.motion) || !valid_energy(sample.still)) {
                decoded.discarded = true;
                discard_first();
                continue;
            }
            const auto frame = std::span<const std::uint8_t>(buffer_.data(), length + 10);
            std::fill(sample.motion.begin() + payload[11] + 1, sample.motion.end(), std::uint8_t{0});
            std::fill(sample.still.begin() + payload[12] + 1, sample.still.end(), std::uint8_t{0});
            consumed_ = frame.size();
            decoded.engineering = Report{sample, frame};
            return decoded;
        }
        return decoded;
    }

    void reset() { size_ = consumed_ = 0; }

private:
    static bool valid_energy(const std::array<std::uint8_t, gate_count>& gates) {
        return std::all_of(gates.begin(), gates.end(), [](auto energy) { return energy <= 100; });
    }

    void discard_first() {
        --size_;
        std::move(buffer_.begin() + 1, buffer_.begin() + 1 + size_, buffer_.begin());
    }

    static constexpr std::array<std::uint8_t, 4> head{0xf4, 0xf3, 0xf2, 0xf1};
    static constexpr std::array<std::uint8_t, 4> tail{0xf8, 0xf7, 0xf6, 0xf5};
    std::array<std::uint8_t, 45> buffer_{};
    std::size_t size_ = 0;
    std::size_t consumed_ = 0;
};

} // namespace pressense
