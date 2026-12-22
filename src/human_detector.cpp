#include "human_detector.hpp"

#define ORT_API_MANUAL_INIT
#include <onnxruntime_cxx_api.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <stdexcept>

namespace pressense {
namespace {

constexpr auto side = person_input_side;
constexpr std::size_t plane = side * side;
constexpr std::size_t element_count = 3 * plane;
constexpr std::size_t anchor_count = 2254;
constexpr std::array<std::int64_t, 4> input_shape{1, 3, side, side};

const std::uint8_t* pixel(const BgraFrame& frame, int y, int x) {
    return frame.top + y * frame.stride + x * 4;
}

} // namespace

bool sufficiently_lit(const BgraFrame& frame) {
    unsigned sum = 0;
    unsigned lit = 0;
    for (int y = 1; y <= 8; ++y) {
        for (int x = 1; x <= 8; ++x) {
            const auto* bgr = pixel(frame, y * frame.height / 9, x * frame.width / 9);
            const auto luma = (29u * bgr[0] + 150u * bgr[1] + 77u * bgr[2]) / 256;
            sum += luma;
            if (luma >= 55) ++lit;
        }
    }
    return sum >= 64 * 32 && lit >= 6;
}

std::vector<float> person_input(const BgraFrame& frame) {
    std::vector<float> input(element_count);
    const auto scale = static_cast<double>(side) / std::max(frame.width, frame.height);
    const auto width = std::max(1, static_cast<int>(scale * frame.width));
    const auto height = std::max(1, static_cast<int>(scale * frame.height));
    const auto left = (side - width) / 2;
    const auto top = (side - height) / 2;
    // The model expects letterboxed planar RGB normalized to [-1, 1].
    for (int y = 0; y < height; ++y) {
        const auto source_y = std::clamp((y + 0.5) * frame.height / height - 0.5, 0.0, frame.height - 1.0);
        const auto y0 = static_cast<int>(source_y);
        const auto y1 = std::min(y0 + 1, frame.height - 1);
        const auto fy = static_cast<float>(source_y - y0);
        for (int x = 0; x < width; ++x) {
            const auto source_x = std::clamp((x + 0.5) * frame.width / width - 0.5, 0.0, frame.width - 1.0);
            const auto x0 = static_cast<int>(source_x);
            const auto x1 = std::min(x0 + 1, frame.width - 1);
            const auto fx = static_cast<float>(source_x - x0);
            const auto index = static_cast<std::size_t>((top + y) * side + left + x);
            for (std::size_t channel = 0; channel < 3; ++channel) {
                const auto bgr = 2 - channel;
                const auto upper = std::lerp(float(pixel(frame, y0, x0)[bgr]), float(pixel(frame, y0, x1)[bgr]), fx);
                const auto lower = std::lerp(float(pixel(frame, y1, x0)[bgr]), float(pixel(frame, y1, x1)[bgr]), fx);
                input[channel * plane + index] = std::lerp(upper, lower, fy) * (2.f / 255.f) - 1.f;
            }
        }
    }
    return input;
}

bool HumanDetector::initialize(const OrtApiBase* runtime) {
    const auto api = runtime ? runtime->GetApi(ORT_API_VERSION) : nullptr;
    if (!api) return false;
    Ort::InitApi(api);
    return true;
}

struct HumanDetector::State {
    Ort::Env env{ORT_LOGGING_LEVEL_ERROR, "PresSense camera"};
    Ort::Session session{nullptr};
    std::string input;
    std::string scores;

    explicit State(std::span<const std::uint8_t> model) {
        Ort::SessionOptions options;
        options.SetIntraOpNumThreads(1).SetInterOpNumThreads(1);
        options.AddConfigEntry("session.intra_op.allow_spinning", "0");
        options.AddConfigEntry("session.inter_op.allow_spinning", "0");
        session = Ort::Session(env, model.data(), model.size(), options);
        if (session.GetInputCount() != 1 || session.GetOutputCount() != 2)
            throw std::runtime_error("Unexpected person detector I/O");
        Ort::AllocatorWithDefaultOptions allocator;
        const auto input_info = session.GetInputTypeInfo(0);
        const auto input_tensor = input_info.GetTensorTypeAndShapeInfo();
        const auto input_dimensions = input_tensor.GetShape();
        if (!std::ranges::equal(input_dimensions, input_shape) ||
            input_tensor.GetElementType() != ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT)
            throw std::runtime_error("Unexpected person detector input shape");
        input = session.GetInputNameAllocated(0, allocator).get();
        for (std::size_t index = 0; index < session.GetOutputCount(); ++index) {
            const auto info = session.GetOutputTypeInfo(index);
            const auto tensor = info.GetTensorTypeAndShapeInfo();
            if (tensor.GetShape() == std::vector<std::int64_t>{1, anchor_count, 1} &&
                tensor.GetElementType() == ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT)
                scores = session.GetOutputNameAllocated(index, allocator).get();
        }
        if (scores.empty()) throw std::runtime_error("Missing person confidence output");
    }
};

HumanDetector::HumanDetector(std::span<const std::uint8_t> model) : state_(std::make_unique<State>(model)) {}
HumanDetector::~HumanDetector() = default;

float HumanDetector::score(std::span<float> input) {
    if (input.size() != element_count) throw std::runtime_error("Invalid camera input tensor");
    auto memory = Ort::MemoryInfo::CreateCpu(OrtArenaAllocator, OrtMemTypeDefault);
    auto value = Ort::Value::CreateTensor<float>(memory, input.data(), input.size(), input_shape.data(), input_shape.size());
    const char* inputs[] = {state_->input.c_str()};
    const char* outputs[] = {state_->scores.c_str()};
    auto result = state_->session.Run(Ort::RunOptions{nullptr}, inputs, &value, 1, outputs, 1);
    if (result.front().GetTensorTypeAndShapeInfo().GetElementCount() != anchor_count)
        throw std::runtime_error("Unexpected person detector output shape");
    const auto confidence = result.front().GetTensorData<float>();
    float peak = -100.f;
    for (const auto logit : std::span(confidence, anchor_count)) {
        if (!std::isfinite(logit)) throw std::runtime_error("Invalid camera confidence");
        peak = std::max(peak, logit);
    }
    return 1.f / (1.f + std::exp(-std::clamp(peak, -100.f, 100.f)));
}

CameraResult HumanDetector::detect(std::span<float> input, unsigned sensitivity) {
    return classify(score(input), sensitivity);
}

CameraResult HumanDetector::classify(float confidence, unsigned sensitivity) {
    const auto threshold = 0.85f - static_cast<float>(sensitivity) * 0.005f;
    if (confidence >= threshold) return CameraResult::person;
    if (confidence >= std::max(0.15f, threshold - 0.25f)) return CameraResult::uncertain;
    return CameraResult::clear;
}

} // namespace pressense
