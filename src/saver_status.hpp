#pragma once

#include <optional>
#include <string_view>

namespace pressense {

struct SaverStatus {
    std::optional<bool> enabled;
    std::optional<bool> running;
    std::optional<bool> secure_resume;
};

enum class SaverSession { unavailable, locked, unlocked };

inline std::string_view saver_resume_guidance(const SaverStatus& status, SaverSession session) {
    if (status.running == true)
        return "Saver still active. Use a real key or mouse. Windows handles any sign-in.";
    if (session == SaverSession::locked)
        return "Session locked. Use Windows sign-in.";
    if (!status.running || session == SaverSession::unavailable)
        return "Resume state unknown. Use normal Windows input and sign-in.";
    if (status.enabled == false)
        return "Windows screen saving is disabled.";
    return "No running saver reported. Session currently unlocked. Windows controls sign-in.";
}

// Attended QA only. A request is never proof of a running saver or of panel power.
// A paired return may request display power once, never dismissal or authentication.
class SaverTrial {
public:
    template<class Backend>
    bool away(Backend& os, bool consent) {
        if (!consent || pending_ || os.session() != SaverSession::unlocked) return false;
        const auto state = os.status();
        if (state.enabled != true || state.running != false || !state.secure_resume.has_value())
            return false;
        pending_ = os.request_start(*state.secure_resume);
        return pending_;
    }

    template<class Backend>
    bool returned(Backend& os) {
        if (!pending_) return false;
        pending_ = false;
        return os.session() != SaverSession::unavailable && os.request_power_on();
    }

private:
    bool pending_ = false;
};

} // namespace pressense
