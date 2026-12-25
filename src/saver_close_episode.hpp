#pragma once

#include "saver_status.hpp"

namespace pressense {

enum class SaverCloseResult { skipped, refused, unverified_target, failed, dispatched };

struct SaverCloseContext {
    SaverStatus status;
    bool active_local_unlocked = false;
    bool permitted_desktop = false;
    bool all_active_outputs_authorized = false;
    bool nonsecure_policy_confirmed = false;

    bool eligible() const {
        return status.enabled == true && status.running == true &&
               status.secure_resume == false && nonsecure_policy_confirmed &&
               active_local_unlocked && permitted_desktop && all_active_outputs_authorized;
    }
};

// Backend owns the validated desktop and process handles. Dispatch must
// revalidate their identity and enforce a timeout. Dispatch is not dismissal.
class SaverCloseEpisode {
public:
    void begin_episode() { consumed_ = false; }

    template<class Backend>
    SaverCloseResult confirmed_return(Backend& backend, bool presence_confirmed) {
        if (!presence_confirmed || consumed_) return SaverCloseResult::skipped;
        consumed_ = true;
        if (!backend.context().eligible()) return SaverCloseResult::refused;
        auto target = backend.find_unique_trusted_configured_saver();
        if (!target) return SaverCloseResult::unverified_target;
        if (!backend.context().eligible()) return SaverCloseResult::refused;
        return backend.revalidate_and_close_once(*target)
            ? SaverCloseResult::dispatched : SaverCloseResult::failed;
    }

private:
    bool consumed_ = false;
};

} // namespace pressense
