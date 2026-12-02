#include "display_groups.hpp"

#include <algorithm>
#include <cctype>
#include <fstream>
#include <sstream>
#include <stdexcept>
#include <unordered_map>
#include <unordered_set>

namespace pressense {
namespace {

std::string identity_key(std::string id) {
    for (auto& byte : id) {
        byte = static_cast<char>(std::tolower(static_cast<unsigned char>(byte)));
    }
    return id;
}

std::string field(std::istringstream& input) {
    std::string value;
    input >> std::ws;
    if (input.get() != '"' || !std::getline(input, value, '"') || input.eof() || value.empty()) {
        throw std::runtime_error("expected a nonempty double-quoted field");
    }
    if (std::any_of(value.begin(), value.end(), [](unsigned char c) { return c < 32 || c == 127; })) {
        throw std::runtime_error("control characters are not allowed");
    }
    return value;
}

Config system_motion(Config config, bool force) {
    config.reduced_motion = config.reduced_motion || force;
    return config;
}

} // namespace

std::vector<DisplayBinding> read_display_groups(const std::filesystem::path& path) {
    if (!std::filesystem::is_regular_file(path) || std::filesystem::file_size(path) > 32 * 1024) {
        throw std::runtime_error("display groups require a regular file of at most 32 KiB");
    }
    std::ifstream file(path);
    if (!file) throw std::runtime_error("cannot open display groups");
    const auto profile_path = [&](const std::string& field) {
        return field == "-" ? std::filesystem::path{} : path.parent_path() / std::filesystem::path(field);
    };
    std::unordered_map<std::string, std::filesystem::path> groups;
    std::unordered_set<std::string> selected;
    std::vector<DisplayBinding> bindings;
    std::array<char, 1025> raw{};
    unsigned number = 0;
    while (file.getline(raw.data(), raw.size())) {
        ++number;
        const auto length = static_cast<std::size_t>(file.gcount()) - (file.eof() ? 0 : 1);
        std::istringstream input(std::string(raw.data(), length));
        std::string kind;
        if (!(input >> kind) || kind.starts_with('#')) continue;
        try {
            if (kind == "group") {
                auto name = field(input);
                auto profile = profile_path(field(input));
                if (name == "-" || groups.size() == 16 || !groups.emplace(std::move(name), std::move(profile)).second) {
                    throw std::runtime_error("expected a unique group name with at most 16 groups");
                }
            } else if (kind == "display") {
                auto id = field(input);
                const auto group = field(input);
                auto profile = profile_path(field(input));
                const auto member = groups.find(group);
                if (id == "-" || bindings.size() == 16 || !selected.insert(identity_key(id)).second ||
                    (group != "-" && member == groups.end())) {
                    throw std::runtime_error("expected a unique display ID and a group declared above");
                }
                const auto inherited = member == groups.end() ? std::filesystem::path{} : member->second;
                bindings.push_back({std::move(id), inherited, std::move(profile)});
            } else {
                throw std::runtime_error("expected group or display");
            }
            input >> std::ws;
            if (!input.eof()) throw std::runtime_error("unexpected fields after assignment");
        } catch (const std::runtime_error& error) {
            throw std::runtime_error("display groups line " + std::to_string(number) + ": " + error.what());
        }
    }
    if (!file.eof() || file.bad()) throw std::runtime_error("display group line exceeds 1024 characters or cannot be read");
    if (bindings.empty()) throw std::runtime_error("select at least one explicit display");
    return bindings;
}

Config display_config(const DisplayBinding& binding, Config config, bool force_reduced_motion) {
    const auto power = config.power;
    const auto apply = [&](const std::filesystem::path& path) {
        if (path.empty()) return;
        config = read_config(path, config);
        if (config.power != power) throw std::runtime_error("configure presence power actions only in the global profile");
    };
    apply(binding.group_profile);
    apply(binding.display_profile);
    return system_motion(config, force_reduced_motion);
}

DisplayFleet::DisplayFleet(Config defaults, Display& primary, std::vector<DisplayBinding> bindings,
                           const OpenDisplay& open, bool force_reduced_motion, PresenceActions* actions)
    : primary_(system_motion(defaults, force_reduced_motion), primary), actions_(actions) {
    outputs_.reserve(bindings.size());
    for (auto& binding : bindings) {
        const auto config = display_config(binding, defaults, force_reduced_motion);
        auto display = open(binding.id.c_str());
        if (!display) throw std::runtime_error("display factory returned no display");
        auto engine = Agent(config, *display);
        outputs_.push_back({std::move(binding), std::move(display), std::move(engine)});
    }
}

void DisplayFleet::reconfigure(Millis now, Config defaults, bool force_reduced_motion) {
    std::vector<Config> profiles;
    profiles.reserve(outputs_.size());
    for (const auto& output : outputs_) {
        profiles.push_back(display_config(output.binding, defaults, force_reduced_motion));
    }
    if (actions_) actions_->configure(defaults.power);
    primary_.reconfigure(now, system_motion(defaults, force_reduced_motion));
    for (std::size_t index = 0; index < outputs_.size(); ++index) {
        outputs_[index].engine.reconfigure(now, profiles[index]);
    }
}

void DisplayFleet::observe(Millis now, const Sample& sample) {
    primary_.observe(now, sample);
    update_actions(now);
    for (auto& output : outputs_) output.engine.observe(now, sample);
}

void DisplayFleet::tick(Millis now) {
    primary_.tick(now);
    update_actions(now);
    for (auto& output : outputs_) output.engine.tick(now);
}

void DisplayFleet::reset(Millis now, Reason reason) {
    primary_.reset(now, reason);
    update_actions(now);
    for (auto& output : outputs_) output.engine.reset(now, reason);
}

void DisplayFleet::pause(Millis now, bool value) {
    primary_.pause(now, value);
    update_actions(now);
    for (auto& output : outputs_) output.engine.pause(now, value);
}

void DisplayFleet::update_actions(Millis now) {
    if (actions_) actions_->update(now, presence().state(), presence().has_return_evidence());
}

std::optional<Millis> DisplayFleet::deadline() const {
    auto result = primary_.deadline();
    if (actions_) {
        const auto next = actions_->deadline();
        if (next && (!result || *next < *result)) result = next;
    }
    for (const auto& output : outputs_) {
        const auto next = output.engine.deadline();
        if (next && (!result || *next < *result)) result = next;
    }
    return result;
}

bool DisplayFleet::display_ok() const {
    return primary_.display_ok() && std::all_of(outputs_.begin(), outputs_.end(), [](const auto& output) {
        return output.engine.display_ok();
    });
}

} // namespace pressense
