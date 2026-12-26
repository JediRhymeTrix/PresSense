#pragma once

#include "presence.hpp"

#include <atomic>
#include <charconv>
#include <condition_variable>
#include <deque>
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
        std::string_view calibration_mode;
        std::string_view calibration_pose;
        std::string_view calibration_pending;
        Millis calibration_remaining = 0;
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
        std::optional<std::array<Millis, 6>> alert = std::nullopt;
        bool alert_stop = false;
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

    void clear_alerts(Millis time) {
        const auto generation = alert_generation_.load();
        if (generation & 1) alert(generation, time, {});
    }
    void enable_alerts() {
        const std::lock_guard lock(mutex_);
        if (!(alert_generation_.load() & 1)) ++alert_generation_;
    }
    void disable_alerts() {
        const std::lock_guard lock(mutex_);
        if (!(alert_generation_.load() & 1)) return;
        ++alert_generation_;
        alert_.clear();
        ++alert_stops_;
        ready_.notify_one();
    }

    void alert(std::uint64_t generation, Millis time, std::array<Millis, 6> plan) {
        const std::lock_guard lock(mutex_);
        if (generation != alert_generation_.load()) return;
        // Coalesce heartbeats, but keep different events in order. A hold
        // invalidates even alerts the pipe writer has not yet collected.
        if (!plan[0] || alert_.size() >= 32) alert_.clear();
        if (!alert_.empty() && alert_.back().alert == plan) alert_.back().timestamp = time;
        else alert_.push_back(Record{0, time, link_, {}, {}, plan});
        ready_.notify_one();
    }

    void event(Millis time, Link event) {
        const auto generation = alert_generation_.load();
        if ((generation & 1) && event != Link::attached)
            alert(generation, time, {event == Link::lost ? 4u : 0u});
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

    bool frame(Millis time, const auto& agent, const Sample& sample, bool live_calibration = false) {
        if constexpr (requires { agent.notification_plan(time); }) {
            const auto generation = alert_generation_.load();
            if (generation & 1) alert(generation, time, agent.notification_plan(time));
        }
        return enqueue(time, agent, sample, live_calibration, [] { return true; });
    }

    // Only the verified preview has a startup budget. The clock must be
    // nonblocking and must not reenter the bridge while its mutex is held.
    bool preview_frame(Millis time, const auto& agent, const Sample& sample,
                       Millis verified_at, Millis budget, bool first, auto clock_now) {
        return enqueue(time, agent, sample, false, [&] {
            return !stopping() && (!first || clock_now() - verified_at < budget);
        });
    }

private:
    bool enqueue(Millis time, const auto& agent, const Sample& sample, bool live_calibration,
                 auto admit) {
        const auto epoch = epoch_.load(std::memory_order_acquire);
        if (!epoch || agent.paused()) return false;
        const std::lock_guard lock(mutex_);
        if (epoch != epoch_.load(std::memory_order_relaxed) || (last_ && time - *last_ < 125)) return false;
        const auto& presence = agent.presence();
        std::optional<CameraPhase> verifying;
        if constexpr (requires { agent.capturing_phase(); }) verifying = agent.capturing_phase();
        auto reason = name(presence.reason());
        if (reason == "source present") reason = "source-present";
        Reading reading{presence.state(), presence.gate().value_or(-1), agent.display_ok(), sample,
            reason, presence.pending_transition(), presence.transition_remaining(time), verifying, {}, {}, {}, 0};
        if (live_calibration) if constexpr (requires { agent.learned_mode(); agent.learned_evidence(); }) {
            using Mode = decltype(agent.learned_mode());
            using Pose = typename decltype(agent.learned_evidence().stable)::value_type;
            const auto pose_label = [](std::optional<Pose> pose) -> std::string_view {
                if (!pose) return "none";
                switch (*pose) {
                case Pose::sit: return "sit";
                case Pose::lean: return "lean";
                case Pose::away: return "away";
                case Pose::returning: return "return";
                }
                return "none";
            };
            const auto mode = agent.learned_mode();
            reading.calibration_mode = mode == Mode::active ? "active" : mode == Mode::frozen ? "frozen" :
                mode == Mode::synchronizing ? "synchronizing" : "legacy";
            const auto& evidence = agent.learned_evidence();
            reading.calibration_pose = pose_label(evidence.stable);
            reading.calibration_pending = pose_label(evidence.pending);
            reading.calibration_remaining = evidence.pending ? evidence.remaining_ms : 0;
            // Raw calibration pose is still diagnostic. The primary monitor
            // must show the accepted learned policy and real pending decision
            // when that owner, rather than the shadow gate comparator, is active.
            if (agent.learned_owns_policy()) {
                reading.gate = -1; // the learned classifier is not one legacy gate
                reading.state = State::unknown;
                reading.reason = "no-evidence";
                reading.transition = "none";
                reading.remaining = 0;
                reading.verifying.reset();
                if (mode == Mode::active) {
                    reading.state = agent.learned_committed_state();
                    reading.reason = reading.state == State::away ? "absence" : "source-present";
                    reading.verifying = agent.learned_verifying_phase();
                    if (const auto pending = agent.learned_pending_direction()) {
                        using Direction = typename decltype(agent.learned_pending_direction())::value_type;
                        reading.transition = *pending == Direction::away ? "away" : "return";
                        reading.remaining = agent.learned_pending_remaining();
                        if (*pending == Direction::away && reading.state == State::present) {
                            reading.state = State::pending;
                            reading.reason = "no-evidence";
                        }
                    }
                }
            }
        }
        // Admission and request_stop serialize on mutex_. No pipe I/O here.
        if (!admit()) return false;
        reading_ = Record{epoch, time, link_, reading, std::nullopt};
        last_ = time;
        ready_.notify_one();
        return true; // Enqueued for the current subscriber, not a pipe delivery acknowledgement.
    }

public:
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
        if (wait) ready_.wait(lock, [&] { return stopping() || alert_stops_ || !alert_.empty() || status_ || camera_ || reading_; });
        if (alert_stops_) {
            --alert_stops_;
            return Record{0, 0, link_, {}, {}, {}, true};
        }
        if (!alert_.empty()) {
            auto record = alert_.front();
            alert_.pop_front();
            return record;
        }
        auto& slot = status_ ? status_ : camera_ ? camera_ : reading_;
        auto record = slot;
        slot.reset();
        return record;
    }

    void write(std::ostream& out, const Record& record) const {
        if (record.alert_stop) { out << "PSN0\n" << std::flush; return; }
        if (record.alert) {
            out << "PSN1 " << record.timestamp;
            for (auto field : *record.alert) out << ' ' << field;
            out << '\n' << std::flush;
            return;
        }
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
            if (!value->calibration_mode.empty()) {
                line += '\n';
                prefix();
                line += "calibration ";
                line += value->calibration_mode;
                line += ' ';
                line += value->calibration_pose;
                line += ' ';
                line += value->calibration_pending;
                line += ' ';
                number(value->calibration_remaining);
            }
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
    // Odd generations accept plans. Drop in-flight computations across a stop/start.
    std::atomic<std::uint64_t> alert_generation_{0};
    std::size_t alert_stops_ = 0;
    std::deque<Record> alert_;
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
            if (length == 1 && line[0] == 'N') bridge->enable_alerts();
            if (length == 1 && line[0] == 'n') bridge->disable_alerts();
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
