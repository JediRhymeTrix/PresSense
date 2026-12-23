// Standalone attended bench only. Never build into the product or run in CI.
#include "windows_saver.hpp"
#include <iostream>
#include <string>

namespace {
using namespace pressense;

struct ConsoleTrial {
    HWND window;

    SaverSession session() const {
        DWORD id = 0;
        if (!ProcessIdToSessionId(GetCurrentProcessId(), &id) ||
            id == 0 || id == 0xffffffffu || id != WTSGetActiveConsoleSessionId())
            return SaverSession::unavailable;
        return windows_saver_session();
    }

    SaverStatus status() const { return windows_saver_status(); }

    bool request_start(bool secure) const {
        // Ask Windows to select the saver. Never launch a .scr or change settings.
        if (session() != SaverSession::unlocked) return false;
        const auto current = status();
        if (current.enabled != true || current.running != false || current.secure_resume != secure)
            return false;
        (void)DefWindowProcW(window, WM_SYSCOMMAND, SC_SCREENSAVE | (secure ? SCF_ISSECURE : 0), 0);
        return true; // Dispatch only.
    }

    bool request_power_on() const {
        (void)DefWindowProcW(window, WM_SYSCOMMAND, SC_MONITORPOWER, static_cast<LPARAM>(-1));
        return true; // Dispatch only.
    }

    void report() const {
        const auto state = status();
        std::cout << saver_resume_guidance(state, session()) << std::endl;
    }
};
} // namespace

int main() {
    std::cout << "Attended test only. Start your Windows saver, then request display power "
                 "after 15 seconds. All displays may be affected. Windows may require sign-in. "
                 "Type START to consent: " << std::flush;
    std::string answer;
    if (!std::getline(std::cin, answer) || answer != "START") return 1;
    ConsoleTrial os{CreateWindowExW(0, L"STATIC", L"", WS_POPUP, 0, 0, 0, 0,
                                    nullptr, nullptr, GetModuleHandleW(nullptr), nullptr)};
    if (!os.window) return 1;
    pressense::SaverTrial trial;
    bool dispatched = false;
    if (trial.away(os, true)) {
        std::cout << "Start requested. Verify the actual saver independently." << std::endl;
        Sleep(15000);
        os.report();
        dispatched = trial.returned(os);
        if (dispatched) {
            std::cout << "Power requested. Check panel illumination separately." << std::endl;
            Sleep(2000);
            os.report();
        }
    }
    if (!dispatched) std::cout << "Trial stopped. No power request." << std::endl;
    DestroyWindow(os.window);
    return dispatched ? 0 : 1;
}
