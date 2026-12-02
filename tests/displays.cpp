#include "display_groups.hpp"
#include "session.hpp"

#include <cstdlib>
#include <iostream>
#include <source_location>

namespace {

using namespace pressense;

void check(bool ok, std::source_location where = std::source_location::current()) {
    if (!ok) {
        std::cerr << where.file_name() << ':' << where.line() << " check failed\n";
        std::exit(EXIT_FAILURE);
    }
}

class DryDisplay final : public Display {
    bool shade(Shade) override { return true; }
};

class MockDisplay final : public Display {
public:
    bool shade(Shade value) override {
        if (!available && value.opacity > 0) {
            ++rejected;
            return false;
        }
        current = value.opacity;
        return true;
    }

    bool available = true;
    int current = 0;
    int rejected = 0;
};

void independent_outputs(const std::filesystem::path& fixtures) {
    Config defaults;
    defaults.absence_ms = 1000;
    defaults.return_ms = 0;
    defaults.stale_ms = 900;
    defaults.fade_ms = 200;
    const auto bindings = read_display_groups(fixtures / "displays.groups");
    check(bindings.size() == 3);
    check(bindings[1].id == R"(\\?\DISPLAY#SECOND)");
    const auto first = display_config(bindings[0], defaults, false);
    const auto second = display_config(bindings[1], defaults, false);
    const auto hdr = display_config(bindings[2], defaults, true);
    check(first.opacity == 29 && first.fade_ms == 400 && first.absence_ms == 1000);
    check(second.opacity == 52 && second.fade_ms == 200);
    check(hdr.opacity == 65 && hdr.reduced_motion);

    try {
        (void)read_display_groups(fixtures / "duplicate.groups");
        check(false);
    } catch (const std::runtime_error&) {}

    DryDisplay dry;
    std::vector<MockDisplay*> outputs;
    std::vector<std::string> selected;
    DisplayFleet fleet(defaults, dry, bindings, [&](const char* id) {
        auto output = std::make_unique<MockDisplay>();
        output->available = std::string_view(id) != "HDR-ID";
        selected.emplace_back(id);
        outputs.push_back(output.get());
        return output;
    });
    check(selected.size() == 3 && selected.front() == "First-ID");

    Sample present;
    present.motion[2] = 90;
    const auto leave = [&](Millis now) {
        fleet.observe(now, present);
        fleet.observe(now + 20, {});
        fleet.observe(now + 500, {});
        fleet.observe(now + 1020, {});
        fleet.tick(now + 1120);
    };
    leave(0);
    check(outputs[0]->current > 0 && outputs[0]->current < 29);
    check(outputs[1]->current > outputs[0]->current && outputs[1]->current < 52);
    check(outputs[2]->current == 0 && outputs[2]->rejected == 1 && !fleet.display_ok());
    fleet.observe(1150, present);
    check(outputs[0]->current == 0 && outputs[1]->current == 0);
    fleet.tick(1450);
    check(outputs[0]->current == 0 && outputs[1]->current == 0);

    outputs[0]->available = false;
    fleet.reset(1500, Reason::display_changed);
    leave(1550);
    check(outputs[0]->current == 0 && outputs[0]->rejected == 1);
    check(outputs[1]->current > 0);
    SensorSession sensor(fleet);
    const auto generation = sensor.connect(2671);
    check(outputs[1]->current == 0);
    sensor.disconnect(2680);
    check(!fleet.deadline() && !sensor.decode(generation, 0xf4));
    outputs[0]->available = true;
    check(sensor.connect(2750) != generation);
    check(outputs[0]->current == 0 && outputs[1]->current == 0);
    leave(2900);
    check(outputs[0]->current > 0 && outputs[1]->current > 0);
    fleet.pause(4021, true);
    check(outputs[0]->current == 0 && outputs[1]->current == 0 && !fleet.deadline());
}

} // namespace

int main(int argc, char** argv) {
    check(argc == 2);
    independent_outputs(argv[1]);
}
