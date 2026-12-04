#include "linux_camera.hpp"

#include <poll.h>
#include <sys/types.h>
#include <unistd.h>

#include <array>
#include <filesystem>
#include <stdexcept>

using namespace pressense;

namespace {
void check(bool condition, const char* problem) {
    if (!condition) throw std::runtime_error(problem);
}
void wait_child(const LinuxCameraChild& child) {
    pollfd event{child.fd(), POLLIN, 0};
    check(poll(&event, 1, 1000) == 1 && (event.revents & POLLIN), "camera worker did not finish promptly");
}
} // namespace

int main(int argc, char** argv) {
    if (argc == 3) {
        if (std::string_view(argv[2]) == "busy") return camera_exit_code(CameraResult::busy);
        if (std::string_view(argv[2]) == "slow") {
            for (;;) pause();
        }
        return 2;
    }

    const auto myself = std::filesystem::read_symlink("/proc/self/exe");
    LinuxCameraChild child;
    check(child.fd() == -1 && !child.take_exit(), "idle worker has an event source");
    std::array busy{std::string("busy")};
    check(child.launch(myself, busy), "could not start camera result fixture");
    wait_child(child);
    check(child.take_exit() == camera_exit_code(CameraResult::busy), "busy status was not returned");
    check(child.fd() == -1, "completed worker left a resident event source");

    std::array slow{std::string("slow")};
    check(child.launch(myself, slow), "could not start slow camera fixture");
    check(!child.launch(myself, busy), "second capture overlapped the running worker");
    child.cancel();
    wait_child(child);
    check(!child.take_exit() && child.fd() == -1, "canceled worker published a result or leaked its descriptor");
    check(child.launch(myself, busy), "new action could not start after cancellation");
    wait_child(child);
    check(child.take_exit() == camera_exit_code(CameraResult::busy), "later action got the canceled result");
}
