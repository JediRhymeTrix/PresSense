#pragma once

#include "camera_presence.hpp"

#include <cstdint>
#include <span>
#include <string>
#include <sys/types.h>
#include <vector>

namespace pressense {

struct V4l2Camera {
    std::string token;
    std::string node;
    std::string label;
    std::string attachment;
    dev_t number;
};

struct V4l2Frame {
    unsigned width;
    unsigned height;
    unsigned stride;
    bool full_range;
    bool bt709;
};

struct V4l2Burst {
    CameraResult status = CameraResult::uncertain;
    std::vector<std::vector<float>> frames;
};

std::vector<V4l2Camera> v4l2_cameras();
const V4l2Camera* v4l2_selected(std::span<const V4l2Camera> cameras, std::string_view token);
bool same_v4l2_attachment(const V4l2Camera& original, const V4l2Camera* current);
V4l2Burst v4l2_capture(const V4l2Camera& device);
std::vector<float> v4l2_tensor(std::span<const std::uint8_t> bytes, V4l2Frame frame);
CameraResult v4l2_error(int code);
std::string camera_sha256(std::span<const std::uint8_t> bytes);

} // namespace pressense
