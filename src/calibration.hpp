#pragma once

#include "presence.hpp"

#include <utility>

namespace pressense {

class Calibration {
public:
    enum class Result { waiting, complete, incomplete };

    static constexpr Millis prep_ms = 5'000;
    static constexpr Millis capture_ms = 20'000;
    static constexpr unsigned min_samples = 50;
    static constexpr unsigned max_samples = 1024;
    static constexpr int max_increase = 8;

    Calibration(Millis now, Config config) : config_(config), begin_(now + prep_ms) {}

    void observe(Millis now, const Sample& sample) {
        if (now < begin_ || result(now) != Result::waiting) return;
        last_ = now;
        if (samples_ == max_samples) return;
        for (std::size_t gate = 0; gate < gate_count; ++gate) {
            ++motion_[gate][sample.motion[gate]];
            ++still_[gate][sample.still[gate]];
        }
        ++samples_;
    }

    Result result(Millis now) const {
        if (now >= deadline()) {
            if (now >= begin_ + capture_ms && last_ &&
                now - *last_ < config_.stale_ms && samples_ >= min_samples) {
                return Result::complete;
            }
            return Result::incomplete;
        }
        return Result::waiting;
    }

    Millis deadline() const {
        return std::min(begin_ + capture_ms, last_.value_or(begin_) + config_.stale_ms);
    }

    std::pair<Thresholds, Thresholds> suggestions() const {
        return {suggest(motion_, config_.motion), suggest(still_, config_.still)};
    }

private:
    using Histogram = std::array<std::array<std::uint16_t, 101>, gate_count>;

    Thresholds suggest(const Histogram& bank, Thresholds thresholds) const {
        const unsigned rank = (samples_ * 95 + 99) / 100;
        for (std::size_t gate = 0; gate < gate_count; ++gate) {
            const int current = thresholds[gate];
            if (current == 0) continue;
            unsigned cumulative = 0;
            for (int energy = 0; energy <= 100; ++energy) {
                cumulative += bank[gate][energy];
                if (cumulative >= rank) {
                    const int desired = energy + config_.hysteresis + 3;
                    thresholds[gate] = std::clamp(desired, current,
                                                  std::min(current + max_increase, 100));
                    break;
                }
            }
        }
        return thresholds;
    }

    Config config_;
    Millis begin_;
    std::optional<Millis> last_;
    unsigned samples_ = 0;
    Histogram motion_{};
    Histogram still_{};
};

} // namespace pressense
