#include "linux_camera.hpp"

#include "linux_host.hpp"
#include "linux_session.hpp"

#include <poll.h>
#include <systemd/sd-bus.h>
#include <unistd.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include <iostream>

namespace pressense {
namespace {

std::filesystem::path worker_path() {
    std::array<char, 4096> path{};
    const auto count = readlink("/proc/self/exe", path.data(), path.size());
    if (count <= 0 || static_cast<std::size_t>(count) == path.size()) return {};
    return std::filesystem::path(std::string_view(path.data(), static_cast<std::size_t>(count))).parent_path() /
        "camera" / "pressense-camera";
}

bool packaged(const std::filesystem::path& path) {
    std::error_code error;
    return !path.empty() && access(path.c_str(), X_OK) == 0 &&
        std::filesystem::is_regular_file(path.parent_path() / "person.onnx", error) &&
        std::filesystem::is_regular_file(path.parent_path() / "libonnxruntime.so", error);
}

int bounded_command(std::string action, int milliseconds) {
    std::array args{std::move(action)};
    LinuxCameraChild child;
    if (!child.launch(worker_path(), args, true)) return camera_exit_code(CameraResult::unavailable);
    pollfd wait{child.fd(), POLLIN, 0};
    return poll(&wait, 1, milliseconds) > 0
        ? child.take_exit().value_or(camera_exit_code(CameraResult::unavailable))
        : camera_exit_code(CameraResult::timeout);
}

} // namespace

LinuxCameraProbe::LinuxCameraProbe() : worker_(worker_path()), available_(packaged(worker_)) {}

VerifierCapabilities LinuxCameraProbe::capabilities() const {
    return {"linux-v4l2-mediapipe", VerifierConsent::device_access, true, available_};
}

bool LinuxCameraProbe::start(std::string_view device, unsigned sensitivity) {
    reap_canceled();
    std::array args{std::string("snapshot"), std::string(device), std::to_string(sensitivity)};
    return available_ && child_.launch(worker_, args);
}

std::optional<CameraResult> LinuxCameraProbe::take_result() {
    const auto result = child_.take_exit();
    return result ? std::optional(camera_result_from_exit(*result)) : std::nullopt;
}

void LinuxCameraProbe::cancel() { child_.cancel(); }

int linux_camera_list() { return bounded_command("list", 3000); }
int linux_camera_status() {
    if (!packaged(worker_path())) {
        std::cerr << "Linux camera helper is unavailable. Keep the extracted camera directory beside pressense.\n";
        return 1;
    }
    std::cout << "Packaged Linux V4L2 camera verifier available\n";
    return 0;
}
int linux_camera_self_test() { return bounded_command("self-test", 10000); }

CameraResult linux_camera_test(std::string_view device, unsigned sensitivity) {
    LinuxSession session;
    session.process();
    if (!session.active() || session.locked() || session.sleeping()) return CameraResult::denied;
    LinuxCameraProbe probe;
    if (!probe.start(device, sensitivity)) return CameraResult::unavailable;
    const auto deadline = linux_now() + camera_capture_limit;
    for (;;) {
        const auto now = linux_now();
        if (now >= deadline) break;
        std::array<pollfd, 6> wait{{{probe.fd(), POLLIN, 0}, {session.session_fd(), POLLIN, 0}}};
        const auto buses = session.buses();
        for (std::size_t index = 0; index < buses.size(); ++index) {
            const auto bus = buses[index];
            wait[2 + index].fd = bus ? sd_bus_get_fd(bus) : -1;
            wait[2 + index].events = static_cast<short>(bus ? std::max(sd_bus_get_events(bus), 0) : 0);
        }
        const auto ready = poll(wait.data(), wait.size(), static_cast<int>(deadline - now));
        if (ready < 0 && errno == EINTR) continue;
        if (ready <= 0) break;
        if (wait[1].revents) session.refresh();
        session.process();
        if (!session.active() || session.locked() || session.sleeping()) return CameraResult::denied;
        if (const auto result = probe.take_result()) return *result;
    }
    return CameraResult::timeout;
}

} // namespace pressense
