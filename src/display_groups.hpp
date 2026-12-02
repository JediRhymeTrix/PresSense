#pragma once

#include "presence_actions.hpp"

#include <functional>
#include <memory>
#include <vector>

namespace pressense {

struct DisplayBinding {
    std::string id;
    std::filesystem::path group_profile;
    std::filesystem::path display_profile;
};

std::vector<DisplayBinding> read_display_groups(const std::filesystem::path& path);
Config display_config(const DisplayBinding& binding, Config defaults, bool force_reduced_motion);

class DisplayFleet {
public:
    using OpenDisplay = std::function<std::unique_ptr<Display>(const char*)>;

    DisplayFleet(Config defaults, Display& primary, std::vector<DisplayBinding> bindings,
                 const OpenDisplay& open, bool force_reduced_motion = false,
                 PresenceActions* actions = nullptr);

    void reconfigure(Millis now, Config defaults, bool force_reduced_motion);
    void observe(Millis now, const Sample& sample);
    void tick(Millis now);
    void reset(Millis now, Reason reason);
    void pause(Millis now, bool value);
    std::optional<Millis> deadline() const;
    bool display_ok() const;
    bool paused() const { return primary_.paused(); }
    const Presence& presence() const { return primary_.presence(); }

private:
    struct Output {
        DisplayBinding binding;
        std::unique_ptr<Display> display;
        Agent engine;
    };

    void update_actions(Millis now);

    Agent primary_;
    PresenceActions* actions_;
    std::vector<Output> outputs_;
};

} // namespace pressense
