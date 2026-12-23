#pragma once

#include "presence.hpp"

#include <atomic>
#include <charconv>
#include <condition_variable>
#include <functional>
#include <iostream>
#include <memory>
#include <mutex>
#include <thread>
#include <string>

namespace pressense {

enum class Link { lost, attached, hold, resumed };

inline constexpr std::array<std::string_view, 4> link_labels{"lost", "attached", "hold", "resumed"};

// This mailbox stores connection state when the view is inactive. The native
// sensor loop neither formats telemetry nor waits for desktop pipe I/O.
class DesktopBridge {
    struct Reading {
        State state;
        int gate;
        bool display_ok;
        Sample sample;
        std::string_view reason;
        std::string_view transition;
        Millis remaining;
        std::optional<CameraPhase> verifying;
    };
    struct CameraReading {
        CameraPhase phase;
        CameraResult verdict;
        Millis elapsed;
    };
    struct Record {
        std::uint64_t epoch;
        Millis timestamp;
        Link link;
        std::optional<Reading> reading;
        std::optional<CameraReading> camera;
    };

public:
    explicit DesktopBridge(bool enabled) : enabled_(enabled) {}
    bool enabled() const { return enabled_; }
    bool stopping() const { return stop_requested_.load(std::memory_order_acquire); }

    void on_stop(std::function<void()> callback) {
        const std::lock_guard lock(mutex_);
        stop_handler_ = std::move(callback);
        if (stopping() && stop_handler_) stop_handler_();
    }

    void request_stop() {
        const std::lock_guard lock(mutex_);
        if (stop_requested_.exchange(true, std::memory_order_acq_rel)) return;
        ready_.notify_all();
        if (stop_handler_) stop_handler_();
    }

    void on_control(std::function<void(char)> callback) {
        const std::lock_guard lock(mutex_);
        control_handler_ = std::move(callback);
        if (manual_ && control_handler_) control_handler_(*manual_);
        if (controls_changed_ && control_handler_) control_handler_('C');
    }

    void control(char command) {
        const std::lock_guard lock(mutex_);
        if (command != 'C') manual_ = command;
        else controls_changed_ = true;
        if (control_handler_) control_handler_(command);
    }

    void subscribe(std::uint64_t epoch) {
        const std::lock_guard lock(mutex_);
        epoch_.store(epoch, std::memory_order_release);
        status_.reset();
        reading_.reset();
        camera_.reset();
        last_.reset();
        if (epoch) {
            status_ = Record{epoch, timestamp_, link_, std::nullopt, std::nullopt};
            ready_.notify_one();
        }
    }

    void event(Millis time, Link event) {
        if (!enabled_) return;
        const std::lock_guard lock(mutex_);
        link_ = event;
        timestamp_ = time;
        const auto epoch = epoch_.load(std::memory_order_relaxed);
        if (!epoch) return;
        status_ = Record{epoch, time, event, std::nullopt, std::nullopt};
        reading_.reset();
        camera_.reset();
        last_.reset();
        ready_.notify_one();
    }

    void frame(Millis time, const auto& agent, const Sample& sample) {
        const auto epoch = epoch_.load(std::memory_order_acquire);
        if (!epoch || agent.paused()) return;
        const std::lock_guard lock(mutex_);
        if (epoch != epoch_.load(std::memory_order_relaxed) || (last_ && time - *last_ < 125)) return;
        const auto& presence = agent.presence();
        std::optional<CameraPhase> verifying;
        if constexpr (requires { agent.capturing_phase(); }) verifying = agent.capturing_phase();
        auto reason = name(presence.reason());
        if (reason == "source present") reason = "source-present";
        reading_ = Record{epoch, time, link_, Reading{
            presence.state(), presence.gate().value_or(-1), agent.display_ok(), sample,
            reason, presence.pending_transition(), presence.transition_remaining(time), verifying}, std::nullopt};
        last_ = time;
        ready_.notify_one();
    }

    void camera(Millis time, CameraPhase phase, CameraResult verdict, Millis elapsed) {
        const auto epoch = epoch_.load(std::memory_order_acquire);
        if (!epoch) return;
        const std::lock_guard lock(mutex_);
        if (epoch != epoch_.load(std::memory_order_relaxed)) return;
        camera_ = Record{epoch, time, link_, std::nullopt, CameraReading{phase, verdict, elapsed}};
        ready_.notify_one();
    }

    void drain(std::ostream& out) {
        while (const auto record = next(false)) write(out, *record);
    }

    void stream(std::ostream& out) {
        while (out && !stopping()) {
            if (const auto record = next(true)) write(out, *record);
        }
        request_stop();
    }

private:
    std::optional<Record> next(bool wait) {
        std::unique_lock lock(mutex_);
        if (wait) ready_.wait(lock, [&] { return stopping() || status_ || camera_ || reading_; });
        auto& slot = status_ ? status_ : camera_ ? camera_ : reading_;
        auto record = slot;
        slot.reset();
        return record;
    }

    void write(std::ostream& out, const Record& record) const {
        if (record.epoch != epoch_.load(std::memory_order_acquire)) return;
        // Format one mailbox record at a time. Keep frame and detail in the
        // same flush without paying formatted stream overhead for each gate.
        std::string line;
        line.reserve(192);
        auto number = [&](auto value) {
            char digits[32]; // All wire integers fit in 20 decimal characters.
            auto result = std::to_chars(digits, digits + sizeof digits, value);
            line.append(digits, result.ptr);
        };
        auto prefix = [&] {
            line += "PS2 ";
            number(record.epoch);
            line += ' ';
            number(record.timestamp);
            line += ' ';
        };
        prefix();
        if (const auto& value = record.reading) {
            line += "frame ";
            line += name(value->state);
            line += ' ';
            number(value->gate);
            line += value->display_ok ? " 1" : " 0";
            for (auto energy : value->sample.motion) { line += ' '; number(int(energy)); }
            for (auto energy : value->sample.still) { line += ' '; number(int(energy)); }
            line += '\n';
            prefix();
            line += "detail ";
            line += value->reason;
            line += ' ';
            line += value->transition;
            line += ' ';
            number(value->remaining);
            line += ' ';
            line += value->verifying ? name(*value->verifying) : "none";
        } else if (const auto& camera = record.camera) {
            line += "camera ";
            line += name(camera->phase);
            line += ' ';
            line += name(camera->verdict);
            line += ' ';
            number(camera->elapsed);
        } else {
            line += link_labels[static_cast<std::size_t>(record.link)];
        }
        line += '\n';
        out << line << std::flush;
    }

    const bool enabled_;
    std::atomic<std::uint64_t> epoch_{0};
    std::atomic<bool> stop_requested_{false};
    std::function<void()> stop_handler_;
    std::function<void(char)> control_handler_;
    std::optional<char> manual_;
    bool controls_changed_ = false;
    std::mutex mutex_;
    std::condition_variable ready_;
    Link link_ = Link::lost;
    Millis timestamp_ = 0;
    std::optional<Millis> last_;
    std::optional<Record> status_;
    std::optional<Record> reading_;
    std::optional<Record> camera_;
};

inline void start_desktop_io(std::shared_ptr<DesktopBridge> bridge) {
    std::cin.tie(nullptr);
    std::thread([bridge] { bridge->stream(std::cout); }).detach();
    std::thread([bridge] {
        std::array<char, 32> line{};
        std::size_t length = 0;
        for (char byte; std::cin.get(byte);) {
            if (byte != '\n') {
                if (length < line.size()) line[length++] = byte;
                continue;
            }
            if (length == 1 && line[0] == 'U') bridge->subscribe(0);
            if (length == 1 && (line[0] == 'P' || line[0] == 'R' || line[0] == 'C')) bridge->control(line[0]);
            if (length > 2 && length < line.size() && line[0] == 'S' && line[1] == ' ') {
                std::uint64_t epoch = 0;
                const auto end = line.data() + length;
                const auto parsed = std::from_chars(line.data() + 2, end, epoch);
                if (parsed.ec == std::errc{} && parsed.ptr == end && epoch) bridge->subscribe(epoch);
            }
            length = 0;
        }
        bridge->subscribe(0);
        // Give the platform loop a chance to wake displays it put to sleep before exit.
        bridge->request_stop();
    }).detach();
}

} // namespace pressense
