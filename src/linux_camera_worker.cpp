#include "human_detector.hpp"
#include "linux_v4l2.hpp"

#include <dlfcn.h>
#include <signal.h>
#include <sys/prctl.h>
#include <unistd.h>

#include <bit>
#include <charconv>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <stdexcept>

namespace {
using namespace pressense;
constexpr std::string_view model_digest = "47fd5599d6fa17608f03e0eb0ae230baa6e597d7e8a2c8199fe00abea55a701f";

class DetectorPackage {
public:
    explicit DetectorPackage(const std::filesystem::path& directory) {
        const auto path = directory / "person.onnx";
        const auto size = std::filesystem::file_size(path);
        if (!size || size > 13'000'000) throw std::runtime_error("Invalid person detector size");
        model.resize(static_cast<std::size_t>(size));
        std::ifstream input(path, std::ios::binary);
        if (!input.read(reinterpret_cast<char*>(model.data()), static_cast<std::streamsize>(size)) ||
            camera_sha256(model) != model_digest) throw std::runtime_error("Person detector checksum mismatch");
        library_ = dlopen((directory / "libonnxruntime.so").c_str(), RTLD_NOW | RTLD_LOCAL);
        if (!library_) throw std::runtime_error("Could not load the packaged ONNX Runtime");
        using GetRuntime = const OrtApiBase* (*)();
        const auto runtime = std::bit_cast<GetRuntime>(dlsym(library_, "OrtGetApiBase"));
        if (!runtime || !HumanDetector::initialize(runtime())) {
            dlclose(std::exchange(library_, nullptr));
            throw std::runtime_error("Incompatible ONNX Runtime");
        }
    }
    ~DetectorPackage() { if (library_) dlclose(library_); }
    DetectorPackage(const DetectorPackage&) = delete;
    DetectorPackage& operator=(const DetectorPackage&) = delete;
    std::vector<std::uint8_t> model;

private:
    void* library_ = nullptr;
};

CameraResult classify(V4l2Burst& burst, HumanDetector& detector, unsigned sensitivity) {
    unsigned clear = 0;
    for (auto& frame : burst.frames) {
        const auto result = detector.detect(frame, sensitivity);
        if (result == CameraResult::person) return result;
        if (result == CameraResult::clear) ++clear;
    }
    if (clear >= 2 && clear == burst.frames.size()) return CameraResult::clear;
    return burst.status;
}

int list_cameras() {
    const auto devices = v4l2_cameras();
    for (const auto& device : devices) {
        if (!v4l2_selected(devices, device.token)) continue;
        std::cout << device.token << '\t' << device.label;
        if (access(device.node.c_str(), R_OK | W_OK) != 0 && (errno == EACCES || errno == EPERM))
            std::cout << " (permission required)";
        std::cout << '\n';
    }
    return 0;
}

CameraResult snapshot(std::string_view device, unsigned sensitivity, const std::filesystem::path& directory) {
    const auto devices = v4l2_cameras();
    const auto* selected = v4l2_selected(devices, device);
    if (!selected) return CameraResult::missing;
    if (access(selected->node.c_str(), R_OK | W_OK) != 0) return v4l2_error(errno);
    const DetectorPackage package(directory);
    HumanDetector detector(package.model);
    // Capture returns bounded tensors after closing the device and freeing its buffers.
    CameraResult result;
    try {
        auto burst = v4l2_capture(*selected);
        result = classify(burst, detector, sensitivity);
    } catch (CameraResult error) {
        result = error;
    }
    const auto remaining = v4l2_cameras();
    return same_v4l2_attachment(*selected, v4l2_selected(remaining, device)) ? result : CameraResult::missing;
}

int self_test(const std::filesystem::path& directory) {
    const DetectorPackage package(directory);
    HumanDetector detector(package.model);
    constexpr V4l2Frame format{320, 240, 648, false, false};
    std::vector<std::uint8_t> simulated(format.stride * format.height, 128);
    auto tensor = v4l2_tensor(simulated, format);
    if (tensor.size() != 3 * person_input_side * person_input_side) return 1;
    V4l2Burst burst{CameraResult::uncertain, {tensor}};
    if (classify(burst, detector, 65) != CameraResult::uncertain) return 1;
    burst.frames.push_back(std::move(tensor));
    if (classify(burst, detector, 65) != CameraResult::clear) return 1;
    for (std::size_t index = 0; index < simulated.size(); index += 2) simulated[index] = 16;
    if (!v4l2_tensor(simulated, format).empty() ||
        !v4l2_tensor(std::span<const std::uint8_t>(simulated).first(100), format).empty()) return 1;
    std::vector<V4l2Camera> devices{
        {"selected", "/dev/video0", "Fixture", "1000", 1},
        {"other", "/dev/video1", "Other", "2000", 2}};
    const auto original = devices.front();
    if (!same_v4l2_attachment(original, v4l2_selected(devices, "selected")) ||
        v4l2_selected(devices, "missing")) return 1;
    devices.front().attachment = "3000";
    if (same_v4l2_attachment(original, v4l2_selected(devices, "selected"))) return 1;
    devices.push_back({"selected", "/dev/video2", "Duplicate", "4000", 3});
    if (v4l2_selected(devices, "selected") || v4l2_error(EACCES) != CameraResult::denied ||
        v4l2_error(EBUSY) != CameraResult::busy || v4l2_error(ENODEV) != CameraResult::missing ||
        v4l2_error(ETIMEDOUT) != CameraResult::timeout) return 1;
    std::cout << "Packaged ONNX Runtime and pinned detector passed CPU inference with padded synthetic YUYV, "
                 "dark-frame rejection, permission mapping and exact camera selection\n";
    return 0;
}

bool watch_parent(std::string_view source) {
    pid_t parent = -1;
    const auto* end = source.data() + source.size();
    const auto parsed = std::from_chars(source.data(), end, parent);
    return parsed.ec == std::errc{} && parsed.ptr == end && parent > 1 && parent == getppid() &&
        prctl(PR_SET_PDEATHSIG, SIGKILL) == 0 && parent == getppid();
}

} // namespace

int main(int argc, char** argv) {
    if (argc < 3 || !watch_parent(argv[1])) return camera_exit_code(CameraResult::unavailable);
    try {
        const std::string_view command = argv[2];
        if (argc == 3 && command == "list") return list_cameras();
        const auto directory = std::filesystem::read_symlink("/proc/self/exe").parent_path();
        if (argc == 3 && command == "self-test") return self_test(directory);
        if (argc == 5 && command == "snapshot") {
            if (const auto level = camera_sensitivity(argv[3], argv[4]))
                return camera_exit_code(snapshot(argv[3], *level, directory));
        }
    } catch (CameraResult result) {
        return camera_exit_code(result);
    } catch (const std::exception& error) {
        std::cerr << "Linux camera helper: " << error.what() << '\n';
        return camera_exit_code(CameraResult::unavailable);
    }
    return 2;
}
