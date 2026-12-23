#pragma once

#include "presence_actions.hpp"

#include <functional>
#include <memory>
#include <span>
#include <vector>

namespace pressense {

struct DisplayBinding {
    std::string id;
    std::filesystem::path group_profile;
    std::filesystem::path display_profile;
};

std::vector<DisplayBinding> read_display_groups(const std::filesystem::path& path);
Config display_config(const DisplayBinding& binding, Config defaults, bool force_reduced_motion);

class DisplayPower {
public:
    virtual ~DisplayPower() = default;
    virtual bool healthy() const { return true; }
    virtual bool supports_sleep(std::span<const std::string> selected) const = 0;
    virtual bool sleep_displays() = 0;
    virtual bool wake_displays() = 0;
    virtual bool supports_software_shade() const { return false; }
};

// The platform adapters reject ambiguous identities before calling this helper.
bool all_outputs_selected(std::span<const std::string> active, std::span<const std::string> selected);

class DisplayFleet {
public:
    using OpenDisplay = std::function<std::unique_ptr<Display>(const char*)>;

    DisplayFleet(Config defaults, Display& primary, std::vector<DisplayBinding> bindings,
                 const OpenDisplay& open, bool force_reduced_motion = false,
                 PresenceActions* actions = nullptr, DisplayPower* power = nullptr,
                 const char* primary_id = nullptr, CameraProbe* camera = nullptr,
                 CameraGate::Report camera_report = {});
    ~DisplayFleet();
    DisplayFleet(const DisplayFleet&) = delete;
    DisplayFleet& operator=(const DisplayFleet&) = delete;

    void reconfigure(Millis now, Config defaults, bool force_reduced_motion);
    void observe(Millis now, const Sample& sample);
    void observe_reading(Millis now, const PresenceReading& reading);
    void tick(Millis now);
    void reset(Millis now, Reason reason);
    void pause(Millis now, bool value);
    void session_locked(Millis now, bool value);
    void display_woke();
    void manual_pause(Millis now, bool value);
    void controls(Millis now, const Config& config);
    std::optional<Millis> deadline() const;
    bool display_ok() const;
    bool software_shading() const { return shade_until_.has_value(); }
    void dismiss_software_shade(Millis now);
    bool paused() const { return primary_.paused(); }
    const Presence& presence() const { return primary_.presence(); }

private:
    struct Output {
        DisplayBinding binding;
        std::unique_ptr<Display> display;
        Agent engine;
    };

    bool update_actions(Millis now);
    void update_power(Millis now, bool just_locked = false);
    void stop_effect(Millis now);
    void wake();
    bool sleep_eligible() const;
    bool has_return_evidence() const;
    std::optional<CameraPhase> capturing_phase() const { return camera_.capturing_phase(); }

    Agent primary_;
    PresenceActions* actions_;
    DisplayPower* power_;
    Config defaults_;
    CameraGate camera_;
    std::vector<Output> outputs_;
    std::vector<std::string> selected_;
    bool locked_ = false;
    bool armed_ = false;
    bool attempted_ = false;
    bool pre_sleep_ = false;
    bool suppress_effect_ = false;
    bool sleeping_ = false;
    bool wake_vetoed_ = false;
    bool fallback_ = false;
    bool backend_failed_ = false;
    std::optional<Millis> shade_until_;
};

} // namespace pressense
