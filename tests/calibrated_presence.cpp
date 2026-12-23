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
            data[pose].push_back({400 * i, x});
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
    CHECK(fitted(data).error == FitError::time_order);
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
    d[1] = d[0];
    auto answer = fitted(d);
    CHECK(answer.model && !answer.pair_separated[index(Pose::sit)][index(Pose::lean)]);
    auto model = *answer.model;
    auto match = classify(model, features(31, 69), Phase::occupied);
    CHECK(!match.pose && match.overlap);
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
    Evaluator model(*fitted(examples()).model, Timing{500, 100, 100, 300});
    const auto away = features(3, 3);
    const auto sit = features(31, 69);
    const auto lean = features(13, 38);
    const auto incoming = features(83, 31);
    CHECK(model.observe({0, away}).phase == Phase::unobserved);
    CHECK(model.observe({100, away}).transition == Transition::none);
    CHECK(model.observe({200, sit}).pending == Pose::sit);
    CHECK(model.observe({300, sit}).stable == Pose::sit);
    CHECK(model.observe({400, lean}).pending == Pose::lean);
    CHECK(model.observe({500, lean}).stable == Pose::lean);
    CHECK(model.observe({600, away}).remaining_ms == 500);
    CHECK(model.observe({850, away}).remaining_ms == 250);
    CHECK(model.tick(1100).transition == Transition::none);
    CHECK(model.observe({1100, away}).transition == Transition::enter_away);
    CHECK(model.observe({1150, incoming}).pending == Pose::returning);
    CHECK(model.observe({1150, incoming}).transition == Transition::none);
    CHECK(model.observe({1200, incoming}).remaining_ms == 100);
    CHECK(model.observe({1300, incoming}).transition == Transition::confirm_return);
    CHECK(model.observe({1350, incoming}).transition == Transition::none);
    CHECK(model.observe({1450, sit}).pending == Pose::sit);
    CHECK(model.observe({1550, sit}).stable == Pose::sit);
    CHECK(model.observe({1600, away}).pending == Pose::away);
    CHECK(model.observe({1700, features(96, 5)}).pending == std::nullopt);
    CHECK(model.observe({1800, away}).remaining_ms == 500);
    CHECK(model.observe({2300, away}).phase == Phase::unobserved);
    CHECK(model.observe({2400, away}).transition == Transition::none);
    CHECK(model.tick(3000).phase == Phase::unobserved);
    CHECK(!model.observe({2800, sit}).pending); // older than the current session clock
    CHECK(model.observe({3000, sit}).pending == Pose::sit);
}

static void separation_and_zero_delay_require_more_than_one_sample() {
    auto data = examples();
    auto model = *fitted(data).model;
    Evaluator state(model, Timing{0, 0, 0, 100});
    const auto away = features(3, 3);
    const auto sit = features(31, 69);
    CHECK(state.observe({0, sit}).phase == Phase::unobserved);
    CHECK(state.observe({1, sit}).phase == Phase::occupied);
    CHECK(state.observe({2, away}).transition == Transition::none);
    CHECK(state.tick(3).transition == Transition::none);
    CHECK(state.observe({3, away}).transition == Transition::enter_away);
    CHECK(state.observe({4, sit}).pending == Pose::returning);
    CHECK(state.observe({5, sit}).transition == Transition::confirm_return);
    state.reset();
    CHECK(state.observe({6, away}).phase == Phase::unobserved);
}

int main() {
    fit_and_match();
    ambiguity_and_tuning();
    transition_order_and_freshness();
    separation_and_zero_delay_require_more_than_one_sample();
    std::cout << "calibrated presence synthetic fixtures passed\n";
}
