#include "desktop_bridge.hpp"

#include <chrono>

namespace {
class DryDisplay final : public pressense::Display {
    bool shade(pressense::Shade) override { return true; }
};
}

int main() {
    using namespace pressense;
    using namespace std::chrono_literals;
    auto bridge = std::make_shared<DesktopBridge>(true);
    DryDisplay display;
    Agent agent({}, display);
    bridge->event(0, Link::attached);
    auto control = std::make_shared<std::atomic<char>>('\0');
    bridge->on_control([control](char command) { control->store(command); });
    start_desktop_io(bridge);
    Sample sample;
    sample.motion[2] = 82;
    const auto start = std::chrono::steady_clock::now();
    while (!bridge->stopping()) {
        const auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - start).count();
        const auto ms = static_cast<Millis>(elapsed);
        const auto command = control->exchange('\0');
        if (command == 'P' || command == 'R') {
            agent.pause(ms, command == 'P');
            bridge->event(ms, command == 'P' ? Link::hold : Link::resumed);
        }
        if (command == 'C') bridge->camera(ms, CameraPhase::sleep, CameraResult::dark, 73);
        agent.observe(ms, sample);
        bridge->frame(ms, agent, sample);
        std::this_thread::sleep_for(25ms);
    }
}
