#pragma once

#include <optional>
#include <string_view>

namespace pressense {

struct SaverStatus {
    std::optional<bool> enabled;
    std::optional<bool> running;
    std::optional<bool> secure_resume;
};

// SPI reports window-station state. It cannot attribute a saver to a launch
// request. Keep this decision read-only, with no window or process target.
enum class SaverDisposition { unknown, normal_input, windows_resume, inactive, disabled };

inline SaverDisposition saver_disposition(const SaverStatus& status, bool active_unlocked) {
    if (!status.running) return SaverDisposition::unknown;
    if (*status.running) {
        if (!active_unlocked || status.secure_resume != false) return SaverDisposition::windows_resume;
        return SaverDisposition::normal_input;
    }
    if (!active_unlocked) return SaverDisposition::windows_resume;
    if (status.enabled == false) return SaverDisposition::disabled;
    return SaverDisposition::inactive;
}

inline std::string_view saver_resume_guidance(const SaverStatus& status, bool active_unlocked) {
    switch (saver_disposition(status, active_unlocked)) {
    case SaverDisposition::normal_input:
        return "Saver active. Use a real key or mouse to dismiss it. Windows controls sign-in.";
    case SaverDisposition::windows_resume:
        return "Use normal Windows input and sign in if prompted. PresSense cannot unlock Windows.";
    case SaverDisposition::inactive:
        return "Windows reports no running saver. Panel illumination is unverified.";
    case SaverDisposition::disabled:
        return "Windows screen saving is disabled.";
    case SaverDisposition::unknown:
        return "Screen saver state unavailable. Use normal Windows input and sign-in.";
    }
    return "Use normal Windows input and sign-in.";
}

} // namespace pressense
