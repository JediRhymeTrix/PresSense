#pragma once

#include "camera_presence.hpp"

#include <windows.h>

namespace pressense {

class WindowsCameraProbe final : public CameraProbe {
public:
    ~WindowsCameraProbe() override { cancel(); }
    VerifierCapabilities capabilities() const override;
    bool start(std::string_view device, unsigned sensitivity) override;
    std::optional<CameraResult> take_result() override;
    void cancel() override;
    HANDLE signal() const { return process_; }

private:
    HANDLE job_ = nullptr;
    HANDLE process_ = nullptr;
};

int camera_list();
int camera_self_test();
int camera_status();
int camera_permission();
CameraResult camera_test(std::string_view device, unsigned sensitivity, unsigned wake);

} // namespace pressense
