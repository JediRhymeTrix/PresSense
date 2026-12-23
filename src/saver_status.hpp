#pragma once

#include <optional>
#include <string_view>

namespace pressense {

struct SaverStatus {
    std::optional<bool> enabled;
    std::optional<bool> running;
    std::optional<bool> secure_resume;
};

inline std::string_view saver_resume_guidance(const SaverStatus& status, bool active_unlocked) {
    if (!status.enabled || !status.running || !status.secure_resume)
        return "Screen saver state or policy unavailable. Use normal Windows input and sign-in.";
    if (!active_unlocked || *status.secure_resume)
        return "Windows owns sign-in after normal dismissal.";
    if (!*status.enabled && !*status.running)
        return "Windows screen saving is disabled.";
    return "Normal dismissal can return to the desktop while Windows stays unlocked.";
}

} // namespace pressense
