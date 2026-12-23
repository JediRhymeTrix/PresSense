#pragma once

#include "radar.hpp"

#include <chrono>
#include <deque>
#include <iostream>
#include <memory>
#include <mutex>
#include <stdexcept>
#include <string>
#include <string_view>
#include <utility>
#include <thread>

namespace pressense {

inline bool recording_label(std::string_view label) {
    return label == "sit" || label == "lean" || label == "away" ||
           label == "depart" || label == "approach" || label == "blip" || label == "return";
}

class Recording {
public:
    explicit Recording(std::ostream& out) : out_(out) {
        out_ << "# PresSense continuous holdout 1\n0 disconnect\n";
    }

    void link(std::uint64_t time, bool connected) {
        if (connected == connected_ || full()) return;
        connected_ = connected;
        parser_.reset();
        out_ << time << (connected ? " connect\n" : " disconnect\n");
        ++records_;
    }

    void ingest(std::uint64_t time, std::span<const std::uint8_t> bytes) {
        if (!connected_) return;
        constexpr std::string_view hex = "0123456789abcdef";
        for (auto byte : bytes) {
            if (full()) return;
            if (const auto report = parser_.push(byte)) {
                out_ << time << ' ';
                for (auto wire : report->wire) {
                    out_.put(hex[wire >> 4]);
                    out_.put(hex[wire & 15]);
                }
                out_.put('\n');
                ++records_;
                ++frames_;
            }
        }
    }

    bool label(std::uint64_t time, std::string_view phase) {
        if (!recording_label(phase) || (last_label_ && time <= *last_label_) || full()) return false;
        out_ << "# label " << time << ' ' << phase << '\n';
        last_label_ = time;
        ++records_;
        return true;
    }

    void finish(std::uint64_t time) {
        if (!frames_) throw std::runtime_error("No valid engineering reports captured.");
        out_ << time << " tick\n# end " << time << '\n' << std::flush;
        if (!out_) throw std::runtime_error("Could not finish recording output.");
    }

    bool full() const { return records_ >= 50'000 || !out_; }

private:
    std::ostream& out_;
    RadarParser parser_;
    std::optional<std::uint64_t> last_label_;
    unsigned records_ = 0;
    unsigned frames_ = 0;
    bool connected_ = false;
};

class RecordingRun {
public:
    explicit RecordingRun(std::ostream& out) : recording(out), state_(std::make_shared<State>()) {
        recording.label(0, "sit");
        std::cin.tie(nullptr);
        auto state = state_;
        std::thread([state] {
            std::array<char, 16> buffer{};
            std::size_t used = 0;
            bool overflow = false;
            for (char byte; std::cin.get(byte);) {
                if (byte != '\n') {
                    if (used < buffer.size()) buffer[used++] = byte;
                    else overflow = true;
                    continue;
                }
                if (used && buffer[used - 1] == '\r') --used;
                const std::string_view command(buffer.data(), used);
                const std::lock_guard lock(state->mutex);
                if (!overflow && command == "stop") break;
                if (!overflow && recording_label(command) && state->labels.size() < 64) {
                    state->labels.emplace_back(elapsed(state->begin), command);
                } else {
                    std::cerr << "Enter sit, lean, away, blip, return, or stop.\n";
                }
                used = 0;
                overflow = false;
            }
            const std::lock_guard lock(state->mutex);
            state->stop = elapsed(state->begin);
        }).detach();
    }

    std::uint64_t now() const { return elapsed(state_->begin); }

    bool running() {
        const std::lock_guard lock(state_->mutex);
        for (const auto& [stamp, label] : state_->labels) {
            if (!recording.label(stamp, label))
                std::cerr << "Label skipped. Enter it again after the previous label.\n";
        }
        state_->labels.clear();
        return !state_->stop && !recording.full() && now() < 30 * 60 * 1000;
    }

    Recording recording;

private:
    using Clock = std::chrono::steady_clock;
    static std::uint64_t elapsed(Clock::time_point begin) {
        return static_cast<std::uint64_t>(std::chrono::duration_cast<std::chrono::milliseconds>(
            Clock::now() - begin).count());
    }

    struct State {
        const Clock::time_point begin = Clock::now();
        std::mutex mutex;
        std::optional<std::uint64_t> stop;
        std::deque<std::pair<std::uint64_t, std::string>> labels;
    };
    std::shared_ptr<State> state_;
};

} // namespace pressense

#if defined(_WIN32) || defined(__APPLE__) || defined(__linux__)
int record_serial(const char* port);
#endif
