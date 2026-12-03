#pragma once
#include "camera_presence.hpp"
#include <memory>

namespace pressense {
class MacCameraProbe final : public CameraProbe {
public:
    MacCameraProbe();
    ~MacCameraProbe() override;
    VerifierCapabilities capabilities() const override {
        return {"apple-vision", VerifierConsent::platform_prompt, true, true};
    }
    bool start(std::string_view device, unsigned sensitivity) override;
    std::optional<CameraResult> take_result() override;
    void cancel() override;
    void on_ready(std::function<void()> callback);
private:
    struct State;
    std::shared_ptr<State> state_;
};
int camera_list();
int camera_permission();
CameraResult camera_test(std::string_view device, unsigned sensitivity);
CameraResult camera_snapshot(std::string_view device, unsigned sensitivity);
}
