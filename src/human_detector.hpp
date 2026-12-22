#pragma once

#include "camera_presence.hpp"

#include <cstddef>
#include <cstdint>
#include <memory>
#include <span>
#include <vector>

struct OrtApiBase;

namespace pressense {

inline constexpr int person_input_side = 224;

struct BgraFrame {
    const std::uint8_t* top;
    std::ptrdiff_t stride;
    int width;
    int height;
};

bool sufficiently_lit(const BgraFrame& frame);
std::vector<float> person_input(const BgraFrame& frame);

// Inference is deliberately independent of device enumeration and frame capture.
// The platform worker owns this object for one bounded request.
class HumanDetector {
public:
    static bool initialize(const OrtApiBase* runtime);
    explicit HumanDetector(std::span<const std::uint8_t> model);
    ~HumanDetector();
    CameraResult detect(std::span<float> input, unsigned sensitivity);
    float score(std::span<float> input);
    static CameraResult classify(float confidence, unsigned sensitivity);

private:
    struct State;
    std::unique_ptr<State> state_;
};

} // namespace pressense
