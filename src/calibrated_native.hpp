#pragma once

#include "calibrated_wire.hpp"
#include "radar.hpp"

#include <string_view>

namespace pressense::calibrated {

inline constexpr std::array<std::string_view, classes + 1> native_model_keys{
    "calibration_v1_header", "calibration_v1_sit", "calibration_v1_lean",
    "calibration_v1_away", "calibration_v1_return",
};
using NativeModelFields = std::array<std::optional<std::string_view>, native_model_keys.size()>;

enum class NativeModelStatus { absent, invalid, decoded };
struct NativeModelCandidate {
    NativeModelStatus status = NativeModelStatus::absent;
    // Decoded structure is not permission. Approval and source-binding checks
    // belong to the profile/transport owner, not these five fields.
    std::optional<Model> model;
};

inline NativeModelCandidate parse_native_model(const NativeModelFields& fields) {
    if (std::none_of(fields.begin(), fields.end(), [](const auto& field) { return bool(field); }))
        return {};
    const auto nibble = [](char c) -> std::optional<std::uint8_t> {
        if (c >= '0' && c <= '9') return static_cast<std::uint8_t>(c - '0');
        if (c >= 'a' && c <= 'f') return static_cast<std::uint8_t>(c - 'a' + 10);
        return std::nullopt;
    };
    ModelBytes bytes{};
    std::size_t offset = 0;
    for (std::size_t i = 0; i < fields.size(); ++i) {
        const std::size_t size = i == 0 ? model_header_bytes : model_pose_bytes;
        if (!fields[i] || fields[i]->size() != size * 2)
            return {NativeModelStatus::invalid, std::nullopt};
        for (std::size_t p = 0; p < size; ++p) {
            const auto high = nibble((*fields[i])[p * 2]);
            const auto low = nibble((*fields[i])[p * 2 + 1]);
            if (!high || !low) return {NativeModelStatus::invalid, std::nullopt};
            bytes[offset++] = static_cast<std::uint8_t>((*high << 4) | *low);
        }
    }
    const auto model = decode(bytes);
    return {model ? NativeModelStatus::decoded : NativeModelStatus::invalid, model};
}

struct NativeFrameIdentity {
    Time received_at;
    std::uint64_t sequence;
    std::uint64_t transport_epoch;
};

// Evidence-only adapter usable by live sensor and deterministic replay owners.
// No source is inferred from data. The owner must independently bind a
// concrete transport, not merely trust a model on disk or an arriving epoch.
class NativeRadarEvaluation {
public:
    static std::optional<NativeRadarEvaluation> for_verified_transport(
        const Model& model, Timing timing, std::uint64_t verified_epoch) {
        if (!model.valid() || !timing.valid() || verified_epoch == 0) return std::nullopt;
        return NativeRadarEvaluation(model, timing, verified_epoch);
    }

    Observation observe(NativeFrameIdentity frame, const Sample& sample) {
        if (!bound_) return {};
        Energies energies{};
        static_assert(energies.size() == gate_count * 2);
        std::copy(sample.motion.begin(), sample.motion.end(), energies.begin());
        std::copy(sample.still.begin(), sample.still.end(), energies.begin() + gate_count);
        return evaluator_.observe({frame.received_at, frame.sequence, frame.transport_epoch, energies});
    }

    Observation tick(Time now) { return bound_ ? evaluator_.tick(now) : Observation{}; }

    void unbind_transport() {
        evaluator_.reset(epoch_);
        bound_ = false;
    }

    bool rebind_verified_transport(std::uint64_t verified_epoch) {
        if (verified_epoch <= epoch_) return false;
        evaluator_.reset(verified_epoch);
        epoch_ = verified_epoch;
        bound_ = true;
        return true;
    }

private:
    NativeRadarEvaluation(const Model& model, Timing timing, std::uint64_t verified_epoch)
        : evaluator_(model, verified_epoch, timing), epoch_(verified_epoch) {}

    Evaluator evaluator_;
    std::uint64_t epoch_;
    bool bound_ = true;
};

} // namespace pressense::calibrated
