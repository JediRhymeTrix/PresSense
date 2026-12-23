#include "calibrated_presence.hpp"

#include <cstdlib>
#include <iostream>

using namespace pressense::calibrated;
using Dataset = std::array<std::vector<Row>, classes>;

#define CHECK(expression) do { \
    if (!(expression)) { std::cerr << __LINE__ << ": " #expression "\n"; std::exit(1); } \
} while (false)

static Energies features(std::uint8_t a, std::uint8_t b) {
    Energies x{};
    x[1] = a;
    x[12] = b;
    return x;
}

static Dataset examples() {
    Dataset data;
    constexpr std::array<std::uint8_t, classes> motion{30, 12, 2, 82};
    constexpr std::array<std::uint8_t, classes> still{68, 37, 2, 30};
    for (std::size_t pose = 0; pose < classes; ++pose) {
        for (std::size_t i = 0; i < 16; ++i) {
            auto x = features(static_cast<std::uint8_t>(motion[pose] + i % 3),
                              static_cast<std::uint8_t>(still[pose] + i % 3));
            if (i == 15) x[1] = 100; // a single artifact shouldn't widen the robust band
            data[pose].push_back({8000 * pose + 400 * i, pose * 16 + i, 42, x});
        }
    }
    return data;
}

static Fit fitted(const Dataset& data) {
    return fit(Windows{data[0], data[1], data[2], data[3]});
}

static void fit_and_match() {
    auto data = examples();
    auto result = fitted(data);
    CHECK(result.model && result.model->valid());
    const auto& model = *result.model;
    CHECK(model.states[index(Pose::sit)].bands[1].upper < 34);
    CHECK(model.states[index(Pose::sit)].bands[0].weight == 0);
    CHECK(result.pair_separated[index(Pose::sit)][index(Pose::lean)]);
    CHECK(classify(model, features(31, 69), Phase::occupied).pose == Pose::sit);
    CHECK(classify(model, features(13, 38), Phase::occupied).pose == Pose::lean);
    CHECK(classify(model, features(3, 3), Phase::occupied).pose == Pose::away);
    CHECK(!classify(model, features(83, 31), Phase::occupied).pose);
    CHECK(classify(model, features(83, 31), Phase::away).pose == Pose::returning);
    CHECK(!classify(model, features(95, 5), Phase::away).pose);
    CHECK(!classify(model, features(101, 5), Phase::away).pose);
    data[1][0].energies[7] = 101;
    CHECK(fitted(data).error == FitError::invalid_energy);
    data = examples();
    data[2][1].time = data[2][0].time;
    CHECK(fitted(data).model); // distinct sequence at the same millisecond
    data[2][1].sequence = data[2][0].sequence;
    CHECK(fitted(data).error == FitError::frame_order);
    data = examples();
    data[2][1].epoch += 1;
    CHECK(fitted(data).error == FitError::source_epoch);
    data = examples();
    data[2][1].time = 900;
    CHECK(fitted(data).error == FitError::frame_order);
    data = examples();
    data[1].resize(8);
    CHECK(fitted(data).error == FitError::support);
    data = examples();
    for (auto& row : data[0]) row.time /= 4;
    CHECK(fitted(data).error == FitError::support);
    data = examples();
    data[2].back().time += 2'000;
    CHECK(fitted(data).error == FitError::support);
    data = examples();
    for (auto& stage : data) for (auto& row : stage) row.energies = features(1, 1);
    CHECK(fitted(data).error == FitError::no_signal);
}

static void ambiguity_and_tuning() {
    auto d = examples();
    for (std::size_t i = 0; i < d[0].size(); ++i) d[1][i].energies = d[0][i].energies;
    auto answer = fitted(d);
    CHECK(answer.model && !answer.pair_separated[index(Pose::sit)][index(Pose::lean)]);
    auto model = *answer.model;
    auto match = classify(model, features(31, 69), Phase::occupied);
    CHECK(!match.pose && match.overlap);
    CHECK(match.ranked_count == 3 && match.ranked[0].pose == Pose::sit && match.ranked[1].pose == Pose::lean);
    CHECK(match.ranked[0].within_band && match.ranked[1].within_band);
    const auto far = classify(model, features(95, 5), Phase::away);
    CHECK(!far.pose && !far.overlap && far.ranked_count == 4 && !far.ranked[0].within_band);
    model = *fitted(examples()).model;
    model.states[index(Pose::lean)].tolerance = 1;
    CHECK(!classify(model, features(15, 41), Phase::occupied).pose);
    model.states[index(Pose::lean)].tolerance = 8;
    CHECK(classify(model, features(15, 41), Phase::occupied).pose == Pose::lean);
    model.version = schema_version + 1;
    CHECK(!classify(model, features(31, 69), Phase::occupied).pose);
    model.version = schema_version;
    model.states[index(Pose::sit)].bands[1].weight = 100;
    CHECK(!model.valid());
}

static void transition_order_and_freshness() {
    Evaluator model(*fitted(examples()).model, 42, Timing{500, 100, 100, 300});
    const auto away = features(3, 3);
    const auto sit = features(31, 69);
    const auto lean = features(13, 38);
    const auto incoming = features(83, 31);
    CHECK(model.observe({0, 0, 42, away}).phase == Phase::unobserved);
    CHECK(model.observe({100, 100, 42, away}).transition == Transition::none);
    CHECK(model.observe({200, 200, 42, sit}).pending == Pose::sit);
    CHECK(model.observe({300, 300, 42, sit}).stable == Pose::sit);
    CHECK(model.observe({400, 400, 42, lean}).pending == Pose::lean);
    CHECK(model.observe({500, 500, 42, lean}).stable == Pose::lean);
    CHECK(model.observe({600, 600, 42, away}).remaining_ms == 500);
    CHECK(model.observe({850, 850, 42, away}).remaining_ms == 250);
    CHECK(model.tick(1100).transition == Transition::none);
    CHECK(model.observe({1100, 1100, 42, away}).transition == Transition::enter_away);
    CHECK(model.observe({1150, 1150, 42, incoming}).pending == Pose::returning);
    CHECK(model.observe({1150, 1150, 42, incoming}).transition == Transition::none);
    CHECK(model.observe({1200, 1200, 42, incoming}).remaining_ms == 100);
    CHECK(model.observe({1300, 1300, 42, incoming}).transition == Transition::confirm_return);
    CHECK(model.observe({1350, 1350, 42, incoming}).transition == Transition::none);
    CHECK(model.observe({1450, 1450, 42, sit}).pending == Pose::sit);
    CHECK(model.observe({1550, 1550, 42, sit}).stable == Pose::sit);
    CHECK(model.observe({1600, 1600, 42, away}).pending == Pose::away);
    CHECK(model.observe({1700, 1700, 42, features(96, 5)}).pending == std::nullopt);
    CHECK(model.observe({1800, 1800, 42, away}).remaining_ms == 500);
    CHECK(model.observe({2300, 2300, 42, away}).phase == Phase::unobserved);
    CHECK(model.observe({2400, 2400, 42, away}).transition == Transition::none);
    CHECK(model.tick(3000).phase == Phase::unobserved);
    CHECK(!model.observe({2800, 2800, 42, sit}).pending); // older than the current session clock
    CHECK(model.observe({3000, 3000, 42, sit}).pending == Pose::sit);
}

static void separation_and_zero_delay_require_more_than_one_sample() {
    auto data = examples();
    auto model = *fitted(data).model;
    Evaluator state(model, 42, Timing{0, 0, 0, 100});
    const auto away = features(3, 3);
    const auto sit = features(31, 69);
    CHECK(state.observe({0, 0, 42, sit}).phase == Phase::unobserved);
    CHECK(state.observe({1, 1, 42, sit}).phase == Phase::occupied);
    CHECK(state.observe({2, 2, 42, away}).transition == Transition::none);
    CHECK(state.tick(3).transition == Transition::none);
    CHECK(state.observe({3, 3, 42, away}).transition == Transition::enter_away);
    CHECK(state.observe({4, 4, 42, sit}).pending == Pose::returning);
    CHECK(state.observe({5, 5, 42, sit}).transition == Transition::confirm_return);
    state.reset(42);
    CHECK(state.observe({6, 6, 42, away}).phase == Phase::unobserved);
}

static void source_epochs_stale_boundary_and_batched_frames() {
    const auto fit_result = fitted(examples());
    const auto sit = features(31, 69);
    const auto away = features(3, 3);
    for (Time extra : {99u, 100u, 101u}) {
        Evaluator by_tick(*fit_result.model, 42, Timing{90, 0, 0, 100});
        CHECK(by_tick.observe({1000, 1, 42, sit}).pending == Pose::sit);
        CHECK(by_tick.observe({1001, 2, 42, sit}).stable == Pose::sit);
        CHECK(by_tick.observe({1002, 3, 42, away}).pending == Pose::away);
        CHECK((by_tick.tick(1002 + extra).phase == Phase::occupied) == (extra < 100));
        CHECK(by_tick.observe({1002 + extra, 4, 42, away}).transition ==
            (extra < 100 ? Transition::enter_away : Transition::none));

        Evaluator by_frame(*fit_result.model, 42, Timing{90, 0, 0, 100});
        CHECK(by_frame.observe({1000, 1, 42, sit}).pending == Pose::sit);
        CHECK(by_frame.observe({1001, 2, 42, sit}).stable == Pose::sit);
        CHECK(by_frame.observe({1002, 3, 42, away}).pending == Pose::away);
        CHECK(by_frame.observe({1002 + extra, 4, 42, away}).transition ==
            (extra < 100 ? Transition::enter_away : Transition::none));
    }
    Evaluator model(*fit_result.model, 42, Timing{0, 0, 0, 100});
    CHECK(model.observe({0, 1, 42, sit}).pending == Pose::sit);
    CHECK(model.observe({0, 2, 42, sit}).pending == Pose::sit);
    CHECK(model.observe({1, 3, 42, sit}).stable == Pose::sit);
    CHECK(model.observe({2, 4, 42, away}).pending == Pose::away);
    CHECK(model.observe({2, 5, 42, away}).transition == Transition::none);
    CHECK(model.observe({3, 5, 42, away}).transition == Transition::none);
    CHECK(model.observe({4, 6, 42, away}).pending == Pose::away);
    CHECK(model.observe({5, 7, 43, away}).phase == Phase::occupied);
    CHECK(!model.observe({6, 8, 43, sit}).pending);
    model.reset(43);
    CHECK(!model.observe({0, 1, 42, sit}).pending); // stale queued row before expected epoch's first frame
    CHECK(model.observe({0, 1, 43, sit}).pending == Pose::sit);
    model.reset(43); // same epoch does not erase duplicate protection
    CHECK(!model.observe({0, 1, 43, sit}).pending);
    CHECK(model.observe({1, 2, 43, sit}).pending == Pose::sit);
}

static void training_windows_and_bounded_return() {
    auto dataset = examples();
    for (auto& row : dataset[index(Pose::lean)]) {
        row.sequence += 80;
        row.time += 48'000;
    }
    CHECK(fitted(dataset).model); // Lean was redone after Return.
    dataset = examples();
    dataset[2][0].sequence = dataset[1].back().sequence;
    CHECK(fitted(dataset).error == FitError::window_overlap);
    dataset = examples();
    for (auto& row : dataset[2]) row.time -= 4'000;
    CHECK(fitted(dataset).error == FitError::window_overlap);

    const auto result = fitted(examples());
    Evaluator model(*result.model, 42, Timing{0, 0, 0, 100, 25});
    const auto away = features(3, 3);
    const auto sit = features(31, 69);
    const auto incoming = features(83, 31);
    CHECK(model.observe({0, 1, 42, sit}).pending == Pose::sit);
    CHECK(model.observe({1, 2, 42, sit}).phase == Phase::occupied);
    CHECK(model.observe({2, 3, 42, away}).pending == Pose::away);
    CHECK(model.observe({3, 4, 42, away}).transition == Transition::enter_away);
    CHECK(model.observe({4, 5, 42, incoming}).pending == Pose::returning);
    CHECK(model.observe({5, 6, 42, incoming}).transition == Transition::confirm_return);
    CHECK(model.tick(29).stable == Pose::returning);
    const auto expired = model.tick(30);
    CHECK(!expired.stable && expired.phase == Phase::occupied && expired.transition == Transition::none);
    CHECK(model.observe({31, 7, 42, incoming}).transition == Transition::none);
}

int main() {
    fit_and_match();
    ambiguity_and_tuning();
    transition_order_and_freshness();
    separation_and_zero_delay_require_more_than_one_sample();
    source_epochs_stale_boundary_and_batched_frames();
    training_windows_and_bounded_return();
    std::cout << "calibrated presence synthetic fixtures passed\n";
}
