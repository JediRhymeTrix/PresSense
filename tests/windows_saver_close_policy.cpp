#include "windows_saver_close.hpp"
#include <cstdlib>
#include <iostream>

using namespace pressense;

struct Fake {
    SaverCloseContext state{{true, true, false}, true, true, true, true};
    bool target = true;
    bool lock_after_lookup = false;
    bool close_result = true;
    unsigned lookups = 0;
    unsigned sends = 0;
    SaverCloseContext context() const { return state; }
    std::optional<int> find_unique_trusted_configured_saver() {
        ++lookups;
        if (lock_after_lookup) state.active_local_unlocked = false;
        return target ? std::optional{1} : std::nullopt;
    }
    bool revalidate_and_close_once(int) {
        ++sends;
        return close_result;
    }
};

void check(bool condition) { if (!condition) std::abort(); }

int main() {
    const RECT screen{-1920, 0, 2560, 1440};
    const RECT preview{0, 0, 640, 480};
    check(wallpaper_saver::desktop(L"Screen-saver"));
    check(!wallpaper_saver::desktop(L"Default"));
    check(!wallpaper_saver::desktop(L"Winlogon"));
    check(wallpaper_saver::window(L"WindowsScreenSaverClass", true, WS_POPUP, screen, screen));
    check(!wallpaper_saver::window(L"WindowsScreenSaverClass", true, WS_POPUP, preview, screen));
    check(!wallpaper_saver::window(L"WindowsScreenSaverClass", false, WS_POPUP, screen, screen));
    check(!wallpaper_saver::window(L"WindowsScreenSaverClass", true, WS_CHILD, screen, screen));
    check(!wallpaper_saver::window(L"WallpaperEnginePreview", true, WS_POPUP, screen, screen));
    WindowsSaverClose adapter(nullptr, nullptr);
    SaverCloseEpisode production;
    check(production.confirmed_return(adapter, false) == SaverCloseResult::skipped);
    check(production.confirmed_return(adapter, true) == SaverCloseResult::refused);
    Fake external;
    SaverCloseEpisode episode;
    check(episode.confirmed_return(external, false) == SaverCloseResult::skipped);
    check(external.lookups == 0 && external.sends == 0);
    check(episode.confirmed_return(external, true) == SaverCloseResult::dispatched);
    check(episode.confirmed_return(external, true) == SaverCloseResult::skipped);
    check(external.sends == 1);

    for (unsigned scenario = 0; scenario < 8; ++scenario) {
        Fake backend;
        switch (scenario) {
        case 0: backend.state.status.secure_resume = true; break;
        case 1: backend.state.active_local_unlocked = false; break;
        case 2: backend.state.permitted_desktop = false; break;
        case 3: backend.state.all_active_outputs_authorized = false; break;
        case 4: backend.state.nonsecure_policy_confirmed = false; break;
        case 5: backend.state.status.running.reset(); break;
        case 6: backend.lock_after_lookup = true; break;
        case 7: backend.target = false; break;
        }
        episode.begin_episode();
        check(episode.confirmed_return(backend, true) ==
              (scenario == 7 ? SaverCloseResult::unverified_target : SaverCloseResult::refused));
        check(backend.sends == 0);
    }
    Fake timeout;
    timeout.close_result = false;
    episode.begin_episode();
    check(episode.confirmed_return(timeout, true) == SaverCloseResult::failed);
    check(episode.confirmed_return(timeout, true) == SaverCloseResult::skipped);
    check(timeout.sends == 1);
    std::cout << "11 fake scenarios, 8 saver profile checks and production no-scope refusal passed\n";
}
