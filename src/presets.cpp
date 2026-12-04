#include "presence.hpp"

#include <charconv>
#include <cstdio>
#include <iostream>
#include <sstream>
#include <stdexcept>
#include <string>

#ifndef _WIN32
#include <fcntl.h>
#include <unistd.h>
#endif

namespace {

using namespace pressense;

std::string read_value() {
    std::array<char, 128> input{};
    if (!std::cin.getline(input.data(), input.size())) {
        throw std::runtime_error("preset editor input ended or was too long");
    }
    return input.data();
}

int prompt_integer(const char* label, int current, int minimum, int maximum) {
    std::cout << label << " [" << current << "] " << std::flush;
    const auto line = read_value();
    if (line.empty()) return current;
    int value = 0;
    const auto parsed = std::from_chars(line.data(), line.data() + line.size(), value);
    if (parsed.ec != std::errc{} || parsed.ptr != line.data() + line.size()) {
        throw std::runtime_error("enter a whole number");
    }
    return std::clamp(value, minimum, maximum);
}

void values(std::ostream& out, const auto& array) {
    for (std::size_t index = 0; index < array.size(); ++index) {
        if (index) out << ',';
        out << array[index];
    }
    out << '\n';
}

void config_text(std::ostream& out, const Config& config) {
    out << "# PresSense profile\nmotion=";
    values(out, config.motion);
    out << "still=";
    values(out, config.still);
    out << "absence_ms=" << config.absence_ms << "\nreturn_ms=" << config.return_ms
        << "\nstale_ms=" << config.stale_ms << "\nhysteresis=" << config.hysteresis
        << "\nopacity=" << config.opacity
        << "\ntarget=" << (config.target == Target::fixed ? "fixed" : "distance")
        << "\ndistance_near_gate=" << config.distance_near_gate
        << "\ndistance_far_gate=" << config.distance_far_gate
        << "\ndistance_opacity=" << config.distance_opacity
        << "\ndistance_debounce_ms=" << config.distance_debounce_ms
        << "\npreset_schema=1\nanimation=" << name(config.animation)
        << "\nfade_ms=" << config.fade_ms << "\neffect_intensity=" << config.effect_intensity
        << "\neffect_black_point=" << config.effect_black_point
        << "\nreduced_motion=" << (config.reduced_motion ? "true" : "false")
        << "\neffect_curve=";
    values(out, config.effect_curve);
    out << "keep_awake_display=" << (config.power.display ? "true" : "false")
        << "\nkeep_awake_system=" << (config.power.system ? "true" : "false")
        << "\nlinux_experimental_dpms=" << (config.linux_experimental_dpms ? "true" : "false")
        << "\naway_action=" << (config.away_action == AwayAction::sleep ? "sleep" : "os_idle")
        << "\nwake_route_port=" << config.wake_route_port
        << "\ncamera_master=" << (config.camera.master ? "true" : "false")
        << "\ncamera_device=" << config.camera.device
        << "\ncamera_pre_sleep=" << (config.camera.before_sleep ? "true" : "false")
        << "\ncamera_pre_wake=" << (config.camera.before_wake ? "true" : "false")
        << "\ncamera_sleep_sensitivity=" << config.camera.sleep_sensitivity
        << "\ncamera_wake_sensitivity=" << config.camera.wake_sensitivity
        << "\nauto_lock_ms=" << config.power.lock_ms << '\n';
}

void write_new(const char* path, const Config& config) {
    std::ostringstream rendered;
    config_text(rendered, config);
    const auto bytes = rendered.str();
    std::FILE* file = nullptr;
#ifdef _MSC_VER
    if (fopen_s(&file, path, "wbx") != 0) file = nullptr;
#elif defined(_WIN32)
    file = std::fopen(path, "wbx");
#else
    const int fd = open(path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    if (fd >= 0) {
        file = fdopen(fd, "wb");
        if (!file) {
            close(fd);
            std::remove(path);
        }
    }
#endif
    if (!file) throw std::runtime_error("could not create the new preset file (it may already exist)");
    const auto count = std::fwrite(bytes.data(), 1, bytes.size(), file);
    const auto closed = std::fclose(file);
    if (count != bytes.size() || closed != 0) {
        std::remove(path);
        throw std::runtime_error("could not finish saving the new preset");
    }
}

void preview_one(const Config& config, int progress) {
    const auto effect = config.reduced_motion || config.fade_ms == 0 ? Animation::instant :
                                                                      config.animation;
    const auto shade = animation_frame(effect, 0, config.opacity, progress,
        config.effect_intensity, config.effect_black_point, config.effect_curve);
    const auto mask = animation_mask(shade.pattern, shade.coverage);
    constexpr std::string_view levels = " .:-=+*#%@";
    std::cout << progress / 10 << "% through transition, opacity " << shade.opacity << "%\n";
    for (int row = 0; row < mask_rows; row += 2) {
        for (int col = 0; col < mask_columns; ++col) {
            const auto covered = mask[static_cast<std::size_t>(row * mask_columns + col)];
            const auto base = 2 + col * 7 / mask_columns;
            const auto level = covered ? base * (100 - shade.opacity) / 100 : base;
            std::cout << levels[static_cast<std::size_t>(level)];
        }
        std::cout << '\n';
    }
}

void preview_all(const Config& config) {
    std::cout << "Preview of a synthetic gray ramp. No monitor settings are changed.\n";
    for (int progress : {0, 250, 500, 750, 1000}) preview_one(config, progress);
}

} // namespace

int preview_preset(const char* profile) {
    preview_all(read_config(profile));
    return 0;
}

int preview_strip(const char* profile) {
    const auto config = read_config(profile);
    for (int progress = 0; progress <= 1000; progress += 50) preview_one(config, progress);
    return 0;
}

int edit_preset(const char* profile, const char* output) {
    auto config = read_config(profile);
    std::cout << "PresSense animation presets\n";
    for (std::size_t index = 0; index < animation_names.size(); ++index) {
        std::cout << index + 1 << "  " << animation_names[index] << '\n';
    }
    const auto choice = prompt_integer("Animation", static_cast<int>(config.animation) + 1,
                                       1, static_cast<int>(animation_names.size()));
    config.animation = static_cast<Animation>(choice - 1);
    config.effect_intensity = prompt_integer("Effect intensity (0-100)", config.effect_intensity, 0, 100);
    config.effect_black_point = prompt_integer("Effect black point (0-35)", config.effect_black_point, 0, 35);
    config.fade_ms = static_cast<Millis>(prompt_integer("Duration in ms (0-10000)",
                                         static_cast<int>(config.fade_ms), 0, 10000));
    config.reduced_motion = prompt_integer("Reduced motion (0 off, 1 on)",
                                           config.reduced_motion ? 1 : 0, 0, 1) != 0;
    std::cout << "Curve at 0/25/50/75/100% in thousandths [";
    for (std::size_t i = 0; i < config.effect_curve.size(); ++i) {
        if (i) std::cout << ',';
        std::cout << config.effect_curve[i];
    }
    std::cout << "] " << std::flush;
    const auto curve = read_value();
    if (!curve.empty()) config.effect_curve = parse_effect_curve(curve);
    preview_all(config);
    if (output) {
        std::cout << "Save a new profile? [y/N] " << std::flush;
        if (const auto answer = read_value(); answer == "y" || answer == "Y") {
            write_new(output, config);
            std::cout << "Profile saved.\n";
        }
    } else {
        std::cout << "\nProfile settings\n";
        config_text(std::cout, config);
    }
    return 0;
}
