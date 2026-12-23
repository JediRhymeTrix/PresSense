// Narrow C ABI for the Rust desktop. No serial, policy, filesystem, or display
// access lives here. Rust and native C++ use the same model/evaluator header.
#include "calibrated_wire.hpp"
#include "radar.hpp"

#include <new>

namespace {
using namespace pressense::calibrated;

inline constexpr std::size_t observation_fields = 8 + classes * 3;

std::uint64_t pose_tag(std::optional<Pose> pose) {
    return pose ? static_cast<std::uint64_t>(index(*pose) + 1) : 0;
}

void write_observation(const Observation& observation, std::uint64_t* result) {
    result[0] = static_cast<std::uint64_t>(observation.phase);
    result[1] = pose_tag(observation.stable);
    result[2] = pose_tag(observation.match.pose);
    result[3] = pose_tag(observation.pending);
    result[4] = observation.remaining_ms;
    result[5] = static_cast<std::uint64_t>(observation.transition);
    result[6] = observation.match.overlap ? 1 : 0;
    result[7] = static_cast<std::uint64_t>(observation.match.ranked_count);
    for (std::size_t i = 0; i < observation.match.ranked_count; ++i) {
        const auto& rank = observation.match.ranked[i];
        result[8 + 3 * i] = pose_tag(rank.pose);
        result[9 + 3 * i] = static_cast<std::uint64_t>(rank.score);
        result[10 + 3 * i] = rank.within_band ? 1 : 0;
    }
    std::fill(result + 8 + 3 * observation.match.ranked_count, result + observation_fields, 0);
}

} // namespace

extern "C" {

int pressense_calibration_fit(const std::uint64_t* ids, std::size_t id_count,
                             const std::uint8_t* energies, std::size_t energy_count,
                             const std::size_t* counts, std::size_t count_size,
                             std::uint8_t* model, std::size_t model_size,
                             std::uint8_t* pair_mask) {
    using namespace pressense::calibrated;
    if (!ids || !energies || !counts || !model || !pair_mask ||
        count_size != classes || model_size != model_bytes) return -1;
    std::size_t size = 0;
    for (std::size_t s = 0; s < classes; ++s) {
        if (counts[s] < minimum_rows || counts[s] > maximum_rows)
            return static_cast<int>(FitError::support);
        size += counts[s];
    }
    if (id_count != 3 * size || energy_count != gates * size) return -1;
    std::array<Row, maximum_rows * classes> rows;
    for (std::size_t i = 0; i < size; ++i) {
        rows[i].time = ids[i * 3];
        rows[i].sequence = ids[i * 3 + 1];
        rows[i].epoch = ids[i * 3 + 2];
        std::copy_n(energies + i * gates, gates, rows[i].energies.begin());
    }
    Windows windows{};
    std::size_t offset = 0;
    for (std::size_t s = 0; s < classes; ++s) {
        windows[s] = {rows.data() + offset, counts[s]};
        offset += counts[s];
    }
    const auto fitted = fit(windows);
    if (!fitted.model) return static_cast<int>(fitted.error);
    const auto bytes = encode(*fitted.model);
    if (!bytes) return -1;
    std::copy(bytes->begin(), bytes->end(), model);
    unsigned bit = 0;
    unsigned mask = 0;
    for (std::size_t i = 0; i < classes; ++i)
        for (std::size_t j = i + 1; j < classes; ++j, ++bit)
            if (fitted.pair_separated[i][j]) mask |= 1u << bit;
    *pair_mask = static_cast<std::uint8_t>(mask);
    return 0;
}

bool pressense_calibration_decode_report(const std::uint8_t* wire, std::size_t size,
                                            std::uint8_t* energies, std::size_t energy_count) {
    using namespace pressense;
    if (!wire || (size != 43 && size != 45) || !energies || energy_count != 2 * gate_count) return false;
    RadarParser parser;
    for (std::size_t i = 0; i < size; ++i) {
        if (const auto report = parser.push(wire[i])) {
            if (i + 1 != size || report->wire.size() != size) return false;
            std::copy(report->sample.motion.begin(), report->sample.motion.end(), energies);
            std::copy(report->sample.still.begin(), report->sample.still.end(), energies + gate_count);
            return true;
        }
    }
    return false;
}

bool pressense_calibration_validate(const std::uint8_t* model, std::size_t size) {
    using namespace pressense::calibrated;
    return model && size == model_bytes && decode({model, size}).has_value();
}

void* pressense_calibration_new(const std::uint8_t* model, std::size_t size,
                               std::uint64_t epoch, const std::uint64_t* timing,
                               std::size_t timing_size) {
    using namespace pressense::calibrated;
    if (!model || size != model_bytes || !timing || timing_size != 5) return nullptr;
    const auto decoded = decode({model, size});
    const Timing config{timing[0], timing[1], timing[2], timing[3], timing[4]};
    if (!decoded || !config.valid()) return nullptr;
    return new (std::nothrow) Evaluator(*decoded, epoch, config);
}

void pressense_calibration_drop(void* evaluator) {
    delete static_cast<pressense::calibrated::Evaluator*>(evaluator);
}

bool pressense_calibration_reset(void* evaluator, std::uint64_t epoch) {
    if (!evaluator) return false;
    static_cast<pressense::calibrated::Evaluator*>(evaluator)->reset(epoch);
    return true;
}

bool pressense_calibration_observe(void* evaluator, const std::uint8_t* energies,
                                   std::size_t energy_count, std::uint64_t timestamp,
                                   std::uint64_t sequence, std::uint64_t epoch,
                                   std::uint64_t* result, std::size_t result_count) {
    using namespace pressense::calibrated;
    if (!evaluator || !energies || energy_count != gates || !result ||
        result_count != observation_fields) return false;
    Row row{timestamp, sequence, epoch, {}};
    std::copy_n(energies, gates, row.energies.begin());
    write_observation(static_cast<Evaluator*>(evaluator)->observe(row), result);
    return true;
}

bool pressense_calibration_tick(void* evaluator, std::uint64_t now,
                                std::uint64_t* result, std::size_t result_count) {
    if (!evaluator || !result || result_count != observation_fields) return false;
    write_observation(static_cast<pressense::calibrated::Evaluator*>(evaluator)->tick(now), result);
    return true;
}

} // extern "C"
