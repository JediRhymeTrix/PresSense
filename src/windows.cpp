#include <random>
#include "camera_windows.hpp"
#include "desktop_bridge.hpp"
#include "display_groups.hpp"
#include "monitor_input.hpp"
#include "media_pause.hpp"
#include "media_resume_signal.hpp"
#include "calibration.hpp"
#include "session.hpp"
#include "windows_saver_close.hpp"
#include "recording.hpp"
#include "calibrated_capture_proof.hpp"

#include <windows.h>
#include "windows_serial_transport.hpp"
#include "windows_verified_preview.hpp"
#include "windows_developer_revoke.hpp"
#include <dbt.h>
#include <highlevelmonitorconfigurationapi.h>
#include <lowlevelmonitorconfigurationapi.h>
#include <physicalmonitorenumerationapi.h>
#include "windows_request.hpp"
#include "windows_outputs.hpp"

#include <algorithm>
#include <array>
#include <cwchar>
#include <cstring>
#include <iomanip>
#include <iostream>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>
#include <utility>

namespace {

using namespace pressense;
using windows_serial_detail::Serial;
using windows_serial_detail::port_path;
using windows_serial_detail::verify_capture_handle;

constexpr wchar_t control_class[] = L"PresSenseControl";
constexpr wchar_t shade_class[] = L"PresSenseShade";
constexpr int pause_key = 1;
constexpr int reload_key = 2;
constexpr int status_key = 3;
constexpr int calibration_key = 4;
constexpr int escape_shade_key = 5;

[[noreturn]] void system_error(const char* action) {
    throw std::runtime_error(std::string(action) + " (Win32 " + std::to_string(GetLastError()) + ")");
}

struct Handle {
    HANDLE value;
    explicit Handle(HANDLE handle) : value(handle) {}
    ~Handle() { if (value && value != INVALID_HANDLE_VALUE) CloseHandle(value); }
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
};

struct Window {
    HWND value;
    ~Window() { if (value) DestroyWindow(value); }
};

std::atomic<HWND> console_window{nullptr};

BOOL WINAPI console_stop(DWORD event) {
    if (event != CTRL_C_EVENT && event != CTRL_BREAK_EVENT) return FALSE;
    const auto window = console_window.load(std::memory_order_relaxed);
    return window && PostMessageW(window, WM_CLOSE, 0, 0);
}

struct ConsoleStop {
    explicit ConsoleStop(HWND window, bool enabled) : registered(enabled && SetConsoleCtrlHandler(console_stop, TRUE)) {
        if (registered) console_window.store(window, std::memory_order_relaxed);
    }
    ~ConsoleStop() {
        if (registered) {
            console_window.store(nullptr, std::memory_order_relaxed);
            SetConsoleCtrlHandler(console_stop, FALSE);
        }
    }
    bool registered;
};

LRESULT CALLBACK shade_proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_NCHITTEST) return HTTRANSPARENT;
    if (message == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    return DefWindowProcW(window, message, wparam, lparam);
}

bool session_unlocked() { return session_available(false); }

namespace {
void offer_display_event(DesktopBridge* bridge, developer::DisplayAction action,
                         developer::Trigger trigger, developer::Scope scope) noexcept {
    if (!bridge) return;
    const auto epoch = bridge->developer_stream_epoch();
    if (epoch) bridge->offer_developer(epoch, GetTickCount64(), developer::WillDispatch{action, trigger, scope});
}

constexpr developer::Trigger developer_wake_trigger(WakeCause cause) noexcept {
    switch (cause) {
        case WakeCause::return_confirmed: return developer::Trigger::returning;
        case WakeCause::early_evidence: return developer::Trigger::early_evidence;
        case WakeCause::recovery: return developer::Trigger::recovery;
        case WakeCause::manual: return developer::Trigger::manual;
        case WakeCause::none: return developer::Trigger::policy;
    }
    return developer::Trigger::policy;
}
}

class NativePresenceActions final : public ActionBackend, public ConsoleDisplayPower {
public:
    NativePresenceActions(HWND window, const bool& inactive, DesktopBridge& bridge)
        : media_pause_(bridge.media_report()), window_(window), inactive_(inactive),
          developer_(bridge.developer_capable() ? &bridge : nullptr) {}

    bool set(IdleRequest kind, bool enabled) override {
        return (kind == IdleRequest::display ? display_ : system_).set(enabled);
    }
    ~NativePresenceActions() override { allow_software_shade(false); }

    void allow_software_shade(bool enabled) {
        if (enabled == shade_hotkey_) return;
        if (enabled) {
            shade_hotkey_ = RegisterHotKey(window_, escape_shade_key,
                MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, VK_F12) != FALSE;
        } else {
            UnregisterHotKey(window_, escape_shade_key);
            shade_hotkey_ = false;
        }
    }
    void invalidate_notification_scope() { alert_scope_.reset(); }

    bool notification_route(AwayAction action, std::span<const std::string> selected) const override {
        if (inactive_) return false;
        if (action == AwayAction::software_shade) return supports_software_shade();
        if (action == AwayAction::os_idle || !active_console(false)) return false;
        if (!alert_scope_) alert_scope_ = covers_console(selected);
        return *alert_scope_;
    }

    static bool active_console(bool allow_locked) {
        DWORD session = 0;
        return !GetSystemMetrics(SM_REMOTESESSION) && session_available(allow_locked) &&
               ProcessIdToSessionId(GetCurrentProcessId(), &session) && session == WTSGetActiveConsoleSessionId();
    }

    bool supports_software_shade() const override {
        return shade_hotkey_ && active_console(false);
    }

    bool camera_session_unlocked() const override { return session_unlocked(); }
    bool supports_lock() const override { return true; }
    bool lock_session() override { return LockWorkStation() != FALSE; }

    bool supports_sleep(std::span<const std::string> selected) const override {
        return !inactive_ && active_console(true) && covers_console(selected);
    }

    static bool covers_console(std::span<const std::string> selected) {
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

    bool saver_running() const override { return WindowsSaverClose::running(); }

    bool saver_close_eligible(std::span<const std::string> selected) const override {
        SaverScope scope{*this, selected};
        WindowsSaverClose saver(check_saver_scope, &scope);
        // Read-only. Discard all handles. Dispatch independently rediscovers the target.
        return saver.find_unique_trusted_configured_saver().has_value();
    }

    bool supports_system_saver() const override { return true; }

    void cancel_media_pause() noexcept override {
        accepted_media_saver_.reset();
        if (resume_) resume_->revoke();
        resume_.reset();
        media_pause_.cancel();
    }

    void media_expired() noexcept override { media_pause_.report(MediaResult::expired); }
    bool media_resume_supported() const noexcept override { return true; }
    void pause_media_with_resume(MediaDeadline cutoff, bool accepted_saver) noexcept override {
        auto start = std::move(accepted_media_saver_);
        if (accepted_saver && !start) return media_pause_.report(MediaResult::saver_blocked);
        if (active_console(false)) {
            try {
                resume_ = std::make_shared<MediaResumeSignal>(MediaClock::now() + std::chrono::minutes(30));
                media_pause_.request(false, cutoff, accepted_saver ? MediaIdleOrigin::accepted_saver :
                                     MediaIdleOrigin::ordinary, std::move(start), resume_);
            } catch (...) {
                // Resume setup is optional; do not suppress ordinary Pause.
                media_pause_.request(false, cutoff, accepted_saver ? MediaIdleOrigin::accepted_saver :
                                     MediaIdleOrigin::ordinary, std::move(start));
            }
        } else media_pause_.report(MediaResult::desktop_blocked);
    }
    void media_return_tentative() noexcept override { if (resume_) resume_->tentative_return(); }
    void media_return_confirmed(MediaDeadline cutoff) noexcept override {
        if (resume_) resume_->confirmed_return(MediaClock::now(), cutoff);
    }

    bool media_close_pending() const noexcept override {
        return resume_ && media_pause_.busy() && resume_->return_allowed(MediaClock::now()) &&
               resume_->closed_saver() != nullptr;
    }

    void pause_current_media(bool toggle, MediaDeadline cutoff) noexcept override {
        if (active_console(false)) media_pause_.request(toggle, cutoff);
        else media_pause_.report(MediaResult::desktop_blocked);
    }

    void pause_media_for_accepted_saver(bool toggle, MediaDeadline cutoff) noexcept override {
        auto start = std::move(accepted_media_saver_);
        if (!start) return media_pause_.report(MediaResult::saver_blocked);
        if (active_console(false))
            media_pause_.request(toggle, cutoff, MediaIdleOrigin::accepted_saver, std::move(start));
        else media_pause_.report(MediaResult::desktop_blocked);
    }

    ReturnCheck bind_return(std::span<const std::string> selected) const override {
        LASTINPUTINFO input{sizeof(input), 0};
        if (!active_console(false) || !supports_wake(selected) || !WindowsSaverClose::unlocked_default() ||
            !GetLastInputInfo(&input)) return {};
        return [this, stamp = input.dwTime](std::span<const std::string> targets, Millis deadline) {
            LASTINPUTINFO current{sizeof(current), 0};
            return active_console(false) && supports_wake(targets) && WindowsSaverClose::unlocked_default() &&
                   GetLastInputInfo(&current) && current.dwTime == stamp && GetTickCount64() < deadline;
        };
    }

    bool request_system_saver_start(std::span<const std::string> selected) override {
        return request_system_saver_start_for_idle(selected, false);
    }

    bool request_system_saver_start_for_idle(std::span<const std::string> selected, bool media_armed,
                                             ReturnCheck* check = nullptr) override {
        accepted_media_saver_.reset();
        SaverScope scope{*this, selected};
        WindowsSaverClose saver(check_saver_scope, &scope, developer_ ? saver_dispatch : nullptr);
        if (saver.running()) return false;
        LASTINPUTINFO input{sizeof(input), 0};
        const bool watch = check && GetLastInputInfo(&input);
        SaverStartIdentity start;
        const bool dispatched = saver.start(window_, (media_armed || watch) ? &start : nullptr);
        if (dispatched && start.image) {
            try {
                auto accepted = std::make_shared<SaverStartIdentity>(std::move(start));
                if (media_armed) accepted_media_saver_ = accepted;
                if (watch && accepted->nonsecure) {
                    *check = [this, accepted, stamp = input.dwTime](std::span<const std::string> targets,
                                                                    Millis deadline) noexcept {
                        try {
                            SaverScope current{*this, targets};
                            WindowsSaverClose verify(check_saver_scope, &current);
                            LASTINPUTINFO latest{sizeof(latest), 0};
                            return active_console(false) && verify.ended_on_default(*accepted) &&
                                   GetLastInputInfo(&latest) && latest.dwTime == stamp &&
                                   GetTickCount64() < deadline;
                        } catch (...) { return false; }
                    };
                }
            } catch (...) {} // No retained identity means no corresponding action.
        }
        std::cerr << (dispatched ? "Windows saver start requested.\n" :
                     "Windows saver start refused: policy, scope or configured image unavailable.\n");
        return dispatched;
    }

    void close_system_saver(std::span<const std::string> selected) override {
        (void)request_system_saver_close(selected);
    }

    bool request_system_saver_close(std::span<const std::string> selected) override {
        InferredWake inferred = InferredWake::none;
        return request_return_saver_close(selected, false, inferred);
    }

    void close_return_saver(std::span<const std::string> selected, bool infer_wake, InferredWake& inferred) override {
        (void)request_return_saver_close(selected, infer_wake, inferred);
    }

    bool request_return_saver_close(std::span<const std::string> selected, bool infer_wake, InferredWake& inferred) override {
        SaverScope scope{*this, selected};
        SaverStartIdentity closed;
        WindowsSaverClose saver(check_saver_scope, &scope, (developer_ || infer_wake) ? saver_dispatch : nullptr,
                                resume_ ? &closed : nullptr);
        SaverCloseEpisode episode; // DisplayFleet owns the one attempt per observed episode.
        const auto result = episode.confirmed_return(saver, true);
        if (resume_ && result == SaverCloseResult::dispatched && closed.image) {
            try { resume_->saver_closed(std::make_shared<SaverStartIdentity>(std::move(closed))); }
            catch (...) {} // No proof means no ordinary-origin desktop wait.
        }
        // Retain the verified saver context even if cooperative Close timed
        // out or the saver exited during the send. Keep all native wake work
        // outside the saver identity-check/close dispatch boundary.
        if (infer_wake && scope.trusted_close_attempted && active_console(false) &&
            supports_wake(selected)) {
            inferred = wake_displays_for(WakeCause::return_confirmed)
                ? InferredWake::accepted : InferredWake::unconfirmed;
        }
        std::cerr << (result == SaverCloseResult::dispatched ? "Windows saver close dispatched.\n" :
                     result == SaverCloseResult::failed ? "Windows saver close failed or timed out.\n" :
                     "Windows saver close refused: Wallpaper Engine fullscreen saver could not be verified.\n");
        return result == SaverCloseResult::dispatched;
    }

    bool sleep_displays() override {
        developer_action(developer::DisplayAction::Sleep, developer::Trigger::away);
        (void)DefWindowProcW(window_, WM_SYSCOMMAND, SC_MONITORPOWER, 2);
        return true; // Dispatch has no panel acknowledgement.
    }

    bool wake_displays() override { return wake_displays_for(WakeCause::none); }

    bool wake_displays_for(WakeCause cause) override {
        developer_action(developer::DisplayAction::Wake, developer_wake_trigger(cause));
        (void)DefWindowProcW(window_, WM_SYSCOMMAND, SC_MONITORPOWER, static_cast<LPARAM>(-1));
        // One-shot request only. Acceptance does not confirm panel illumination.
        return SetThreadExecutionState(ES_DISPLAY_REQUIRED) != 0;
    }

private:
    void developer_action(developer::DisplayAction action, developer::Trigger trigger) const noexcept {
        offer_display_event(developer_, action, trigger, developer::Scope::session);
    }

    static void saver_dispatch(void* context, WindowsSaverClose::Dispatch dispatch) noexcept {
        auto& scope = *static_cast<SaverScope*>(context);
        const bool starting = dispatch == WindowsSaverClose::Dispatch::start;
        if (!starting) scope.trusted_close_attempted = true;
        scope.power.developer_action(starting ? developer::DisplayAction::SaverStart : developer::DisplayAction::SaverDismiss,
            starting ? developer::Trigger::away : developer::Trigger::returning);
    }
    std::shared_ptr<const SaverStartIdentity> accepted_media_saver_;
    MediaPauseWorker media_pause_;
    std::shared_ptr<MediaResumeSignal> resume_;
    HWND window_;
    const bool& inactive_;
    DesktopBridge* developer_ = nullptr;
    struct SaverScope {
        const NativePresenceActions& power;
        std::span<const std::string> selected;
        bool trusted_close_attempted = false;
    };
    static bool check_saver_scope(void* value) {
        const auto& scope = *static_cast<const SaverScope*>(value);
        return scope.power.supports_wake(scope.selected);
    }
    mutable std::optional<bool> alert_scope_;
    bool shade_hotkey_ = false;
    NativeRequest display_{PowerRequestDisplayRequired};
    NativeRequest system_{PowerRequestSystemRequired};
};

class NativeDisplay : public Display {
public:
    explicit NativeDisplay(const char* path, bool report, DesktopBridge* developer = nullptr)
        : report_(report), developer_(developer) {
        if (!path) return;
        path_ = parse_monitor_path(path);
        window_.value = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE |
                                       WS_EX_TOOLWINDOW, shade_class, L"", WS_POPUP,
                                       0, 0, 0, 0, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
        if (!window_.value) system_error("creating overlay");
    }

    bool shade(Shade shade) override {
        const auto percent = shade.opacity;
        if (path_.empty()) {
            if (report_ && percent == 0) std::cout << "dry-run restored\n";
            else if (report_ && !shaded_) std::cout << "dry-run shading\n";
            shaded_ = percent != 0;
            return true;
        }
        if (percent == 0) {
            if (shaded_) shade_event(developer::DisplayAction::ShadeRestore);
            ShowWindow(window_.value, SW_HIDE);
            ownership_.reset();
            shaded_ = false;
            return true;
        }
        // The screens of a single shade animation share one session claim.
        static thread_local std::weak_ptr<void> group;
        auto claim = group.lock();
        if (!claim) {
            auto h = try_output_owner();
            if (!h) return false;
            claim = std::shared_ptr<void>(h, CloseHandle);
            group = claim;
        }
        if (!shaded_) {
            try {
                bounds_ = resolve_monitor(path_, true).rect;
            } catch (const std::exception& error) {
                if (report_) std::cerr << error.what() << '\n';
                return false;
            }
        }
        if ((!shaded_ || shade.coverage != coverage_ || shade.pattern != pattern_) &&
            !set_coverage(shade)) return false;
        const auto alpha = static_cast<BYTE>((255 * percent + 50) / 100);
        if (!SetLayeredWindowAttributes(window_.value, 0, alpha, LWA_ALPHA)) return false;
        if (!shaded_) {
            shade_event(developer::DisplayAction::ShadeApply);
            if (!SetWindowPos(window_.value, HWND_TOPMOST, bounds_.left, bounds_.top,
                              bounds_.right - bounds_.left, bounds_.bottom - bounds_.top,
                              SWP_NOACTIVATE | SWP_SHOWWINDOW)) return false;
        }
        ownership_ = std::move(claim);
        shaded_ = true;
        return true;
    }

private:
    void shade_event(developer::DisplayAction action) const noexcept {
        // Turning visible render on/off is the effect. Animation frames,
        // opacity adjustments on an already-shown window and dry-run aren't.
        offer_display_event(developer_, action, developer::Trigger::policy, developer::Scope::individual_output);
    }

    bool report_;
    DesktopBridge* developer_ = nullptr;

    bool set_coverage(Shade shade) {
        const auto coverage = shade.coverage;
        if (coverage == 1000) {
            if (!SetWindowRgn(window_.value, nullptr, TRUE)) return false;
        } else if (shade.pattern == Animation::crt) {
            const auto width = bounds_.right - bounds_.left;
            const auto height = bounds_.bottom - bounds_.top;
            const auto band = static_cast<int>(static_cast<long long>(height) * coverage / 2000);
            const auto top = CreateRectRgn(0, 0, width, band);
            const auto bottom = CreateRectRgn(0, height - band, width, height);
            const bool joined = top && bottom && CombineRgn(top, top, bottom, RGN_OR) != ERROR;
            if (bottom) DeleteObject(bottom);
            // Windows owns the region after a successful SetWindowRgn.
            if (!joined || !SetWindowRgn(window_.value, top, TRUE)) {
                if (top) DeleteObject(top);
                return false;
            }
        } else {
            const auto mask = animation_mask(shade.pattern, coverage);
            struct RegionData {
                RGNDATAHEADER header;
                RECT rectangles[mask_rows * mask_columns / 2];
            } region{};
            const auto width = bounds_.right - bounds_.left;
            const auto height = bounds_.bottom - bounds_.top;
            for (int row = 0; row < mask_rows; ++row) {
                int col = 0;
                while (col < mask_columns) {
                    if (!mask[static_cast<std::size_t>(row * mask_columns + col)]) {
                        ++col;
                        continue;
                    }
                    const auto left = col;
                    do { ++col; } while (col < mask_columns &&
                        mask[static_cast<std::size_t>(row * mask_columns + col)]);
                    region.rectangles[region.header.nCount++] = {
                        left * width / mask_columns, row * height / mask_rows,
                        col * width / mask_columns, (row + 1) * height / mask_rows
                    };
                }
            }
            region.header.dwSize = sizeof(RGNDATAHEADER);
            region.header.iType = RDH_RECTANGLES;
            region.header.nRgnSize = static_cast<DWORD>(region.header.nCount * sizeof(RECT));
            region.header.rcBound = {0, 0, width, height};
            const auto size = static_cast<DWORD>(sizeof(RGNDATAHEADER) + region.header.nRgnSize);
            const auto handle = region.header.nCount ?
                ExtCreateRegion(nullptr, size, reinterpret_cast<RGNDATA*>(&region)) :
                CreateRectRgn(0, 0, 0, 0);
            if (!handle) return false;
            if (!SetWindowRgn(window_.value, handle, TRUE)) {
                DeleteObject(handle);
                return false;
            }
        }
        coverage_ = coverage;
        pattern_ = shade.pattern;
        return true;
    }

    std::wstring path_;
    Window window_{nullptr};
    RECT bounds_{};
    std::shared_ptr<void> ownership_;
    bool shaded_ = false;
    int coverage_ = 1000;
    Animation pattern_ = Animation::instant;
};



struct Control {
    DesktopBridge* developer = nullptr;

    void retire_developer() const {
        if (developer) developer->retire_developer();
    }

    bool dismiss_shade = false;
    bool quit = false;
    bool changed_display = false;
    bool removed = false;
    bool acquire = true;
    HANDLE serial_handle = nullptr;
    bool locked = false;
    bool lock_changed = false;
    bool inactive = false;
    bool console_changed = false;
    bool suspended = false;
    bool manual = false;
    bool manual_boundary = false;
    bool suspended_boundary = false;
    bool reset = false;
    bool reload = false;
    bool feature_reload = false;
    bool settings_changed = false;
    bool applied_reduced_motion = false;

    static bool system_reduced_motion() {
        BOOL animations = TRUE;
        return SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &animations, 0) && !animations;
    }

    bool needs_reload() {
        // Display power transitions can broadcast unrelated settings. Only
        // a changed motion preference or an explicit reload resets the sensor.
        const bool changed = std::exchange(settings_changed, false);
        return std::exchange(reload, false) || (changed && system_reduced_motion() != applied_reduced_motion);
    }
    SessionPowerEvents display_events;
    bool status = false;
    bool calibrate = false;

    bool paused() const { return inactive || suspended || manual; }
};

// GUID_SESSION_DISPLAY_STATUS is scoped to the interactive user session.
constexpr GUID session_display_status{0x2b84c20e, 0xad23, 0x4ddf,
                                      {0x93, 0xdb, 0x05, 0xff, 0xbd, 0x7e, 0xfc, 0xa5}};

LRESULT CALLBACK control_proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_NCCREATE) {
        const auto* create = reinterpret_cast<const CREATESTRUCTW*>(lparam);
        SetWindowLongPtrW(window, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(create->lpCreateParams));
    }
    auto* controls = reinterpret_cast<Control*>(GetWindowLongPtrW(window, GWLP_USERDATA));
    if (!controls) return DefWindowProcW(window, message, wparam, lparam);

    switch (message) {
    case WM_CLOSE:
    case WM_ENDSESSION:
        if (message == WM_CLOSE || wparam) controls->quit = true;
        return 0;
    case WM_DISPLAYCHANGE:
        controls->display_events.topology_changed();
        controls->changed_display = true;
        return 0;
    case WM_DEVICECHANGE:
        if (wparam == DBT_DEVICEARRIVAL || wparam == DBT_DEVNODES_CHANGED) controls->acquire = true;
        if (wparam == DBT_DEVICEREMOVEPENDING || wparam == DBT_DEVICEREMOVECOMPLETE) {
            const auto* info = reinterpret_cast<const DEV_BROADCAST_HDR*>(lparam);
            if (info && info->dbch_devicetype == DBT_DEVTYP_HANDLE &&
                reinterpret_cast<const DEV_BROADCAST_HANDLE*>(info)->dbch_handle ==
                    controls->serial_handle) controls->removed = true;
        }
        return TRUE;
    case WM_WTSSESSION_CHANGE:
        if (wparam == WTS_SESSION_LOCK || wparam == WTS_SESSION_UNLOCK) {
            controls->retire_developer();
            controls->locked = wparam == WTS_SESSION_LOCK;
            controls->lock_changed = true;
        } else if (wparam == WTS_CONSOLE_DISCONNECT || wparam == WTS_REMOTE_DISCONNECT ||
                   wparam == WTS_CONSOLE_CONNECT || wparam == WTS_REMOTE_CONNECT) {
            controls->retire_developer();
            controls->inactive = wparam != WTS_CONSOLE_CONNECT;
            controls->console_changed = true;
            controls->reset = true;
        }
        return 0;
    case WM_POWERBROADCAST:
        if (wparam == PBT_POWERSETTINGCHANGE && lparam) {
            const auto* event = reinterpret_cast<const POWERBROADCAST_SETTING*>(lparam);
            if (event->PowerSetting == session_display_status) {
                DWORD state = 0xffffffffu;
                if (event->DataLength == sizeof(state)) std::memcpy(&state, event->Data, sizeof(state));
                controls->display_events.observe(state);
            }
        }
        if (wparam == PBT_APMSUSPEND || wparam == PBT_APMRESUMEAUTOMATIC ||
            wparam == PBT_APMRESUMESUSPEND) {
            controls->retire_developer();
            controls->suspended = wparam == PBT_APMSUSPEND;
            controls->suspended_boundary = true;
            controls->reset = true;
        }
        return TRUE;
    case WM_SETTINGCHANGE:
        controls->settings_changed = true;
        return 0;
    case WM_APP + 6:
        if (wparam == 'C') controls->feature_reload = true;
        else {
            controls->manual = wparam == 'P';
            controls->manual_boundary = true;
            controls->reset = true;
        }
        return 0;
    case WM_HOTKEY:
        if (wparam == escape_shade_key) controls->dismiss_shade = true;
        if (wparam == pause_key) {
            controls->manual = !controls->manual;
            controls->manual_boundary = true;
            controls->reset = true;
        }
        if (wparam == reload_key) controls->reload = true;
        if (wparam == status_key) controls->status = true;
        if (wparam == calibration_key) controls->calibrate = true;
        return 0;
    }
    return DefWindowProcW(window, message, wparam, lparam);
}

struct Notifications {
    HWND window;
    HDEVNOTIFY device = nullptr;
    HDEVNOTIFY com = nullptr;
    HPOWERNOTIFY display = nullptr;
    ~Notifications() {
        if (display) UnregisterPowerSettingNotification(display);
        if (device) UnregisterDeviceNotification(device);
        if (com) UnregisterDeviceNotification(com);
        WTSUnRegisterSessionNotification(window);
    }
};

void register_windows() {
    WNDCLASSW control{};
    control.lpfnWndProc = control_proc;
    control.hInstance = GetModuleHandleW(nullptr);
    control.lpszClassName = control_class;
    if (!RegisterClassW(&control)) system_error("registering control window");
    WNDCLASSW shade{};
    shade.lpfnWndProc = shade_proc;
    shade.hbrBackground = reinterpret_cast<HBRUSH>(GetStockObject(BLACK_BRUSH));
    shade.hInstance = control.hInstance;
    shade.lpszClassName = shade_class;
    if (!RegisterClassW(&shade)) system_error("registering overlay window");
}

DWORD timeout(const DisplayFleet& agent, const std::optional<Calibration>& calibration) {
    auto deadline = agent.deadline();
    if (calibration && (!deadline || calibration->deadline() < *deadline)) {
        deadline = calibration->deadline();
    }
    if (!deadline) return INFINITE;
    const auto now = GetTickCount64();
    return static_cast<DWORD>(*deadline > now ? *deadline - now : 0);
}

} // namespace

int monitors() {
    const auto outputs = active_outputs();
    for (const auto& output : outputs) {
        std::wcout << output.label << L"  " << output.source
                   << (output.known_sdr ? L"  SDR  " : advanced_blackout(output, outputs)
                       ? L"  Advanced color (blackout only)  "
                       : output.color_known && output.available && outputs.size() == 1
                           ? L"  Advanced color (needs extended layout)  " : L"  advanced color or unknown  ")
                   << (output.cloned ? L"cloned  " : L"") << output.path << L'\n';
    }
    return 0;
}

int monitor_timings() {
    for (const auto& out : active_outputs()) {
        const auto rate = out.configured_rate;
        std::wcout << out.source << L" | ";
        if (out.active_size.cx && out.active_size.cy)
            std::wcout << out.active_size.cx << L"x" << out.active_size.cy << L" | ";
        if (rate.Numerator && rate.Denominator)
            std::wcout << static_cast<double>(rate.Numerator) / rate.Denominator << L" Hz configured | ";
        std::wcout << (out.color_known ? (out.known_sdr ? L"SDR" : L"Advanced color") : L"Color unknown") << L'\n';
    }
    return 0;
}

int monitor_input(const char* monitor_path, const char* requested, bool cycle) {
    auto claim = try_output_owner();
    if (!claim) throw std::runtime_error("Display busy. Finish shading or OLED restoration before changing inputs.");
    std::unique_ptr<void, decltype(&CloseHandle)> operation(claim, CloseHandle);
    const auto order = cycle ? input_order(requested) : InputOrder{};
    const auto input = requested && !cycle ? input_code(requested) : std::nullopt;
    if (requested && !cycle && !input) throw std::runtime_error("enter a two-digit hexadecimal input value");
    const auto path = parse_monitor_path(monitor_path);
    const auto target = resolve_monitor(path, false);
    DWORD count = 0;
    if (!GetNumberOfPhysicalMonitorsFromHMONITOR(target.monitor, &count)) {
        system_error("counting physical monitors");
    }
    if (count != 1) throw std::runtime_error("the selected output must have one physical monitor");
    PHYSICAL_MONITOR physical{};
    if (!GetPhysicalMonitorsFromHMONITOR(target.monitor, count, &physical)) {
        system_error("opening physical monitor");
    }
    struct CloseMonitor {
        HANDLE handle;
        ~CloseMonitor() { DestroyPhysicalMonitor(handle); }
    } close{physical.hPhysicalMonitor};

    DWORD length = 0;
    if (!GetCapabilitiesStringLength(close.handle, &length) || length < 2 || length > 65'536) {
        throw std::runtime_error("DDC/CI capabilities unavailable for this display route");
    }
    std::string raw(length, '\0');
    if (!CapabilitiesRequestAndCapabilitiesReply(close.handle, raw.data(), length) ||
        raw.back() != '\0') {
        throw std::runtime_error("could not read the DDC/CI capabilities string");
    }
    raw.resize(raw.find('\0'));
    const auto codes = advertised_inputs(raw);
    if (std::none_of(codes.begin(), codes.end(), [](bool code) { return code; })) {
        throw std::runtime_error("the monitor did not advertise usable VCP 0x60 input values");
    }

    constexpr BYTE feature = 0x60;
    std::optional<unsigned> raw_input;
    const auto sample = [&]() -> std::optional<unsigned> {
        DWORD value = 0;
        if (!GetVCPFeatureAndVCPFeatureReply(close.handle, feature, nullptr, &value, nullptr)) return {};
        return static_cast<unsigned>(value);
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
        if (active.monitor != target.monitor || active.source != target.source) {
            throw std::runtime_error("display route changed before the request");
        }
        if (!GetNumberOfPhysicalMonitorsFromHMONITOR(active.monitor, &count) || count != 1) {
            throw std::runtime_error("display topology changed before the request");
        }
        return SetVCPFeature(close.handle, feature, value) != FALSE;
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
    const auto target = resolve_monitor(parse_monitor_path(monitor_path), false);
    DWORD count = 0;
    if (!GetNumberOfPhysicalMonitorsFromHMONITOR(target.monitor, &count)) {
        system_error("counting physical monitors");
    }
    if (count != 1) throw std::runtime_error("the selected output must have one physical monitor");
    PHYSICAL_MONITOR physical{};
    if (!GetPhysicalMonitorsFromHMONITOR(target.monitor, count, &physical)) {
        system_error("opening physical monitor");
    }
    struct CloseMonitor {
        HANDLE handle;
        ~CloseMonitor() { DestroyPhysicalMonitor(handle); }
    } close{physical.hPhysicalMonitor};
    DWORD capabilities = 0;
    DWORD temperatures = 0;
    if (!GetMonitorCapabilities(close.handle, &capabilities, &temperatures)) {
        system_error("reading DDC/CI monitor capabilities");
    }
    if (!(capabilities & MC_CAPS_BRIGHTNESS)) {
        std::cout << "DDC/CI brightness capability was not advertised.\n";
        return 0;
    }
    DWORD minimum = 0;
    DWORD current = 0;
    DWORD maximum = 0;
    if (!GetMonitorBrightness(close.handle, &minimum, &current, &maximum)) {
        system_error("reading DDC/CI brightness");
    }
    if (minimum > current || current > maximum || minimum == maximum) {
        throw std::runtime_error("the monitor returned invalid brightness bounds");
    }
    std::cout << "DDC/CI brightness minimum=" << minimum << " current=" << current
              << " maximum=" << maximum << '\n';
    return 0;
}

int live(const char* port, const char* config_path, const char* monitor_path, const char* group_path, pressense::DesktopBridge& bridge) {
    const auto device_path = port_path(port);
    auto config = bind_wake_route(read_config(config_path), port);
    if ((monitor_path || group_path) && !SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)) {
        system_error("enabling per-monitor DPI awareness");
    }
    register_windows();
    std::unique_ptr<Serial> serial;
    Control controls;
    if (bridge.developer_capable()) controls.developer = &bridge;
    Handle developer_revoke(bridge.developer_capable() ? developer::open_live_revoke_event() : nullptr);
    if (bridge.developer_capable() && !developer_revoke.value) bridge.retire_developer();
    const auto service_developer_revoke = [&] {
        if (!developer_revoke.value || WaitForSingleObject(developer_revoke.value, 0) == WAIT_TIMEOUT) return;
        bridge.retire_developer();
        CloseHandle(developer_revoke.value);
        developer_revoke.value = nullptr;
    };
    Window control{CreateWindowExW(0, control_class, L"PresSense", WS_OVERLAPPED,
                                  0, 0, 0, 0, nullptr, nullptr, GetModuleHandleW(nullptr), &controls)};
    if (!control.value) system_error("creating control window");
    ConsoleStop console_stop_handler(control.value, !bridge.enabled());
    Notifications notifications{control.value};
    notifications.display = RegisterPowerSettingNotification(control.value, &session_display_status,
                                                                DEVICE_NOTIFY_WINDOW_HANDLE);
    if (!notifications.display && !bridge.enabled())
        std::cerr << "Display power subscription unavailable. Power unknown, scoped wake fallback only.\n";
    if (!WTSRegisterSessionNotification(control.value, NOTIFY_FOR_THIS_SESSION)) {
        system_error("subscribing to session changes");
    }
    controls.locked = !session_unlocked();
    if (controls.locked) throw std::runtime_error("start PresSense in an unlocked interactive session");

    // GUID_DEVINTERFACE_COMPORT. The interface broadcast is for arrival; handle broadcasts
    // identify removal of the one open port.
    constexpr GUID com_interface{0x86e0d1e0, 0x8089, 0x11d0,
                                 {0x9c, 0xe4, 0x08, 0x00, 0x3e, 0x30, 0x1f, 0x73}};
    DEV_BROADCAST_DEVICEINTERFACE_W com_filter{};
    com_filter.dbcc_size = sizeof(com_filter);
    com_filter.dbcc_devicetype = DBT_DEVTYP_DEVICEINTERFACE;
    com_filter.dbcc_classguid = com_interface;
    notifications.com = RegisterDeviceNotificationW(control.value, &com_filter,
                                                     DEVICE_NOTIFY_WINDOW_HANDLE);
    if (!notifications.com && !bridge.enabled()) std::cerr << "COM arrival notifications unavailable.\n";
    constexpr UINT modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
    if (!bridge.enabled() && (!RegisterHotKey(control.value, pause_key, modifiers, VK_F9) ||
        !RegisterHotKey(control.value, reload_key, modifiers, VK_F10) ||
        !RegisterHotKey(control.value, status_key, modifiers, VK_F11) ||
        !RegisterHotKey(control.value, calibration_key, modifiers, VK_F8))) {
        system_error("registering Ctrl+Alt+F8 through F11");
    }

    auto* developer_display = bridge.developer_capable() ? &bridge : nullptr;
    NativeDisplay display(monitor_path, !bridge.enabled(), developer_display);
    NativePresenceActions power(control.value, controls.inactive, bridge);
    power.allow_software_shade(config.away_action == AwayAction::software_shade);
    PresenceActions actions(config.power, power);
    WindowsCameraProbe camera;
    controls.applied_reduced_motion = Control::system_reduced_motion();
    DisplayFleet agent(config, display, group_path ? read_display_groups(group_path) : std::vector<DisplayBinding>{},
        [&](const char* id) { return std::make_unique<NativeDisplay>(id, !bridge.enabled(), developer_display); },
        controls.applied_reduced_motion, &actions, &power, monitor_path, &camera,
        [&](Millis time, CameraPhase phase, CameraResult verdict, Millis elapsed) {
            if (bridge.enabled()) bridge.camera(time, phase, verdict, elapsed);
            else std::cout << "camera " << name(phase) << ' ' << name(verdict) << ' ' << elapsed << "ms" << std::endl;
        });
    if (bridge.developer_capable()) {
        agent.attach_developer_tap(&bridge,
            [](const void* sink) noexcept {
                return static_cast<const DesktopBridge*>(sink)->developer_stream_epoch();
            },
            [](void* sink, std::uint64_t epoch, Millis stamp, developer::Payload event) noexcept {
                static_cast<DesktopBridge*>(sink)->offer_developer(epoch, stamp, event);
            });
    }

    bridge.on_control([window = control.value](char command) {
        PostMessageW(window, WM_APP + 6, static_cast<WPARAM>(command), 0);
    });
    bridge.on_stop([window = control.value] { PostMessageW(window, WM_CLOSE, 0, 0); });
    SensorSession sensor(agent);
    std::uint64_t generation = 0;
    std::uint64_t learned_policy_epoch = 0;
    calibrated::NativeLearnedAttach learned_probe;
    std::optional<std::uint64_t> learned_frames_epoch;
    bool recover_learned_stale = false;
    std::string_view learned_summary;
    const auto forget_learned = [&] {
        learned_probe.detach();
        learned_frames_epoch.reset();
        recover_learned_stale = false;
        agent.invalidate_learned();
    };
    const auto can_reuse_proof = [&](const Config& candidate) {
        return serial && serial->health_transport_trusted() && !serial->health_signal() &&
            learned_probe.matches_verified_source(candidate.calibration, port, generation);
    };
    const auto invalidate_policy_epoch = [&] {
        learned_frames_epoch.reset();
        recover_learned_stale = false;
        agent.invalidate_learned();
        if (learned_policy_epoch != UINT64_MAX) ++learned_policy_epoch;
    };
    const auto trace_learned = [&] {
        const auto label = learned_probe.status();
        if (label != learned_summary) {
            learned_summary = label;
            if (!label.empty()) std::cerr << "PresSense calibration: " << label << '\n';
        }
    };
    const auto release = [&] {
        forget_learned();
        sensor.disconnect(GetTickCount64());
        bridge.event(GetTickCount64(), Link::lost);
        controls.serial_handle = nullptr;
        if (notifications.device) UnregisterDeviceNotification(notifications.device);
        notifications.device = nullptr;
        serial.reset();
    };
    SerialReconnect reconnect;
    const auto purge_live = [&] {
        try { serial->purge(); }
        catch (const std::exception&) {
            release();
            reconnect.failed(GetTickCount64());
        }
    };
    const auto acquire = [&] {
        try {
            serial = std::make_unique<Serial>(device_path);
        } catch (const std::exception& error) {
            if (!bridge.enabled()) std::cerr << error.what() << ". Waiting for the selected COM port.\n";
            return;
        }
        reconnect.opened();
        controls.serial_handle = serial->port();
        DEV_BROADCAST_HANDLE filter{};
        filter.dbch_size = sizeof(filter);
        filter.dbch_devicetype = DBT_DEVTYP_HANDLE;
        filter.dbch_handle = serial->port();
        notifications.device = RegisterDeviceNotificationW(control.value, &filter,
                                                            DEVICE_NOTIFY_WINDOW_HANDLE);
        generation = sensor.connect(GetTickCount64(), port);
        if (learned_policy_epoch != UINT64_MAX) ++learned_policy_epoch;
        if (config.calibration.candidate && !agent.learned_supported())
            std::cerr << "PresSense calibration: this display policy or selected route requires legacy detection.\n";
        if (agent.learned_supported()) {
            const auto nonce = []() -> std::optional<calibrated::NativeLearnedAttach::Nonce> {
                try {
                    std::random_device source;
                    std::uniform_int_distribution<unsigned> nibble(0, 15);
                    calibrated::NativeLearnedAttach::Nonce value{};
                    for (auto& c : value) c = "0123456789abcdef"[nibble(source)];
                    return value;
                } catch (...) { return std::nullopt; }
            };
            const auto now = GetTickCount64();
            learned_probe.attach(config.calibration, port, generation, now, nonce,
                [&](auto request) { return serial->begin_health_request(request, now); });
        }
        bridge.event(GetTickCount64(), Link::attached);
        if (!bridge.enabled()) std::cout << "Sensor attached\n";
    };
    std::optional<Calibration> calibration;
    std::optional<DWORD> shade_input;
    const auto dismiss_on_activity = [&] {
        if (!agent.software_shading() || !config.shade_dismiss_input) {
            shade_input.reset();
            return;
        }
        LASTINPUTINFO input{sizeof(LASTINPUTINFO), 0};
        if (GetLastInputInfo(&input) == FALSE) {
            agent.dismiss_software_shade(GetTickCount64());
            shade_input.reset();
        } else if (shade_input && *shade_input != input.dwTime) {
            agent.escape_software_shade(GetTickCount64());
            shade_input.reset();
        } else {
            shade_input = input.dwTime;
        }
    };
    State previous = State::unknown;
    std::uint64_t wake_generation = 0;
    std::optional<std::array<unsigned, 7>> previous_wake;
    const auto trace_state = [&] {
        if (bridge.enabled()) {
            const auto capture = bridge.diagnostics_generation();
            if (capture != wake_generation) {
                wake_generation = capture;
                previous_wake.reset();
                agent.reset_wake_diagnostics();
            }
            if (!capture) return;
            const auto snapshot = agent.wake_status(controls.display_events.raw(notifications.display != nullptr));
            if (snapshot != previous_wake) {
                previous_wake = snapshot;
                bridge.wake_status(snapshot, capture);
            }
            return;
        }
        if (agent.presence().state() != previous) {
            previous = agent.presence().state();
            std::cout << name(previous) << " " << name(agent.presence().reason()) << std::endl;
        }
    };
    const auto feed = [&](std::span<const std::uint8_t> bytes) {
        service_developer_revoke(); // also handle the immediate-read fast path
        if (controls.paused() || !sensor.begin_batch(generation, GetTickCount64())) return;
        if (serial->take_health_write_failure()) {
            learned_probe.write_failed(generation);
            learned_frames_epoch.reset();
            recover_learned_stale = false;
            agent.invalidate_learned();
        }
        if (!serial->health_transport_trusted())
            throw std::runtime_error("USB timeout restoration unverified; retiring serial session");
        if (agent.take_learned_stale_rebind() && learned_frames_epoch) {
            learned_frames_epoch.reset();
            if (learned_policy_epoch != UINT64_MAX) ++learned_policy_epoch;
            recover_learned_stale = true;
        }
        const auto attested = learned_frames_epoch;
        const bool waiting_for_final_write = serial->health_signal() != nullptr;
        const auto previously_proven = learned_probe.attested_epoch();
        learned_probe.observe(generation, GetTickCount64(), bytes);
        if (!attested) {
            const auto bound = calibrated::bind_verified_windows_policy(learned_probe,
                config.calibration, port, generation, learned_policy_epoch, waiting_for_final_write,
                [&](auto policy_epoch) {
                    return agent.bind_learned(GetTickCount64(), policy_epoch, recover_learned_stale);
                });
            if (bound) {
                // Neither an earlier frame in this batch nor a parser remainder
                // may become the first learned observation.
                sensor.flush();
                learned_frames_epoch = bound;
                recover_learned_stale = false;
                return;
            }
            if (!previously_proven && learned_probe.attested_epoch()) sensor.flush();
        }
        for (const auto byte : bytes) {
            if (const auto sample = sensor.decode(generation, byte)) {
                reconnect.report();
                const auto now = GetTickCount64();
                if (calibration) calibration->observe(now, *sample);
                else {
                    dismiss_on_activity();
                    if (attested) agent.observe_verified(now, *sample, *attested);
                    else agent.observe(now, *sample);
                    dismiss_on_activity();
                    bridge.frame(now, agent, *sample,
                        config.calibration.status != calibrated::ProfileStatus::absent ||
                        agent.learned_mode() != calibrated::LearnedController::Mode::legacy);
                }
                trace_state();
            }
        }
    };

    if (!bridge.enabled()) std::cout << (config.away_action == AwayAction::software_shade ?
        "Custom overlay (wake request requires all active displays)" : (!config.wake_route_port.empty() && (monitor_path || group_path) &&
        config.away_action == AwayAction::sleep) ? "Display sleep/wake policy" : "OS idle fallback")
              << ". Ctrl+Alt+F8 calibrate, F9 pause, F10 reload, F11 status. Ctrl+C exits.\n";
    try {
        for (;;) {
            service_developer_revoke();
            MSG message{};
            int dispatched = 0;
            for (; dispatched < 32 && PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE); ++dispatched) {
                if (message.message == WM_QUIT) controls.quit = true;
                DispatchMessageW(&message);
            }
            if (controls.console_changed || controls.changed_display || controls.suspended_boundary)
                power.invalidate_notification_scope();
            if (controls.console_changed) {
                controls.console_changed = false;
                forget_learned();
                controls.display_events = {};
                agent.relinquish_sleep(); // Relinquish old ownership even on a batched reconnect.
                agent.dismiss_software_shade(GetTickCount64());
            }
            if (controls.quit) {
                bridge.on_control({});
                bridge.on_stop({});
                release();
                return 0;
            }
            if (controls.inactive || controls.suspended) {
                controls.display_events = {};
            }
            if (serial) serial->service_health_write();
            // A capped message batch may have left a newer power observation queued.
            if (dispatched == 32 && PeekMessageW(&message, nullptr, 0, 0, PM_NOREMOVE)) continue;
            agent.session_power_events(controls.display_events, notifications.display != nullptr);
            if (controls.dismiss_shade) {
                controls.dismiss_shade = false;
                if (controls.reset || controls.lock_changed || controls.changed_display || controls.removed ||
                    controls.locked || controls.paused()) agent.dismiss_software_shade(GetTickCount64());
                else agent.escape_software_shade(GetTickCount64());
            }
            if (controls.removed) {
                release();
                calibration.reset();
                controls.removed = false;
                controls.acquire = true;
                trace_state();
            }
            if (notifications.display && controls.display_events.take_wake()) {
                agent.display_woke();
            }
            if (controls.changed_display) {
                bridge.retire_developer();
                forget_learned();
                agent.reset(GetTickCount64(), Reason::display_changed);
                bridge.event(GetTickCount64(), controls.paused() ? Link::hold : serial ? Link::resumed : Link::lost);
                sensor.flush();
                if (serial) {
                    purge_live();
                }
                controls.changed_display = false;
                trace_state();
            }
            if (controls.lock_changed) {
                bridge.retire_developer();
                if (!controls.locked) {
                    // A normal OS unlock resets logical evidence. Keep only
                    // already-proven source identity on this same live handle.
                    if (can_reuse_proof(config)) {
                        invalidate_policy_epoch();
                        sensor.flush();
                        purge_live();
                    } else forget_learned();
                }
                agent.session_locked(GetTickCount64(), controls.locked);
                if (controls.locked) bridge.clear_alerts(GetTickCount64());
                calibration.reset();
                controls.lock_changed = false;
                trace_state();
            }
            if (controls.reset) {
                bridge.retire_developer();
                const bool retain = controls.manual_boundary && !controls.suspended_boundary &&
                    !controls.inactive && serial && serial->health_transport_trusted() &&
                    !serial->health_signal() && learned_probe.matches_verified_source(config.calibration, port, generation);
                controls.manual_boundary = controls.suspended_boundary = false;
                if (retain) {
                    learned_frames_epoch.reset();
                    recover_learned_stale = false;
                    agent.invalidate_learned();
                    if (!controls.paused() && learned_policy_epoch != UINT64_MAX) ++learned_policy_epoch;
                } else forget_learned();
                calibration.reset();
                if (controls.manual) agent.manual_pause(GetTickCount64(), true);
                else agent.pause(GetTickCount64(), controls.paused());
                bridge.event(GetTickCount64(), agent.paused() ? Link::hold : serial ? Link::resumed : Link::lost);
                trace_state();
                sensor.flush();
                if (serial) {
                    purge_live();
                }
                if (!controls.paused()) controls.acquire = true;
                controls.reset = false;
                if (!bridge.enabled()) std::cout << (agent.paused() ? "paused\n" : "resumed\n");
            }
            if (controls.acquire && !controls.paused()) {
                controls.acquire = false;
                if (!serial) acquire();
            } else if (!serial && reconnect.remaining(GetTickCount64(), !controls.paused() && !controls.locked) == 0) {
                // Same explicit device_path, new sensor generation and
                // health inquiry. No remembered presence or wake permit.
                if (NativePresenceActions::active_console(false)) acquire();
                if (!serial) reconnect.failed(GetTickCount64());
            }
            if (controls.feature_reload) {
                bridge.retire_developer();
                controls.feature_reload = false;
                try {
                    const auto candidate = bind_wake_route(read_config(config_path), port);
                    const bool changed = config.camera != candidate.camera || config.power != candidate.power ||
                        config.away_action != candidate.away_action;
                    if (changed) {
                        if (can_reuse_proof(candidate)) {
                            invalidate_policy_epoch();
                            sensor.flush();
                            purge_live();
                        } else forget_learned();
                        if (config.away_action != candidate.away_action)
                            power.allow_software_shade(candidate.away_action == AwayAction::software_shade);
                        config.camera = candidate.camera;
                        config.power = candidate.power;
                        config.away_action = candidate.away_action;
                    }
                    agent.controls(GetTickCount64(), candidate);
                } catch (const std::exception&) {}
            }
            if (controls.needs_reload()) {
                bridge.retire_developer();
                try {
                    auto candidate = bind_wake_route(read_config(config_path), port);
                    if (can_reuse_proof(candidate)) {
                        invalidate_policy_epoch();
                        sensor.flush();
                        purge_live();
                    } else forget_learned();
                    power.allow_software_shade(candidate.away_action == AwayAction::software_shade);
                    const bool motion = Control::system_reduced_motion();
                    agent.reconfigure(GetTickCount64(), candidate, motion);
                    controls.applied_reduced_motion = motion;
                    config = candidate;
                    calibration.reset();
                    trace_state();
                    if (!bridge.enabled()) std::cout << "config reloaded\n";
                } catch (const std::exception& error) {
                    if (!bridge.enabled()) std::cerr << "config unchanged. " << error.what() << '\n';
                }
            }
            if (!bridge.enabled() && controls.calibrate) {
                controls.calibrate = false;
                if (calibration) {
                    calibration.reset();
                    std::cout << "calibration canceled\n";
                } else if (!controls.paused()) {
                    agent.reset(GetTickCount64(), Reason::paused);
                    calibration.emplace(GetTickCount64(), config);
                    std::cout << "Clear the desk zone in 5 seconds. Sampling follows for 20 seconds.\n";
                }
            }
            if (calibration) {
                const auto result = calibration->result(GetTickCount64());
                if (result != Calibration::Result::waiting) {
                    if (result == Calibration::Result::complete) {
                        const auto [motion, still] = calibration->suggestions();
                        const auto print = [](const char* label, const Thresholds& bank) {
                            std::cout << label << '=';
                            for (std::size_t gate = 0; gate < bank.size(); ++gate) {
                                if (gate != 0) std::cout << ',';
                                std::cout << bank[gate];
                            }
                            std::cout << '\n';
                        };
                        std::cout << "Suggested empty-desk thresholds. Edit and reload to apply.\n";
                        print("motion", motion);
                        print("still", still);
                    } else {
                        std::cout << "Calibration ended early because sensor data was incomplete.\n";
                    }
                    calibration.reset();
                }
            }
            if (!bridge.enabled() && controls.status) {
                controls.status = false;
                if (agent.wake_blocked()) std::cout << "Sleep recovery blocked: console or display scope unverified. Use ordinary input.\n";
                if (const auto basis = agent.last_wake_basis()) {
                    std::cout << "Last wake request power evidence: "
                              << (*basis == SessionDisplay::unsubscribed ? "unknown fallback (no subscription)" :
                                  *basis == SessionDisplay::unknown ? "unknown fallback (no usable event)" :
                                  *basis == SessionDisplay::off ? "reported off" :
                                  *basis == SessionDisplay::dim ? "reported dim" : "reported on")
                              << ". Panel illumination unverified.\n";
                }
                if (config.away_action == AwayAction::software_shade) {
                    const auto result = agent.last_custom_wake();
                    std::cout << "Custom overlay " << (agent.software_shading() ? "active" : "inactive")
                              << ", last wake: " << (result == CustomWake::already_on ? "session reported lit" :
                                  result == CustomWake::requested ? "requested, panel unverified" :
                                  result == CustomWake::failed ? "request failed or unconfirmed" :
                                  result == CustomWake::suppressed ? "suppressed" : "none") << '\n';
                }
                std::cout << name(agent.presence().state()) << " "
                          << name(agent.presence().reason()) << " margin="
                          << agent.presence().margin() << (agent.paused() ? " paused" : "")
                          << (calibration ? " calibrating" : "") << '\n';
            }
            dismiss_on_activity();
            agent.tick(GetTickCount64());
            dismiss_on_activity();
            trace_state();

            bool reading = false;
            try {
                if (serial && serial->take_health_write_failure()) {
                    learned_probe.write_failed(generation);
                    learned_frames_epoch.reset();
                    recover_learned_stale = false;
                    agent.invalidate_learned();
                }
                learned_probe.tick(GetTickCount64());
                trace_learned();
                if (serial && !serial->health_transport_trusted()) {
                    throw std::runtime_error("USB timeout restoration unverified; retiring serial session");
                }
                if (serial && !serial->pending() && !controls.paused()) {
                    reading = true;
                    const auto bytes = serial->begin();
                    reading = false;
                    if (bytes) {
                        feed(*bytes);
                        continue;
                    }
                }
                std::array<HANDLE, 4> events{};
                const bool serial_pending = serial && serial->pending();
                DWORD count = 0;
                if (serial && serial->health_signal()) events[count++] = serial->health_signal();
                const DWORD read_index = count;
                if (serial_pending) events[count++] = serial->signal();
                if (const auto pending = camera.signal()) events[count++] = pending;
                if (developer_revoke.value) events[count++] = developer_revoke.value;
                auto wait = timeout(agent, calibration);
                if (const auto deadline = learned_probe.deadline()) {
                    const auto now = GetTickCount64();
                    wait = std::min<DWORD>(wait, static_cast<DWORD>(*deadline > now ? *deadline - now : 0));
                }
                if (serial) wait = serial->health_wait(wait);
                else if (const auto retry = reconnect.remaining(GetTickCount64(), !controls.paused() && !controls.locked))
                    wait = std::min<DWORD>(wait, static_cast<DWORD>(*retry));
                const auto result = MsgWaitForMultipleObjectsEx(count, events.data(),
                    agent.software_shading() && config.shade_dismiss_input ? std::min<DWORD>(wait, 80) : wait,
                                                                QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                if (result == WAIT_FAILED) system_error("waiting for USB or Windows events");
                // Dispatch queued system transitions before processing a completed read.
                if (serial_pending && result == WAIT_OBJECT_0 + read_index &&
                    !PeekMessageW(&message, nullptr, 0, 0, PM_NOREMOVE)) {
                    reading = true;
                    const auto bytes = serial->finish();
                    reading = false;
                    feed(bytes);
                }
            } catch (const std::exception& error) {
                if (!serial) throw;
                release();
                if (reading) reconnect.failed(GetTickCount64());
                calibration.reset();
                trace_state();
                if (!bridge.enabled()) std::cerr << error.what() << ". Waiting for USB re-enumeration.\n";
            }
        }
    } catch (...) {
        bridge.on_stop({});
        release();
        throw;
    }
}

int record_serial(const char* port) {
    const auto path = port_path(port);
    auto serial = std::make_unique<Serial>(path);
    std::cerr << "Recording. Enter lean, away, blip, return, sit, or stop. Start seated.\n";
    RecordingRun run(std::cout);
    run.recording.link(0, true);
    while (run.running()) {
        if (!serial) {
            std::this_thread::sleep_for(std::chrono::milliseconds(250));
            if (!run.running()) break;
            try { serial = std::make_unique<Serial>(path); }
            catch (const std::runtime_error&) { continue; }
            run.recording.link(run.now(), true);
        }
        try {
            if (!serial->pending()) {
                if (const auto data = serial->begin()) {
                    run.recording.ingest(run.now(), *data);
                    continue;
                }
            }
            const auto event = WaitForSingleObject(serial->signal(), 100);
            if (event == WAIT_TIMEOUT) continue;
            if (event != WAIT_OBJECT_0) system_error("waiting for USB data");
            run.recording.ingest(run.now(), serial->finish());
        } catch (const std::runtime_error&) {
            run.recording.link(run.now(), false);
            serial.reset();
        }
    }
    serial.reset();
    run.recording.finish(run.now());
    return 0;
}

static int record_attested_serial(Serial& serial, pressense::DesktopBridge* preview) {
    using namespace pressense;
    const auto read_batch = [&](auto&& consume, unsigned long wait_ms = 100) {
        if (!serial.pending()) {
            if (const auto data = serial.begin()) { consume(*data); return; }
        }
        const auto event = WaitForSingleObject(serial.signal(), wait_ms);
        if (event == WAIT_TIMEOUT) return;
        if (event != WAIT_OBJECT_0) system_error("waiting for verified radar data");
        consume(serial.finish());
    };
    if (preview) {
        // This endpoint has no Display, camera, power policy or control sink.
        struct PreviewReading {
            Presence state{Config{}};
            const Presence& presence() const { return state; }
            bool paused() const { return false; }
            bool display_ok() const { return false; }
        } view;
        using namespace verified_preview;
        try {
            const auto result = stream([&] { return serial.current(); },
                [&] { return preview->stopping(); }, [] { return GetTickCount64(); }, read_batch,
                [&](auto at) { preview->event(at, Link::attached); return true; },
                [&](auto at, const Sample& sample, auto verified_at, bool first) {
                    view.state.observe(at, sample);
                    if (!serial.current()) return SinkResult::stop;
                    return preview->preview_frame(at, view, sample, verified_at, first_report_ms, first,
                        [] { return GetTickCount64(); }) ? SinkResult::accept : SinkResult::drop;
                });
            if (result == Result::first_report_timeout) {
                preview->event(GetTickCount64(), Link::lost);
                std::cerr << "Verified bridge, but no fresh preview report within 1500 ms. Check radar power and UART, then validate again.\n";
                return 2;
            }
        } catch (const std::runtime_error&) {
            preview->event(GetTickCount64(), Link::lost);
            throw;
        }
        return serial.current() ? 0 : 2;
    }
    // Keep the file empty until same-handle verification succeeds. Receipt of
    // the flush is how the desktop starts its own operator countdown.
    RecordingRun run(std::cout);
    run.recording.link(0, true);
    std::cout.flush();
    if (!std::cout) return 2;
    while (run.running()) {
        read_batch([&](const auto bytes) { run.recording.ingest(run.now(), bytes); });
    }
    run.recording.finish(run.now());
    return 0;
}

int record_serial_verified(const char* port, const char* board, const char* firmware,
                           pressense::DesktopBridge* preview) {
    using namespace pressense;
    if (!calibrated::RadarHealthProbe::supports_route({port, port, board, firmware, 1})) {
        std::cerr << "The selected bridge metadata cannot be verified for learned capture.\n";
        return 2;
    }
    Serial serial(port_path(port));
    if (!verify_capture_handle(serial, port, board, firmware,
                               [preview] { return preview && preview->stopping(); })) {
        std::cerr << "Could not verify the selected bridge board, firmware and fresh radar reports.\n";
        return 2;
    }
    return record_attested_serial(serial, preview);
}

namespace pressense::exact_serial {
int record_verified(const SelectHealthRoute& select, const ContinueHealth& allowed, DesktopBridge& preview) {
    try {
        Transaction transport;
        const auto selected = negotiate(transport, select, allowed);
        if (!selected) return 2;
        Serial serial(transport, allowed);
        if (!verify_capture_handle(serial, selected->port.c_str(), selected->board.c_str(),
                                   selected->firmware.c_str(), [&preview] { return preview.stopping(); })) return 2;
        return record_attested_serial(serial, &preview);
    } catch (...) {
        return 2;
    }
}
} // namespace pressense::exact_serial

int screensaver_status() {
    const auto query = [](UINT action) -> std::optional<bool> {
        BOOL value = FALSE;
        if (!SystemParametersInfoW(action, 0, &value, 0)) return std::nullopt;
        return value != FALSE;
    };
    const SaverStatus status{
        query(SPI_GETSCREENSAVEACTIVE), query(SPI_GETSCREENSAVERRUNNING),
        query(SPI_GETSCREENSAVESECURE),
    };
    const auto report = [](std::optional<bool> state) {
        return state ? (*state ? "yes" : "no") : "unknown";
    };
    std::cout << "Screen saving enabled: " << report(status.enabled)
              << "\nConfigured saver path: " << (WindowsSaverClose::configured() ? "yes" : "no")
              << "\nSaver running: " << report(status.running)
              << "\nSecure resume: " << report(status.secure_resume)
              << '\n' << saver_resume_guidance(status, session_unlocked())
              << "\nAutomatic dismissal profile: "
              << (WindowsSaverClose::close_supported() ? "Wallpaper Engine" : "unsupported")
              << ". Requires a verified fullscreen saver on an unlocked local console, "
                 "non-password policy and authorization for all active displays.\n";
    return status.enabled && status.running && status.secure_resume ? 0 : 1;
}
