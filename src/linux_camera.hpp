#pragma once

#include "camera_presence.hpp"

#include <filesystem>
#include <span>
#include <sys/types.h>

namespace pressense {

// Linux equivalent of the Windows Job and macOS NSTask worker lifecycle.
// Poll the child descriptor alongside the host's other event sources.
class LinuxCameraChild {
public:
    ~LinuxCameraChild();
    LinuxCameraChild() = default;
    LinuxCameraChild(const LinuxCameraChild&) = delete;
    LinuxCameraChild& operator=(const LinuxCameraChild&) = delete;

    bool launch(const std::filesystem::path& path, std::span<std::string> command, bool output = false);
    int fd() const { return ready_; }
    std::optional<int> take_exit();
    void cancel();
    void reap_canceled();

private:
    pid_t pid_ = -1;
    int ready_ = -1;
    bool canceled_ = false;
};

class LinuxCameraProbe final : public CameraProbe {
public:
    LinuxCameraProbe();
    VerifierCapabilities capabilities() const override;
    bool start(std::string_view device, unsigned sensitivity) override;
    std::optional<CameraResult> take_result() override;
    void cancel() override;

    int fd() const { return child_.fd(); }
    void reap_canceled() { child_.reap_canceled(); }

private:
    std::filesystem::path worker_;
    LinuxCameraChild child_;
    bool available_ = false;
};

int linux_camera_list();
int linux_camera_status();
int linux_camera_self_test();
CameraResult linux_camera_test(std::string_view device, unsigned sensitivity);

} // namespace pressense
