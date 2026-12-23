#pragma once

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <optional>
#include <span>
#include <vector>

// Pure, opt-in model core. This module neither reads configuration nor controls
// hardware. Fitting, preview, replay and monitoring should call this same API.
namespace pressense::calibrated {

inline constexpr unsigned schema_version = 1;
inline constexpr std::size_t gates = 18; // motion 0..8, still 0..8
inline constexpr std::size_t classes = 4;
inline constexpr std::size_t minimum_rows = 12;
inline constexpr std::size_t maximum_rows = 512;
inline constexpr std::uint64_t minimum_capture_span_ms = 4'000;
inline constexpr std::uint64_t maximum_capture_gap_ms = 1'500;
using Time = std::uint64_t;
using Energies = std::array<std::uint8_t, gates>;
enum class Pose : std::uint8_t { sit, lean, away, returning };
enum class Phase : std::uint8_t { unobserved, occupied, away, return_confirmed };
constexpr std::size_t index(Pose p) { return static_cast<std::size_t>(p); }

struct Row {
    Time time;
    Energies energies;
};

struct Band {
    std::uint8_t lower;
    std::uint8_t median;
    std::uint8_t upper;
    std::uint8_t weight;
};

struct StateModel {
    std::array<Band, gates> bands{};
    std::uint8_t tolerance = 5; // in energy units beyond the fitted p10/p90
};

struct Model {
    unsigned version = schema_version;
    std::array<StateModel, classes> states{};
    std::uint16_t separation = 220; // ratio units, see normalized_score()
    bool valid() const {
        if (version != schema_version || separation == 0 || separation > 1000) return false;
        for (const auto& state : states) {
            if (state.tolerance < 1 || state.tolerance > 25) return false;
            bool active = false;
            for (const auto& band : state.bands) {
                if (band.lower > band.median || band.median > band.upper ||
                    band.upper > 100 || band.weight > 32) return false;
                active = active || band.weight > 0;
            }
            if (!active) return false;
        }
        return true;
    }
};

inline bool valid_energies(const Energies& energies) {
    return std::all_of(energies.begin(), energies.end(), [](auto val) { return val <= 100; });
}

using Windows = std::array<std::span<const Row>, classes>;

enum class FitError : std::uint8_t { none, support, time_order, invalid_energy, no_signal };

struct Fit {
    std::optional<Model> model;
    FitError error = FitError::none;
    // A warning, not authority to apply. Bands can overlap even when there is
    // one separated channel. Never substitute this for an independent holdout.
    std::array<std::array<bool, classes>, classes> pair_separated{};
};

inline Fit fit(const Windows& windows) {
    Model model;
    for (std::size_t s = 0; s < classes; ++s) {
        const auto window = windows[s];
        if (window.size() < minimum_rows || window.size() > maximum_rows)
            return {std::nullopt, FitError::support, {}};
        std::optional<Time> prev;
        for (const auto& row : window) {
            if (prev && row.time <= *prev) return {std::nullopt, FitError::time_order, {}};
            if (prev && row.time - *prev > maximum_capture_gap_ms)
                return {std::nullopt, FitError::support, {}};
            if (!valid_energies(row.energies)) return {std::nullopt, FitError::invalid_energy, {}};
            prev = row.time;
        }
        if (window.back().time - window.front().time < minimum_capture_span_ms)
            return {std::nullopt, FitError::support, {}};
        std::array<std::uint8_t, maximum_rows> values{};
        for (std::size_t g = 0; g < gates; ++g) {
            for (std::size_t n = 0; n < window.size(); ++n) values[n] = window[n].energies[g];
            const auto end = values.begin() + static_cast<std::ptrdiff_t>(window.size());
            std::sort(values.begin(), end);
            const auto quantile = [&](std::size_t q) { return values[(window.size() - 1) * q / 100]; };
            model.states[s].bands[g] = Band{quantile(10), quantile(50), quantile(90), 0};
        }
    }
    // Use common, symmetric weights for fair initial comparisons, favoring
    // separated channels and suppressing a wholly non-discriminating channel.
    // Per-state tuning may subsequently change the weights and tolerances.
    bool enabled = false;
    Fit result;
    for (std::size_t g = 0; g < gates; ++g) {
        int greatest_gap = 0;
        for (std::size_t i = 0; i < classes; ++i) {
            for (std::size_t j = i + 1; j < classes; ++j) {
                const auto a = model.states[i].bands[g];
                const auto b = model.states[j].bands[g];
                const int gap = std::max(int(a.lower) - int(b.upper), int(b.lower) - int(a.upper));
                greatest_gap = std::max(greatest_gap, gap);
                if (gap >= 5) result.pair_separated[i][j] = result.pair_separated[j][i] = true;
            }
        }
        const auto weight = static_cast<std::uint8_t>(greatest_gap < 5 ?
            0 : std::min(32, 1 + greatest_gap / 3));
        enabled = enabled || weight > 0;
        for (auto& state : model.states) state.bands[g].weight = weight;
    }
    if (!enabled || !model.valid()) return {std::nullopt, FitError::no_signal, {}};
    result.model = model;
    return result;
}

inline constexpr int rejected_score = std::numeric_limits<int>::max();
inline constexpr int score_limit = 1000;

// Distance from the median relative to that side of the robust band, with
// tolerance included. Do not dilute one clear mismatch over 18 quiet channels.
inline int normalized_score(const StateModel& state, const Energies& energies) {
    int weighted = 0;
    int weights = 0;
    int worst = 0;
    for (std::size_t g = 0; g < gates; ++g) {
        const auto& band = state.bands[g];
        if (!band.weight) continue;
        const int delta = int(energies[g]) - int(band.median);
        const int width = (delta < 0 ? int(band.median) - int(band.lower) :
            int(band.upper) - int(band.median)) + int(state.tolerance);
        const int magnitude = delta < 0 ? -delta : delta;
        if (magnitude > width) return rejected_score;
        const int score = magnitude * score_limit / width;
        worst = std::max(worst, score);
        weighted += int(band.weight) * score;
        weights += band.weight;
    }
    if (weights == 0) return rejected_score;
    return (weighted / weights + worst) / 2;
}

struct Match {
    std::optional<Pose> pose;
    int best = rejected_score;
    int runner_up = rejected_score;
    bool overlap = false;
};

namespace detail {
inline Match classify_validated(const Model& model, const Energies& energies, Phase phase) {
    Match result;
    for (std::size_t s = 0; s < classes; ++s) {
        const auto pose = static_cast<Pose>(s);
        if (pose == Pose::returning && phase != Phase::away && phase != Phase::return_confirmed) continue;
        const int score = normalized_score(model.states[s], energies);
        if (score < result.best) {
            result.runner_up = result.best;
            result.best = score;
            result.pose = pose;
        } else if (score < result.runner_up) {
            result.runner_up = score;
        }
    }
    if (result.runner_up != rejected_score && result.runner_up - result.best < model.separation) {
        result.pose.reset();
        result.overlap = true;
    }
    return result;
}
} // namespace detail

inline Match classify(const Model& model, const Energies& energies, Phase phase) {
    if (!model.valid() || !valid_energies(energies)) return {};
    return detail::classify_validated(model, energies, phase);
}

struct Timing {
    Time away_ms = 60'000;
    Time return_ms = 80;
    Time posture_ms = 250;
    Time stale_ms = 900;
    bool valid() const {
        return away_ms <= 3'600'000 && return_ms <= 3'600'000 &&
            posture_ms <= 3'600'000 && stale_ms >= 1 && stale_ms <= 60'000;
    }
};

enum class Transition : std::uint8_t { none, enter_away, confirm_return };

struct Observation {
    Phase phase = Phase::unobserved;
    std::optional<Pose> stable;
    Match match;
    std::optional<Pose> pending;
    Time remaining_ms = 0;
    // Evidence only: the caller still owns display policy, camera and whether
    // an independently approved model is eligible to control anything.
    Transition transition = Transition::none;
};

class Evaluator {
public:
    explicit Evaluator(Model model, Timing timing = {})
        : model_(model), timing_(timing), valid_(model.valid() && timing.valid()) {}

    void reset() {
        clear_evidence();
        watermark_.reset();
    }

    Observation observe(Row row) {
        if (!valid_) return {};
        if ((watermark_ && row.time < *watermark_) || (last_ && row.time <= *last_)) {
            // Duplicate or out-of-order input cannot sustain any transition.
            pending_.reset();
            return snapshot({});
        }
        watermark_ = row.time;
        if (last_ && row.time - *last_ > timing_.stale_ms) clear_evidence();
        if (!valid_energies(row.energies)) { pending_.reset(); return snapshot({}); }
        last_ = row.time;

        const auto match = detail::classify_validated(model_, row.energies, phase_);
        if (!match.pose) { pending_.reset(); return snapshot(match); }
        const Pose pose = *match.pose;
        if (pose == Pose::away && phase_ == Phase::unobserved) {
            pending_.reset(); // Need observed occupied first; never leave from startup.
            return snapshot(match);
        }
        Pose target = pose;
        if (phase_ == Phase::away && pose != Pose::away) target = Pose::returning;
        if (phase_ == Phase::return_confirmed && pose == Pose::returning) {
            pending_.reset();
            return snapshot(match);
        }
        if (stable_ == target) { pending_.reset(); return snapshot(match); }
        const Time delay = target == Pose::away ? timing_.away_ms :
            target == Pose::returning ? timing_.return_ms : timing_.posture_ms;
        if (!pending_ || pending_->pose != target) {
            pending_ = Pending{target, row.time};
            return snapshot(match, delay);
        }
        const Time elapsed = row.time - pending_->since;
        if (elapsed < delay) return snapshot(match, delay - elapsed);

        stable_ = target;
        pending_.reset();
        if (target == Pose::away) {
            phase_ = Phase::away;
            return snapshot(match, 0, Transition::enter_away);
        }
        if (target == Pose::returning) {
            phase_ = Phase::return_confirmed;
            return snapshot(match, 0, Transition::confirm_return);
        }
        phase_ = Phase::occupied;
        return snapshot(match);
    }

    Observation tick(Time now) {
        if (!valid_) return {};
        if (watermark_ && now < *watermark_) return snapshot({});
        watermark_ = now;
        if (last_ && now >= *last_ && now - *last_ > timing_.stale_ms) clear_evidence();
        // A clock alone may clear stale evidence but cannot confirm an action.
        Time remaining = 0;
        if (pending_ && now >= pending_->since) {
            const auto delay = pending_->pose == Pose::away ? timing_.away_ms :
                pending_->pose == Pose::returning ? timing_.return_ms : timing_.posture_ms;
            const auto elapsed = now - pending_->since;
            remaining = delay > elapsed ? delay - elapsed : 0;
        }
        return snapshot({}, remaining);
    }

private:
    struct Pending { Pose pose; Time since; };
    void clear_evidence() {
        phase_ = Phase::unobserved;
        stable_.reset();
        pending_.reset();
        last_.reset();
    }
    Observation snapshot(Match match, Time remaining = 0,
                         Transition transition = Transition::none) const {
        return {phase_, stable_, match, pending_ ? std::optional<Pose>{pending_->pose} : std::nullopt,
                remaining, transition};
    }
    Model model_;
    Timing timing_;
    const bool valid_;
    Phase phase_ = Phase::unobserved;
    std::optional<Pose> stable_;
    std::optional<Pending> pending_;
    std::optional<Time> last_;
    std::optional<Time> watermark_;
};

} // namespace pressense::calibrated
