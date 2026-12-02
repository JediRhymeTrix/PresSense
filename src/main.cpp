#include "session.hpp"

#include <charconv>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>

#if defined(_WIN32) || defined(__APPLE__)
int live(const char* port, const char* config, const char* monitor);
int monitors();
#endif
#ifdef _WIN32
int probe_monitor(const char* monitor);
#endif

int preview_preset(const char* profile);
int edit_preset(const char* profile, const char* output);

namespace {

using namespace pressense;

class MockDisplay : public Display {
public:
    bool shade(Shade shade) override {
        if (record_steps || shade.opacity == 0 || shade.opacity == ceiling) {
            std::cout << now << " shade=" << shade.opacity;
            if (shade.coverage != 1000) std::cout << " coverage=" << shade.coverage;
            std::cout << '\n';
        }
        return true;
    }

    Millis now = 0;
    int ceiling = 0;
    bool record_steps = false;
};

void trace(Millis now, const Presence& presence, State before) {
    if (presence.state() != before) {
        std::cout << now << " state=" << name(presence.state())
                  << " reason=" << name(presence.reason()) << '\n';
    }
}

int replay(const char* path, Config config, bool record_steps) {
    std::ifstream file(path);
    if (!file) throw std::runtime_error("cannot open replay");

    MockDisplay display;
    display.ceiling = config.opacity;
    display.record_steps = record_steps;
    Agent agent(config, display);
    SensorSession sensor(agent);
    auto generation = sensor.connect(0);
    std::array<char, 2049> buffer{};
    std::size_t line = 0;
    constexpr Millis max_time = 86'400'000;
    while (file.getline(buffer.data(), buffer.size())) {
        ++line;
        const auto length = static_cast<std::size_t>(file.gcount()) - (file.eof() ? 0 : 1);
        auto data = std::string_view(buffer.data(), length);
        if (data.empty() || data.starts_with('#')) continue;
        if (data.ends_with('\r')) data.remove_suffix(1);
        if (data.empty()) continue;

        const auto split = data.find(' ');
        Millis time = 0;
        const auto malformed = [&] {
            return std::runtime_error("invalid replay input on line " + std::to_string(line));
        };
        if (split == data.npos) throw malformed();
        const auto result = std::from_chars(data.data(), data.data() + split, time);
        if (result.ec != std::errc{} || result.ptr != data.data() + split ||
            time < display.now || time > max_time) throw malformed();

        const auto event = data.substr(split + 1);
        while (const auto deadline = agent.deadline()) {
            if (*deadline >= time) break;
            const auto before = agent.presence().state();
            display.now = *deadline;
            agent.tick(display.now);
            trace(display.now, agent.presence(), before);
        }
        display.now = time;
        const auto before = agent.presence().state();
        if (event == "tick") {
            agent.tick(time);
        } else if (event == "disconnect") {
            sensor.disconnect(time);
        } else if (event == "connect") {
            generation = sensor.connect(time);
        } else if (event == "pause" || event == "resume") {
            sensor.flush();
            agent.pause(time, event == "pause");
        } else {
            if (event.empty() || event.size() % 2 != 0) throw malformed();
            for (std::size_t i = 0; i < event.size(); i += 2) {
                unsigned byte = 0;
                const auto end = event.data() + i + 2;
                const auto parsed = std::from_chars(event.data() + i, end, byte, 16);
                if (parsed.ec != std::errc{} || parsed.ptr != end) throw malformed();
                if (const auto sample = sensor.decode(generation, static_cast<std::uint8_t>(byte))) {
                    const auto prior = agent.presence().state();
                    agent.observe(time, *sample);
                    trace(time, agent.presence(), prior);
                }
            }
            const auto prior = agent.presence().state();
            agent.tick(time);
            trace(time, agent.presence(), prior);
            continue;
        }
        trace(time, agent.presence(), before);
    }
    if (!file.eof() || file.bad()) throw std::runtime_error("replay line too long or stream read failed");
    const auto before = agent.presence().state();
    agent.reset(display.now, Reason::finished);
    trace(display.now, agent.presence(), before);
    return 0;
}

void usage() {
    std::cout <<
        "PresSense\n"
        "  pressense replay FILE [CONFIG] [--trace-fade]\n"
        "  pressense presets CONFIG [NEW_CONFIG]\n"
        "  pressense preview CONFIG\n"
#ifdef _WIN32
        "  pressense monitors\n"
        "  pressense probe MONITOR_PATH\n"
        "  pressense live COMn CONFIG [--overlay MONITOR_PATH]\n"
#elif defined(__APPLE__)
        "  pressense monitors\n"
        "  pressense live auto|/dev/cu.PORT CONFIG [--overlay DISPLAY_UUID]\n"
#endif
        "  pressense --help\n";
}

} // namespace

int main(int argc, char** argv) {
    using namespace std::literals;
    try {
        if (argc == 2 && argv[1] == "--help"sv) {
            usage();
            return 0;
        }
        if ((argc == 3 || argc == 4) && argv[1] == "presets"sv) {
            return edit_preset(argv[2], argc == 4 ? argv[3] : nullptr);
        }
        if (argc == 3 && argv[1] == "preview"sv) return preview_preset(argv[2]);
        if (argc >= 3 && argc <= 5 && argv[1] == "replay"sv) {
            const bool detailed = argv[argc - 1] == "--trace-fade"sv;
            const auto fields = argc - (detailed ? 1 : 0);
            if (fields == 3 || fields == 4) {
                const auto config = fields == 4 ? read_config(argv[3]) : Config{};
                return replay(argv[2], config, detailed);
            }
        }
#ifdef _WIN32
        if (argc == 3 && argv[1] == "probe"sv) return probe_monitor(argv[2]);
#endif
#if defined(_WIN32) || defined(__APPLE__)
        if (argc == 2 && argv[1] == "monitors"sv) return monitors();
        if ((argc == 4 || (argc == 6 && argv[4] == "--overlay"sv)) && argv[1] == "live"sv) {
            return live(argv[2], argv[3], argc == 6 ? argv[5] : nullptr);
        }
#endif
        usage();
        return 2;
    } catch (const std::exception& error) {
        std::cerr << "pressense: " << error.what() << '\n';
        return 1;
    }
}
