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
    start_desktop_io(bridge);
    Sample sample;
    sample.motion[2] = 82;
    const auto start = std::chrono::steady_clock::now();
    while (!bridge->stopping()) {
        const auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - start).count();
        const auto ms = static_cast<Millis>(elapsed);
        agent.observe(ms, sample);
        bridge->frame(ms, agent, sample);
        std::this_thread::sleep_for(25ms);
    }
}
