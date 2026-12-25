#pragma once
#include "lab.hpp"
#include "display_groups.hpp"
#include "monitor_input.hpp"
#include "saver_close_episode.hpp"
#include <algorithm>
#include <iomanip>
#include <iostream>
#include <sstream>
#include <stdexcept>
#include <vector>

namespace {
using namespace pressense;

struct Output {
    std::wstring label, source, path;
    bool known_sdr, cloned;
    std::string key;
};

std::vector<Output> active_outputs() {
    const auto mode = lab::get("display","normal");
    if (mode == "absent") return {};
    if (mode == "invalid") throw std::runtime_error("monitor bounds unavailable");
    std::vector<Output> result{
        {L"Studio 39", LR"(\\.\DISPLAY1)", LR"(\\?\DISPLAY#LAB39#001)", mode != "hdr", mode == "cloned", "1"}
    };
    if (mode == "dual") result.push_back({L"Office 27", LR"(\\.\DISPLAY2)", LR"(\\?\DISPLAY#LAB27#002)", true, false, "2"});
    return result;
}

std::wstring parse_monitor_path(const char* argument) {
    std::wstring path;
    for (; *argument != '\0'; ++argument) {
        if (static_cast<unsigned char>(*argument) > 127) {
            throw std::runtime_error("copy the ASCII monitor path from pressense monitors");
        }
        path += static_cast<wchar_t>(*argument);
    }
    if (path.empty()) throw std::runtime_error("empty monitor path");
    return path;
}

Output resolve_monitor(const std::wstring& path, bool require_sdr) {
    const auto outputs = active_outputs();
    const auto matches = [&](const Output& out) { return _wcsicmp(path.c_str(), out.path.c_str()) == 0; };
    const auto match = std::find_if(outputs.begin(), outputs.end(), matches);
    if (match == outputs.end() || match->cloned ||
        std::count_if(outputs.begin(), outputs.end(), matches) != 1) {
        throw std::runtime_error("select one matching, non-cloned monitor");
    }
    if (require_sdr && !match->known_sdr) throw std::runtime_error("overlay requires known SDR mode");
    return *match;
}

bool session_unlocked() { return lab::get("session","unlocked") == "unlocked"; }
bool session_available(bool allow_locked) {
    return session_unlocked() || (allow_locked && lab::get("session") == "locked");
}

bool effect(const std::string& kind, const std::string& value) {
    const auto mode = lab::get("effect","normal");
    lab::log(kind + " " + value + " " + mode);
    if (mode == "failed") return false;
    if (mode == "normal") lab::set(kind, value);
    return true;
}

struct FixtureSaver {
    static SaverStatus status() {
        const auto mode = lab::get("saver","ready");
        if (mode == "invalid") return {};
        return {mode != "disabled" && mode != "absent",
            mode == "running" || mode == "running-secure" || mode == "running-unsupported",
            mode == "secure" || mode == "running-secure"};
    }
    static bool configured() { return lab::get("saver") != "absent" && lab::get("saver") != "invalid"; }
    static bool close_supported() {
        const auto mode = lab::get("saver","ready");
        return mode == "ready" || mode == "running" || mode == "secure" || mode == "running-secure";
    }
    static bool running() { return status().running == true; }
    const ConsoleDisplayPower& console;
    std::span<const std::string> selected;
    SaverCloseContext context() const {
        const auto s = status();
        return {s,session_unlocked(),session_unlocked(),console.supports_wake(selected),s.secure_resume == false};
    }
    std::optional<std::string> find_unique_trusted_configured_saver() const {
        if (!context().eligible() || !close_supported()) return {};
        return lab::get("saver");
    }
    bool revalidate_and_close_once(const std::string& id) const {
        if (!context().eligible() || id != lab::get("saver") || !close_supported()) return false;
        return effect("saver","ready");
    }
    bool start() const {
        const auto ctx = context();
        if (!ctx.all_active_outputs_authorized || !ctx.active_local_unlocked ||
            ctx.status.enabled != true || ctx.status.running != false || !configured()) return false;
        return effect("saver",ctx.status.secure_resume == true ? "running-secure" :
            close_supported() ? "running" : "running-unsupported");
    }
};

class NativePresenceActions final : public ActionBackend, public ConsoleDisplayPower {
public:
    NativePresenceActions(HWND, const bool& inactive) : inactive_(inactive) {}
    bool set(IdleRequest kind, bool enabled) override {
        const auto key = kind == IdleRequest::display ? "display_request" : "system_request";
        return effect(key, enabled ? "on" : "off");
    }
    void allow_software_shade(bool enabled) { shade_hotkey_ = enabled && lab::get("shade_key") != "busy"; }
    bool supports_software_shade() const override { return shade_hotkey_ && !inactive_ && session_unlocked(); }
    bool camera_session_unlocked() const override { return session_unlocked(); }
    bool supports_lock() const override { return true; }
    bool lock_session() override { return effect("session","locked"); }
    bool supports_sleep(std::span<const std::string> selected) const override {
        if (inactive_ || !session_available(true)) return false;
        try {
            const auto outputs = active_outputs();
            if (outputs.size() != selected.size()) return false;
            return std::all_of(outputs.begin(), outputs.end(), [&](const Output& output) {
                if (output.cloned || output.path.empty()) return false;
                return std::count_if(selected.begin(), selected.end(), [&](const std::string& id) {
                    return _wcsicmp(parse_monitor_path(id.c_str()).c_str(), output.path.c_str()) == 0;
                }) == 1 && std::count_if(outputs.begin(), outputs.end(), [&](const Output& other) {
                    return _wcsicmp(output.path.c_str(), other.path.c_str()) == 0;
                }) == 1;
            });
        } catch (const std::exception&) {
            return false;
        }
    }

    bool saver_running() const override { return FixtureSaver::running(); }

    bool saver_close_eligible(std::span<const std::string> selected) const override {
        FixtureSaver saver{*this, selected};
        // Read-only. Discard all handles. Dispatch independently rediscovers the target.
        return saver.find_unique_trusted_configured_saver().has_value();
    }

    bool supports_learned_saver() const override { return true; }

    void start_system_saver(std::span<const std::string> selected) override {
        (void)request_system_saver_start(selected);
    }

    bool request_system_saver_start(std::span<const std::string> selected) override {
        FixtureSaver saver{*this, selected};
        if (saver.running()) return false;
        const bool dispatched = saver.start();
        std::cerr << (dispatched ? "Windows saver start requested.\n" :
                     "Windows saver start refused: policy, scope or configured image unavailable.\n");
        return dispatched;
    }

    void close_system_saver(std::span<const std::string> selected) override {
        (void)request_system_saver_close(selected);
    }

    bool request_system_saver_close(std::span<const std::string> selected) override {
        FixtureSaver saver{*this, selected};
        SaverCloseEpisode episode; // DisplayFleet owns the one attempt per observed episode.
        const auto result = episode.confirmed_return(saver, true);
        std::cerr << (result == SaverCloseResult::dispatched ? "Windows saver close dispatched.\n" :
                     result == SaverCloseResult::failed ? "Windows saver close failed or timed out.\n" :
                     "Windows saver close refused: Wallpaper Engine fullscreen saver could not be verified.\n");
        return result == SaverCloseResult::dispatched;
    }

    bool sleep_displays() override {
        return effect("power","off");
    }
    bool wake_displays() override { return effect("power","on"); }
private:
    const bool& inactive_;
    bool shade_hotkey_ = false;
};

class NativeDisplay : public Display {
public:
    explicit NativeDisplay(const char* path, bool report) : report_(report) {
        if (path) path_ = parse_monitor_path(path);
    }
    ~NativeDisplay() override { if (!key_.empty()) lab::set(key_,"0"); }
    bool shade(Shade value) override {
        if (path_.empty()) return true;
        if (value.opacity == 0) {
            if (!key_.empty()) lab::set(key_,"0");
            return true;
        }
        try {
            key_ = "shade" + resolve_monitor(path_, true).key;
        } catch (const std::exception& error) {
            if (report_) std::cerr << error.what() << '\n';
            return false;
        }
        return effect(key_,std::to_string(value.opacity) + " " + std::to_string(value.coverage)
                      + " " + std::to_string(static_cast<unsigned>(value.pattern)));
    }
private:
    bool report_;
    std::wstring path_;
    std::string key_;
};
}

int monitors() {
    for (const auto& output : active_outputs()) {
        std::wcout << output.label << L"  " << output.source
                   << (output.known_sdr ? L"  SDR  " : L"  advanced color or unknown  ")
                   << (output.cloned ? L"cloned  " : L"") << output.path << L'\n';
    }
    return 0;
}

int monitor_timings() {
    for (const auto& out : active_outputs()) {
        std::wcout << out.source << (out.key == "1" ? L" | 3440x1440 | 144 Hz configured | " :
                                                       L" | 2560x1440 | 60 Hz configured | ")
                   << (out.known_sdr ? L"SDR" : L"Advanced color") << L'\n';
    }
    return 0;
}

int monitor_input(const char* monitor_path, const char* requested, bool cycle) {
    const auto order = cycle ? input_order(requested) : InputOrder{};
    const auto input = requested && !cycle ? input_code(requested) : std::nullopt;
    if (requested && !cycle && !input) throw std::runtime_error("enter a two-digit hexadecimal input value");
    const auto path = parse_monitor_path(monitor_path);
    const auto target = resolve_monitor(path, false);
    const auto key = "input" + target.key;
    const auto mode = lab::get("ddc","normal");
    Sleep(75);
    if (mode == "unavailable") throw std::runtime_error("DDC/CI capabilities unavailable for this display route");
    const auto raw = mode == "malformed" ? "(vcp(60(zz)))" : "(prot(monitor)vcp(10 60(0f 11 12 1b)))";
    const auto codes = advertised_inputs(raw);
    if (std::none_of(codes.begin(), codes.end(), [](bool code) { return code; })) {
        throw std::runtime_error("the monitor did not advertise usable VCP 0x60 input values");
    }

    std::optional<unsigned> raw_input;
    bool wrote = false;
    unsigned reads = 0;
    const auto sample = [&]() -> std::optional<unsigned> {
        Sleep(60);
        ++reads;
        const auto state = lab::get("ddc","normal");
        if (state == "silent" || (wrote && state == "sent") || state == "unavailable") return {};
        if (state == "invalid") return 0xffffu;
        unsigned value = input_code(lab::get(key,"0f")).value_or(0);
        if (state == "unstable" && reads > 1 && !wrote) value = value == 15 ? 17 : 15;
        if (state == "duplicate" || state == "duplicate-unstable") {
            if (state == "duplicate-unstable" && reads > 1) value = value == 15 ? 17 : 15;
            value *= 0x101u;
        }
        return value;
    };
    const auto read = [&] { return read_current_input(codes, raw_input, sample); };
    if (!requested) {
        const auto current = read();
        auto& report = current ? std::cout : std::cerr;
        report << std::hex;
        if (current) {
            report << "Current input: " << (*current < 16 ? "0" : "") << *current;
            if (*raw_input != *current)
                report << " (raw 0x" << std::uppercase << std::setfill('0') << std::setw(4)
                       << *raw_input << std::nouppercase << ", matched twice)";
        } else {
            report << "Switch blocked. ";
            if (raw_input) report << "Invalid or unstable current input 0x" << std::uppercase << std::setfill('0')
                                 << std::setw(4) << *raw_input << std::nouppercase
                                 << ". Check the active input and scan again. Use the monitor controls if this persists.";
            else report << "DDC/CI returned no current input. Check the connection.";
        }
        report << "\nAdvertised VCP 0x60 values:";
        for (std::size_t code = 1; code < codes.size(); ++code) {
            if (codes[code]) report << ' ' << (code < 16 ? "0" : "") << code;
        }
        report << std::dec << '\n';
        return current ? 0 : 1;
    }
    const auto write = [&](std::uint8_t value) {
        const auto active = resolve_monitor(path, false);
        if (active.key != target.key || active.source != target.source)
            throw std::runtime_error("display route changed before the request");
        const auto state = lab::get("ddc","normal");
        if (state == "failed" || state == "unavailable") return false;
        Sleep(90);
        std::ostringstream code;
        code << std::hex << std::setw(2) << std::setfill('0') << static_cast<unsigned>(value);
        wrote = true;
        return effect(key,code.str());
    };
    switch (cycle ? cycle_input(codes, order, read, write) : switch_input(codes, *input, read, write)) {
        case InputSwitch::unchanged: std::cout << "unchanged\n"; return 0;
        case InputSwitch::confirmed: std::cout << "confirmed\n"; return 0;
        case InputSwitch::sent: std::cout << "sent\n"; return 0;
        case InputSwitch::unavailable:
            if (cycle) throw std::runtime_error("check that every saved code is advertised and the current input is stable and in the cycle");
            throw std::runtime_error("input not advertised or current input unavailable");
        case InputSwitch::failed:
            throw std::runtime_error("DDC/CI write was not acknowledged. Check the monitor before retrying");
    }
    throw std::runtime_error("unknown input status");
}

int probe_monitor(const char* monitor_path) {
    (void)resolve_monitor(parse_monitor_path(monitor_path), false);
    Sleep(85);
    const auto mode = lab::get("ddc","normal");
    if (mode == "invalid") throw std::runtime_error("the monitor returned invalid brightness bounds");
    if (mode == "unavailable" || mode == "silent") throw std::runtime_error("reading DDC/CI monitor capabilities");
    std::cout << "DDC/CI brightness minimum=0 current=65 maximum=100\n";
    return 0;
}

int screensaver_status() {
    const auto status = FixtureSaver::status();
    const auto report = [](std::optional<bool> state) {
        return state ? (*state ? "yes" : "no") : "unknown";
    };
    std::cout << "Screen saving enabled: " << report(status.enabled)
              << "\nConfigured saver path: " << (FixtureSaver::configured() ? "yes" : "no")
              << "\nSaver running: " << report(status.running)
              << "\nSecure resume: " << report(status.secure_resume)
              << '\n' << saver_resume_guidance(status, session_unlocked())
              << "\nAutomatic dismissal profile: "
              << (FixtureSaver::close_supported() ? "Wallpaper Engine" : "unsupported")
              << ". Requires a verified fullscreen saver on an unlocked local console, "
                 "non-password policy and authorization for all active displays.\n";
    return status.enabled && status.running && status.secure_resume ? 0 : 1;
}
