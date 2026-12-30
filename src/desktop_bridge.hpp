#pragma once

#include "presence.hpp"
#include "developer_event_wire.hpp"
#include "media_pause.hpp"

#include <atomic>
#include <charconv>
#include <chrono>
#include <condition_variable>
#include <deque>
#include <functional>
#include <iostream>
#include <memory>
#include <mutex>
#include <new>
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
        // Diagnostics have no timestamp. Their slot carries the originating
        // capture ID instead, keeping the ordinary radar/alert record size.
        Millis timestamp;
        Link link;
        std::optional<Reading> reading;
        std::optional<CameraReading> camera;
        std::optional<std::array<Millis, 6>> alert = std::nullopt;
        bool alert_stop = false;
        std::optional<developer::Record> developer_record = std::nullopt;
        std::uint64_t developer_retired = 0;
        std::uint64_t developer_ready_notice = 0;
        MediaResult media = MediaResult::none;
        std::optional<std::array<unsigned, 7>> wake = std::nullopt;
    };

public:
    explicit DesktopBridge(bool enabled, bool developer_capability = false)
        : enabled_(enabled), developer_capability_(developer_capability) {}
    bool enabled() const { return enabled_; }
    bool developer_capable() const noexcept { return enabled_ && developer_capability_; }
    bool stopping() const { return stop_requested_.load(std::memory_order_acquire); }

    void on_stop(std::function<void()> callback) {
        const std::lock_guard lock(mutex_);
        stop_handler_ = std::move(callback);
        if (stopping() && stop_handler_) stop_handler_();
    }

    void request_stop() {
        const std::lock_guard lock(mutex_);
        if (stop_requested_.exchange(true, std::memory_order_acq_rel)) return;
        end_diagnostics();
        developer_epoch_.store(0, std::memory_order_release);
        developer_pending_.store(0, std::memory_order_release);
        developer_ready_notice_ = 0;
        developer_ready_ = 0;
        developer_queue_.reset();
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
        end_diagnostics();
        status_.reset();
        reading_.reset();
        camera_.reset();
        last_.reset();
        if (epoch) {
            status_ = Record{epoch, timestamp_, link_, std::nullopt, std::nullopt};
            ready_.notify_one();
        }
    }

    // A capture is a short lease on the current Overview subscription. There
    // is no background timer. Even a stalled client cannot extend this lease.
    std::uint64_t diagnostics_generation() const noexcept {
        auto id = diagnostics_id_.load(std::memory_order_acquire);
        if (!id) return 0;
        if (diagnostic_clock() < diagnostics_until_.load(std::memory_order_acquire))
            return id == diagnostics_id_.load(std::memory_order_acquire) ? id : 0;
        // A concurrent restart must never lose the newer lease.
        diagnostics_id_.compare_exchange_strong(id, 0, std::memory_order_acq_rel);
        return 0;
    }

    bool diagnostics_active() const noexcept { return diagnostics_generation() != 0; }

    void request_media_status(std::uint64_t epoch, std::uint64_t id, bool start = true) {
        const std::lock_guard lock(mutex_);
        if (!enabled_ || !epoch || !id || epoch != epoch_.load() || stopping()) return;
        if (start ? id <= last_diagnostics_id_ : id != last_diagnostics_id_) return;
        end_diagnostics();
        if (start) {
            last_diagnostics_id_ = id;
            diagnostics_until_.store(diagnostic_clock() + 15000, std::memory_order_release);
            diagnostics_id_.store(id, std::memory_order_release);
        }
    }

    void diagnostics_request(std::string_view line) {
        if (line.size() < 5 || (line[0] != 'M' && line[0] != 'm') || line[1] != ' ') return;
        const auto split = line.find(' ', 2);
        if (split == std::string_view::npos) return;
        const auto positive = [](std::string_view field) -> std::uint64_t {
            if (field.empty() || field.front() == '0') return 0;
            std::uint64_t value = 0;
            const auto end = field.data() + field.size();
            const auto parsed = std::from_chars(field.data(), end, value);
            return parsed.ec == std::errc{} && parsed.ptr == end ? value : 0;
        };
        request_media_status(positive(line.substr(2, split - 2)), positive(line.substr(split + 1)), line[0] == 'M');
    }

    // An older caller without a source lease cannot publish a wake decision.
    void wake_status(std::array<unsigned, 7> value, std::uint64_t id = 0) {
        if (!id || id != diagnostics_generation()) return;
        const std::lock_guard lock(mutex_);
        if (id != diagnostics_generation()) return;
        wake_ = Record{epoch_.load(), id, link_, {}, {}};
        wake_->wake = value;
        ready_.notify_one();
    }
    MediaReport media_report() noexcept {
        return {this, [](void* owner, MediaResult result, std::uint64_t id) noexcept {
            auto& bridge = *static_cast<DesktopBridge*>(owner);
            if (result == MediaResult::none || !id || id != bridge.diagnostics_generation()) return;
            try {
                const std::lock_guard lock(bridge.mutex_);
                if (id != bridge.diagnostics_generation()) return;
                bridge.media_ = Record{bridge.epoch_.load(), id, bridge.link_, {}, {}};
                bridge.media_->media = result;
                bridge.ready_.notify_one();
            } catch (...) {} // Best effort. No effect on transport decisions.
        }, [](void* owner) noexcept {
            return static_cast<DesktopBridge*>(owner)->diagnostics_generation();
        }};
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
        if (developer_capability_) {
            // The very first attach may follow the owner's initial pipe
            // request. Later source boundaries seal this helper, even if a
            // previously sent E has not yet reached the pipe reader.
            if (event == Link::lost || event == Link::hold || (event == Link::attached && developer_connected_))
                retire_developer_locked();
            developer_connected_ = event == Link::attached || event == Link::resumed;
        }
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
        if (developer_capability_) admit_developer_source_frame();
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
    // Called only from the owning control thread. A preview, replay, or old
    // helper with no capability cannot open this channel. Changing scope
    // retires all pending records and never accepts a repeated epoch.
    void configure_developer(std::uint64_t epoch) {
        if (!enabled_ || !developer_capability_) return;
        const std::lock_guard lock(mutex_);
        if (epoch && (stopping() || developer_sealed_ || epoch <= developer_last_epoch_)) return;
        developer_epoch_.store(0, std::memory_order_release);
        developer_pending_.store(0, std::memory_order_release);
        developer_ready_notice_ = 0;
        developer_ready_ = 0;
        developer_queue_.reset();
        if (!epoch) return;
        developer_queue_.reset(new (std::nothrow) developer::Queue(epoch));
        if (!developer_queue_) return;
        developer_last_epoch_ = epoch;
        developer_pending_.store(epoch, std::memory_order_release);
    }

    // Native policy boundary; only a fresh helper can receive another
    // owner grant. In particular an E buffered before lock/suspend can't
    // activate on an attached/healthy report after unlock/resume.
    void retire_developer() {
        if (!developer_capable()) return;
        const std::lock_guard lock(mutex_);
        retire_developer_locked();
    }

private:
    void retire_developer_locked() {
        developer_sealed_ = true;
        const auto active = developer_epoch_.exchange(0, std::memory_order_acq_rel);
        const auto pending = developer_pending_.exchange(0, std::memory_order_acq_rel);
        if (const auto retired = active ? active : pending) {
            developer_ready_notice_ = 0;
            developer_ready_ = 0;
            developer_queue_.reset();
            developer_retired_ = retired;
            ready_.notify_one();
        }
    }

public:
    // Private inherited control pipe only. Producer capability and the
    // owner-issued epoch are separate gates. Old and preview helpers do not
    // interpret this as a PS2 subscription or match other command prefixes.
    void developer_request(std::string_view line) {
        if (!developer_capability_ || !enabled_) return;
        if (line == "e") { configure_developer(0); return; }
        if (!line.starts_with("E ")) return;
        const auto digits = line.substr(2);
        if (digits.empty() || digits.size() > 20 || digits.front() < '1' || digits.front() > '9') return;
        for (const char digit : digits) if (digit < '0' || digit > '9') return;
        std::uint64_t epoch = 0;
        const auto end = digits.data() + digits.size();
        const auto parsed = std::from_chars(digits.data(), end, epoch);
        if (parsed.ec == std::errc{} && parsed.ptr == end && epoch) configure_developer(epoch);
    }

    // Nonblocking, independently opt-in adjunct to normal telemetry. Native
    // action calls never wait for the mailbox, parser, client or async delivery.
    [[nodiscard]] std::uint64_t developer_stream_epoch() const noexcept {
        return developer_epoch_.load(std::memory_order_acquire);
    }


    // Activity already decided under a prior stream must not cross into a
    // newly configured stream. The native policy-owner retains its observed
    // stream epoch separately from the current verified sensor incarnation.
    void offer_developer(std::uint64_t epoch, Millis time, developer::Payload event) noexcept {
        if (!epoch || epoch != developer_stream_epoch() || stopping()) return;
        try {
            std::unique_lock lock(mutex_, std::try_to_lock);
            if (!lock.owns_lock()) {
                developer_dropped_.fetch_add(1, std::memory_order_relaxed);
                return;
            }
            if (epoch != developer_epoch_.load(std::memory_order_relaxed) || stopping()) return;
            if (developer_queue_->try_push(time, event) == developer::Admission::queued) {
                ++developer_ready_;
                ready_.notify_one();
            } else {
                developer_dropped_.fetch_add(1, std::memory_order_relaxed);
            }
        } catch (...) {
            developer_dropped_.fetch_add(1, std::memory_order_relaxed);
        }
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
    void admit_developer_source_frame() noexcept {
        if (!developer_pending_.load(std::memory_order_acquire)) return;
        try {
            std::unique_lock lock(mutex_, std::try_to_lock);
            if (!lock.owns_lock() || stopping() || (link_ != Link::attached && link_ != Link::resumed)) return;
            if (const auto epoch = developer_pending_.exchange(0, std::memory_order_acq_rel)) {
                developer_epoch_.store(epoch, std::memory_order_release);
                developer_ready_notice_ = epoch;
                ready_.notify_one();
            }
        } catch (...) {
            // If optional observation fails, do not interrupt the live frame.
        }
    }

    static std::int64_t diagnostic_clock() noexcept {
        using namespace std::chrono;
        return duration_cast<milliseconds>(steady_clock::now().time_since_epoch()).count();
    }

    void end_diagnostics() {
        if (diagnostics_id_.load(std::memory_order_relaxed))
            diagnostics_id_.store(0, std::memory_order_release);
        media_.reset();
        wake_.reset();
    }

    std::optional<Record> next(bool wait) {
        std::unique_lock lock(mutex_);
        if (wait) ready_.wait(lock, [&] { return stopping() || alert_stops_ || !alert_.empty() || status_ || camera_ || reading_ || media_ || wake_ || developer_ready_ || developer_retired_ || developer_ready_notice_; });
        if (developer_retired_) {
            Record retired{0, 0, link_, {}, {}};
            retired.developer_retired = developer_retired_;
            developer_retired_ = 0;
            return retired;
        }
        if (developer_ready_notice_) {
            Record notice{0, 0, link_, {}, {}};
            notice.developer_ready_notice = developer_ready_notice_;
            developer_ready_notice_ = 0;
            return notice;
        }
        if (alert_stops_) {
            --alert_stops_;
            return Record{0, 0, link_, {}, {}, {}, true};
        }
        if (!alert_.empty()) {
            auto record = alert_.front();
            alert_.pop_front();
            return record;
        }
        // Existing lifecycle, camera and UI records retain their priority. The
        // developer FIFO is independent and does not request raw subscriptions.
        if (!status_ && !camera_ && !reading_ && developer_ready_) {
            auto event = developer_queue_->take();
            if (!event) { developer_ready_ = 0; return std::nullopt; }
            --developer_ready_;
            Record record{0, event->monotonic_ms, link_, {}, {}};
            record.developer_record = *event;
            return record;
        }
        auto& slot = status_ ? status_ : camera_ ? camera_ : reading_ ? reading_ : media_ ? media_ : wake_;
        auto record = slot;
        slot.reset();
        return record;
    }

    void write(std::ostream& out, const Record& record) const {
        if (record.developer_retired) {
            char epoch[20];
            const auto digits = std::to_chars(epoch, epoch + sizeof epoch, record.developer_retired);
            out << "PSE0 " << std::string_view(epoch, static_cast<std::size_t>(digits.ptr - epoch))
                << " retired\n" << std::flush;
            return;
        }
        if (record.developer_ready_notice) {
            if (record.developer_ready_notice != developer_epoch_.load(std::memory_order_acquire)) return;
            char epoch[20];
            const auto digits = std::to_chars(epoch, epoch + sizeof epoch, record.developer_ready_notice);
            out << "PSER1 " << std::string_view(epoch, static_cast<std::size_t>(digits.ptr - epoch))
                << " ready\n" << std::flush;
            return;
        }
        if (record.developer_record) {
            if (record.developer_record->epoch != developer_epoch_.load(std::memory_order_acquire)) return;
            const auto line = developer::wire_record(*record.developer_record, developer_dropped_.load(std::memory_order_relaxed));
            if (!line.empty()) out << line << std::flush;
            return;
        }
        if (record.alert_stop) { out << "PSN0\n" << std::flush; return; }
        if (record.alert) {
            out << "PSN1 " << record.timestamp;
            for (auto field : *record.alert) out << ' ' << field;
            out << '\n' << std::flush;
            return;
        }
        if (record.epoch != epoch_.load(std::memory_order_acquire)) return;
        // Never relabel a record already removed from the mailbox. A client
        // that receives an in-flight write after rearming also checks this ID.
        if ((record.wake || record.media != MediaResult::none) &&
            (!record.timestamp || record.timestamp != diagnostics_generation())) return;
        if (record.wake) {
            out << "PSW2 " << record.epoch << ' ' << record.timestamp;
            for (auto value : *record.wake) out << ' ' << value;
            out << '\n' << std::flush;
            return;
        }
        if (record.media != MediaResult::none) {
            out << "PSM2 " << record.epoch << ' ' << record.timestamp << ' ' << static_cast<unsigned>(record.media) << '\n' << std::flush;
            return;
        }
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
    const bool developer_capability_;
    std::atomic<std::uint64_t> developer_epoch_{0};
    std::atomic<std::uint64_t> developer_dropped_{0}; // cumulative native process pressure
    std::uint64_t developer_last_epoch_ = 0;
    std::size_t developer_ready_ = 0;
    std::uint64_t developer_retired_ = 0;
    std::uint64_t developer_ready_notice_ = 0;
    bool developer_connected_ = false;
    bool developer_sealed_ = false; // protected by the bridge consumer mutex
    std::atomic<std::uint64_t> developer_pending_{0};
    std::unique_ptr<developer::Queue> developer_queue_;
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
    std::uint64_t last_diagnostics_id_ = 0; // guarded by mutex_, never reused
    mutable std::atomic<std::uint64_t> diagnostics_id_{0};
    std::atomic<std::int64_t> diagnostics_until_{0};
    std::optional<Record> media_;
    std::optional<Record> wake_;
};

inline void start_desktop_io(std::shared_ptr<DesktopBridge> bridge) {
    std::cin.tie(nullptr);
    std::thread([bridge] { bridge->stream(std::cout); }).detach();
    std::thread([bridge] {
        std::array<char, 48> line{}; // command and two decimal u64 values
        std::size_t length = 0;
        for (char byte; std::cin.get(byte);) {
            if (byte != '\n') {
                if (length < line.size()) line[length++] = byte;
                continue;
            }
            if (length < line.size() && length && (line[0] == 'M' || line[0] == 'm'))
                bridge->diagnostics_request(std::string_view(line.data(), length));
            if (length < 32 && length && (line[0] == 'E' || line[0] == 'e'))
                bridge->developer_request(std::string_view(line.data(), length));
            if (length == 1 && line[0] == 'N') bridge->enable_alerts();
            if (length == 1 && line[0] == 'n') bridge->disable_alerts();
            if (length == 1 && line[0] == 'U') bridge->subscribe(0);
            if (length == 1 && (line[0] == 'P' || line[0] == 'R' || line[0] == 'C')) bridge->control(line[0]);
            if (length > 2 && length < 32 && line[0] == 'S' && line[1] == ' ') {
                std::uint64_t epoch = 0;
                const auto end = line.data() + length;
                const auto parsed = std::from_chars(line.data() + 2, end, epoch);
                if (parsed.ec == std::errc{} && parsed.ptr == end && epoch) {
                    bridge->subscribe(epoch);
                }
            }
            length = 0;
        }
        bridge->subscribe(0);
        // Give the platform loop a chance to wake displays it put to sleep before exit.
        bridge->request_stop();
    }).detach();
}

} // namespace pressense
