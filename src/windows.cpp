#include <random>
#include "camera_windows.hpp"
#include "desktop_bridge.hpp"
#include "display_groups.hpp"
#include "monitor_input.hpp"
#include "calibration.hpp"
#include "session.hpp"
#include "windows_saver_close.hpp"
#include "recording.hpp"
#include "calibrated_capture_proof.hpp"

#include <windows.h>
#include "windows_health_write.hpp"
#include <dbt.h>
#include <highlevelmonitorconfigurationapi.h>
#include <lowlevelmonitorconfigurationapi.h>
#include <physicalmonitorenumerationapi.h>
#include <wtsapi32.h>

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

namespace {

using namespace pressense;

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

struct Output {
    std::wstring source;
    std::wstring label;
    std::wstring path;
    bool known_sdr;
    bool cloned;
    DISPLAYCONFIG_RATIONAL configured_rate;
    DISPLAYCONFIG_2DREGION active_size;
    bool color_known;
};

std::vector<Output> active_outputs() {
    constexpr auto flags = QDC_ONLY_ACTIVE_PATHS;
    for (int attempt = 0; attempt < 3; ++attempt) {
        UINT32 paths_count = 0;
        UINT32 modes_count = 0;
        if (GetDisplayConfigBufferSizes(flags, &paths_count, &modes_count) != ERROR_SUCCESS) break;
        std::vector<DISPLAYCONFIG_PATH_INFO> paths(paths_count);
        std::vector<DISPLAYCONFIG_MODE_INFO> modes(modes_count);
        const auto result = QueryDisplayConfig(flags, &paths_count, paths.data(),
                                               &modes_count, modes.data(), nullptr);
        if (result == ERROR_INSUFFICIENT_BUFFER) continue;
        if (result != ERROR_SUCCESS) break;
        paths.resize(paths_count);
        modes.resize(modes_count);

        std::vector<Output> outputs;
        for (const auto& path : paths) {
            DISPLAYCONFIG_SOURCE_DEVICE_NAME source{};
            source.header = {DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, sizeof(source),
                             path.sourceInfo.adapterId, path.sourceInfo.id};
            DISPLAYCONFIG_TARGET_DEVICE_NAME target{};
            target.header = {DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, sizeof(target),
                             path.targetInfo.adapterId, path.targetInfo.id};
            if (DisplayConfigGetDeviceInfo(&source.header) != ERROR_SUCCESS) {
                throw std::runtime_error("could not identify every active display source");
            }
            DisplayConfigGetDeviceInfo(&target.header);
            DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO color{};
            color.header = {DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, sizeof(color),
                            path.targetInfo.adapterId, path.targetInfo.id};
            const bool color_known = DisplayConfigGetDeviceInfo(&color.header) == ERROR_SUCCESS;
            const bool sdr = color_known && !color.advancedColorEnabled;
            DISPLAYCONFIG_2DREGION size{};
            const auto index = path.targetInfo.modeInfoIdx;
            if (index < modes.size() && modes[index].infoType == DISPLAYCONFIG_MODE_INFO_TYPE_TARGET) {
                size = modes[index].targetMode.targetVideoSignalInfo.activeSize;
            }
            const auto same_source = [&](const DISPLAYCONFIG_PATH_INFO& other) {
                return path.sourceInfo.id == other.sourceInfo.id &&
                       path.sourceInfo.adapterId.LowPart == other.sourceInfo.adapterId.LowPart &&
                       path.sourceInfo.adapterId.HighPart == other.sourceInfo.adapterId.HighPart;
            };
            const bool cloned = std::count_if(paths.begin(), paths.end(), same_source) > 1;
            outputs.push_back({source.viewGdiDeviceName, target.monitorFriendlyDeviceName,
                               target.monitorDevicePath, sdr, cloned,
                               path.targetInfo.targetAvailable ? path.targetInfo.refreshRate : DISPLAYCONFIG_RATIONAL{}, size, color_known});
        }
        return outputs;
    }
    throw std::runtime_error("could not query active display paths");
}

struct MonitorRect {
    std::wstring source;
    RECT rect{};
    HMONITOR monitor = nullptr;
};

BOOL CALLBACK find_rect(HMONITOR monitor, HDC, LPRECT, LPARAM opaque) {
    auto& target = *reinterpret_cast<MonitorRect*>(opaque);
    MONITORINFOEXW info{};
    info.cbSize = sizeof(info);
    if (GetMonitorInfoW(monitor, reinterpret_cast<MONITORINFO*>(&info)) && target.source == info.szDevice) {
        target.rect = info.rcMonitor;
        target.monitor = monitor;
        return FALSE;
    }
    return TRUE;
}

std::wstring parse_monitor_path(const char* argument) {
    std::wstring path;
    for (; *argument != '\0'; ++argument) {
        if (static_cast<unsigned char>(*argument) > 127) {
            throw std::runtime_error("copy the ASCII monitor path from pressense monitors");
        }
        path += static_cast<wchar_t>(*argument);
    }
    if (path.empty()) throw std::runtime_error("empty monitor path");
    return path;
}

MonitorRect resolve_monitor(const std::wstring& path, bool require_sdr) {
    const auto outputs = active_outputs();
    const auto matches = [&](const Output& out) { return _wcsicmp(path.c_str(), out.path.c_str()) == 0; };
    const auto match = std::find_if(outputs.begin(), outputs.end(), matches);
    if (match == outputs.end() || match->cloned ||
        std::count_if(outputs.begin(), outputs.end(), matches) != 1) {
        throw std::runtime_error("select one matching, non-cloned monitor");
    }
    if (require_sdr && !match->known_sdr) throw std::runtime_error("overlay requires known SDR mode");
    MonitorRect target{match->source};
    EnumDisplayMonitors(nullptr, nullptr, find_rect, reinterpret_cast<LPARAM>(&target));
    if (!target.monitor || target.rect.right <= target.rect.left || target.rect.bottom <= target.rect.top) {
        throw std::runtime_error("monitor bounds unavailable");
    }
    return target;
}

LRESULT CALLBACK shade_proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_NCHITTEST) return HTTRANSPARENT;
    if (message == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    return DefWindowProcW(window, message, wparam, lparam);
}

class NativeRequest {
public:
    explicit NativeRequest(POWER_REQUEST_TYPE kind) : kind_(kind) {}
    ~NativeRequest() { (void)set(false); }
    NativeRequest(const NativeRequest&) = delete;
    NativeRequest& operator=(const NativeRequest&) = delete;

    bool set(bool enabled) {
        if (!enabled) {
            if (handle_ != INVALID_HANDLE_VALUE) {
                (void)PowerClearRequest(handle_, kind_);
                CloseHandle(handle_);
                handle_ = INVALID_HANDLE_VALUE;
            }
            return true;
        }
        if (handle_ != INVALID_HANDLE_VALUE) return true;
        wchar_t description[] = L"PresSense detected presence";
        REASON_CONTEXT context{};
        context.Version = POWER_REQUEST_CONTEXT_VERSION;
        context.Flags = POWER_REQUEST_CONTEXT_SIMPLE_STRING;
        context.Reason.SimpleReasonString = description;
        handle_ = PowerCreateRequest(&context);
        if (handle_ == INVALID_HANDLE_VALUE) return false;
        if (PowerSetRequest(handle_, kind_)) return true;
        CloseHandle(handle_);
        handle_ = INVALID_HANDLE_VALUE;
        return false;
    }

private:
    const POWER_REQUEST_TYPE kind_;
    HANDLE handle_ = INVALID_HANDLE_VALUE;
};

bool session_available(bool allow_locked);
bool session_unlocked() { return session_available(false); }

class NativePresenceActions final : public ActionBackend, public ConsoleDisplayPower {
public:
    NativePresenceActions(HWND window, const bool& inactive) : window_(window), inactive_(inactive) {}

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
        if (action == AwayAction::software_shade) return shade_hotkey_;
        if (action == AwayAction::os_idle) return false;
        if (!alert_scope_) alert_scope_ = covers_console(selected);
        return *alert_scope_;
    }

    bool supports_software_shade() const override {
        DWORD session = 0;
        return shade_hotkey_ && !GetSystemMetrics(SM_REMOTESESSION) && session_unlocked() &&
               ProcessIdToSessionId(GetCurrentProcessId(), &session) && session == WTSGetActiveConsoleSessionId();
    }

    bool camera_session_unlocked() const override { return session_unlocked(); }
    bool supports_lock() const override { return true; }
    bool lock_session() override { return LockWorkStation() != FALSE; }

    bool supports_sleep(std::span<const std::string> selected) const override {
        DWORD session = 0;
        if (inactive_ || GetSystemMetrics(SM_REMOTESESSION) || !session_available(true) || !ProcessIdToSessionId(GetCurrentProcessId(), &session) ||
            session != WTSGetActiveConsoleSessionId()) return false;
        return covers_console(selected);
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

    bool supports_learned_saver() const override { return true; }

    void start_system_saver(std::span<const std::string> selected) override {
        (void)request_system_saver_start(selected);
    }

    bool request_system_saver_start(std::span<const std::string> selected) override {
        SaverScope scope{*this, selected};
        WindowsSaverClose saver(check_saver_scope, &scope);
        if (saver.running()) return false;
        const bool dispatched = saver.start(window_);
        std::cerr << (dispatched ? "Windows saver start requested.\n" :
                     "Windows saver start refused: policy, scope or configured image unavailable.\n");
        return dispatched;
    }

    void close_system_saver(std::span<const std::string> selected) override {
        (void)request_system_saver_close(selected);
    }

    bool request_system_saver_close(std::span<const std::string> selected) override {
        SaverScope scope{*this, selected};
        WindowsSaverClose saver(check_saver_scope, &scope);
        SaverCloseEpisode episode; // DisplayFleet owns the one attempt per observed episode.
        const auto result = episode.confirmed_return(saver, true);
        std::cerr << (result == SaverCloseResult::dispatched ? "Windows saver close dispatched.\n" :
                     result == SaverCloseResult::failed ? "Windows saver close failed or timed out.\n" :
                     "Windows saver close refused: Wallpaper Engine fullscreen saver could not be verified.\n");
        return result == SaverCloseResult::dispatched;
    }

    bool sleep_displays() override {
        (void)DefWindowProcW(window_, WM_SYSCOMMAND, SC_MONITORPOWER, 2);
        return true; // Dispatch has no panel acknowledgement.
    }

    bool wake_displays() override {
        (void)DefWindowProcW(window_, WM_SYSCOMMAND, SC_MONITORPOWER, static_cast<LPARAM>(-1));
        // One-shot request only. Acceptance does not confirm panel illumination.
        return SetThreadExecutionState(ES_DISPLAY_REQUIRED) != 0;
    }

private:
    HWND window_;
    const bool& inactive_;
    struct SaverScope {
        const NativePresenceActions& power;
        std::span<const std::string> selected;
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
    explicit NativeDisplay(const char* path, bool report) : report_(report) {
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
            ShowWindow(window_.value, SW_HIDE);
            shaded_ = false;
            return true;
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
        if (!shaded_ && !SetWindowPos(window_.value, HWND_TOPMOST, bounds_.left, bounds_.top,
                                     bounds_.right - bounds_.left, bounds_.bottom - bounds_.top,
                                     SWP_NOACTIVATE | SWP_SHOWWINDOW)) return false;
        shaded_ = true;
        return true;
    }

private:
    bool report_;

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
    bool shaded_ = false;
    int coverage_ = 1000;
    Animation pattern_ = Animation::instant;
};

std::wstring port_path(const char* port) {
    const std::string_view name(port);
    unsigned index = 0;
    if (!name.starts_with("COM") || name.size() <= 3 || name.size() > 8 ||
        name[3] < '1' || name[3] > '9') {
        throw std::runtime_error("expected COM followed by a positive port number");
    }
    for (const char digit : name.substr(3)) {
        if (digit < '0' || digit > '9') throw std::runtime_error("invalid COM port");
        index = index * 10 + static_cast<unsigned>(digit - '0');
    }
    return L"\\\\.\\COM" + std::to_wstring(index);
}

HANDLE open_port(const std::wstring& device) {
    const auto handle = CreateFileW(device.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
                                    OPEN_EXISTING, FILE_FLAG_OVERLAPPED, nullptr);
    if (handle == INVALID_HANDLE_VALUE) system_error("opening USB COM port");
    return handle;
}

class Serial {
public:
    explicit Serial(const std::wstring& port)
        : port_(open_port(port)), event(CreateEventW(nullptr, TRUE, FALSE, nullptr)) {
        if (!event.value) system_error("creating serial event");

        DCB settings{};
        settings.DCBlength = sizeof(settings);
        if (!GetCommState(port_.value, &settings)) system_error("reading COM settings");
        settings.BaudRate = CBR_115200;
        settings.ByteSize = 8;
        settings.Parity = NOPARITY;
        settings.StopBits = ONESTOPBIT;
        settings.fBinary = TRUE;
        settings.fParity = FALSE;
        settings.fOutxCtsFlow = FALSE;
        settings.fOutxDsrFlow = FALSE;
        settings.fDtrControl = DTR_CONTROL_DISABLE;
        settings.fRtsControl = RTS_CONTROL_DISABLE;
        settings.fDsrSensitivity = FALSE;
        settings.fOutX = FALSE;
        settings.fInX = FALSE;
        settings.fErrorChar = FALSE;
        settings.fNull = FALSE;
        settings.fAbortOnError = FALSE;
        COMMTIMEOUTS timeouts{};
        if (!SetCommState(port_.value, &settings) || !SetCommTimeouts(port_.value, &timeouts)) {
            system_error("configuring USB COM port");
        }
        operation_.hEvent = event.value;
        purge();
    }

    ~Serial() {
        health_.invalidate();
        if (pending_) {
            CancelIoEx(port_.value, &operation_);
            DWORD discarded = 0;
            GetOverlappedResult(port_.value, &operation_, &discarded, TRUE);
        }
    }

    void purge() {
        health_.invalidate(); // Cancel only this inquiry, never abort or clear unrelated TX.
        if (!PurgeComm(port_.value, PURGE_RXABORT | PURGE_RXCLEAR)) system_error("flushing USB input");
        if (pending_) {
            DWORD discarded = 0;
            GetOverlappedResult(port_.value, &operation_, &discarded, TRUE);
            pending_ = false;
        }
        next_size_ = 1;
    }

    // Called only by the explicit learned-route attach path. True means
    // complete or queued, never proof of identity or a successful reply.
    bool begin_health_request(std::span<const char, 14> packet, Millis now) noexcept {
        return health_.begin(packet, now);
    }
    // A failed inquiry is not proof that no bytes went out. Never retry on
    // this handle. Only a failed policy rollback also invalidates serial reads.
    bool health_transport_trusted() const noexcept { return health_.trusted(); }
    bool take_health_write_failure() noexcept {
        service_health_write();
        return health_.take_failure();
    }
    void service_health_write() noexcept {
        if (health_.signal()) health_.service(GetTickCount64());
    }
    HANDLE health_signal() const noexcept { return health_.signal(); }
    DWORD health_wait(DWORD other) const noexcept {
        return health_.signal() ? health_.limit(other, GetTickCount64()) : other;
    }

    HANDLE port() const { return port_.value; }
    HANDLE signal() const { return event.value; }
    bool pending() const { return pending_; }

    // Start with a one-byte interruptible read. Drain the bytes already queued in a
    // second read, capped at a fixed buffer size, before waiting for the next byte.
    std::optional<std::span<const std::uint8_t>> begin() {
        ResetEvent(event.value);
        DWORD used = 0;
        if (ReadFile(port_.value, bytes_.data(), next_size_, &used, &operation_)) return complete(used);
        if (GetLastError() != ERROR_IO_PENDING) system_error("reading USB input");
        pending_ = true;
        return std::nullopt;
    }

    std::span<const std::uint8_t> finish() {
        DWORD used = 0;
        const auto success = GetOverlappedResult(port_.value, &operation_, &used, FALSE);
        pending_ = false;
        if (!success) system_error("completing USB read");
        return complete(used);
    }

private:
    std::span<const std::uint8_t> complete(DWORD used) {
        COMSTAT status{};
        DWORD errors = 0;
        if (!ClearCommError(port_.value, &errors, &status)) system_error("checking USB input");
        if (used == 0 || errors != 0) throw std::runtime_error("USB read stopped or reported a line error");
        next_size_ = std::clamp<DWORD>(status.cbInQue, 1, static_cast<DWORD>(bytes_.size()));
        return {bytes_.data(), used};
    }

    Handle port_;
    WindowsHealthWrite health_{port_.value};
    Handle event;
    OVERLAPPED operation_{};
    std::array<std::uint8_t, 256> bytes_{};
    DWORD next_size_ = 1;
    bool pending_ = false;
};

struct Control {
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
            controls->locked = wparam == WTS_SESSION_LOCK;
            controls->lock_changed = true;
        } else if (wparam == WTS_CONSOLE_DISCONNECT || wparam == WTS_REMOTE_DISCONNECT ||
                   wparam == WTS_CONSOLE_CONNECT || wparam == WTS_REMOTE_CONNECT) {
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
            controls->suspended = wparam == PBT_APMSUSPEND;
            controls->suspended_boundary = true;
            controls->reset = true;
        }
        return TRUE;
    case WM_SETTINGCHANGE:
        controls->reload = true;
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

bool session_available(bool allow_locked) {
    WCHAR* bytes = nullptr;
    DWORD length = 0;
    if (!WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION,
                                     WTSSessionInfoEx, &bytes, &length)) return false;
    const auto* info = reinterpret_cast<const WTSINFOEXW*>(bytes);
    const bool available = info && length >= sizeof(*info) && info->Level == 1 &&
                          info->Data.WTSInfoExLevel1.SessionState == WTSActive &&
                          (info->Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_UNLOCK ||
                           (allow_locked && info->Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_LOCK));
    WTSFreeMemory(bytes);
    return available;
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
    for (const auto& output : active_outputs()) {
        std::wcout << output.label << L"  " << output.source
                   << (output.known_sdr ? L"  SDR  " : L"  advanced color or unknown  ")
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
    const auto system_reduced_motion = [] {
        BOOL animations = TRUE;
        return SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &animations, 0) && !animations;
    };
    auto config = bind_wake_route(read_config(config_path), port);
    if ((monitor_path || group_path) && !SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)) {
        system_error("enabling per-monitor DPI awareness");
    }
    register_windows();
    std::unique_ptr<Serial> serial;
    Control controls;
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

    NativeDisplay display(monitor_path, !bridge.enabled());
    NativePresenceActions power(control.value, controls.inactive);
    power.allow_software_shade(config.away_action == AwayAction::software_shade);
    PresenceActions actions(config.power, power);
    WindowsCameraProbe camera;
    DisplayFleet agent(config, display, group_path ? read_display_groups(group_path) : std::vector<DisplayBinding>{},
        [&](const char* id) { return std::make_unique<NativeDisplay>(id, !bridge.enabled()); },
        system_reduced_motion(), &actions, &power, monitor_path, &camera,
        [&](Millis time, CameraPhase phase, CameraResult verdict, Millis elapsed) {
            if (bridge.enabled()) bridge.camera(time, phase, verdict, elapsed);
            else std::cout << "camera " << name(phase) << ' ' << name(verdict) << ' ' << elapsed << "ms" << std::endl;
        });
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
    const auto acquire = [&] {
        try {
            serial = std::make_unique<Serial>(device_path);
        } catch (const std::exception& error) {
            if (!bridge.enabled()) std::cerr << error.what() << ". Waiting for the selected COM port.\n";
            return;
        }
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
    const auto trace_state = [&] {
        if (bridge.enabled()) return;
        if (agent.presence().state() != previous) {
            previous = agent.presence().state();
            std::cout << name(previous) << " " << name(agent.presence().reason()) << std::endl;
        }
    };
    const auto feed = [&](std::span<const std::uint8_t> bytes) {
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
                forget_learned();
                agent.reset(GetTickCount64(), Reason::display_changed);
                bridge.event(GetTickCount64(), controls.paused() ? Link::hold : serial ? Link::resumed : Link::lost);
                sensor.flush();
                if (serial) {
                    try { serial->purge(); } catch (const std::exception&) { release(); }
                }
                controls.changed_display = false;
                trace_state();
            }
            if (controls.lock_changed) {
                if (!controls.locked) {
                    // A normal OS unlock resets logical evidence. Keep only
                    // already-proven source identity on this same live handle.
                    if (can_reuse_proof(config)) {
                        invalidate_policy_epoch();
                        sensor.flush();
                        try { serial->purge(); } catch (const std::exception&) { release(); }
                    } else forget_learned();
                }
                agent.session_locked(GetTickCount64(), controls.locked);
                if (controls.locked) bridge.clear_alerts(GetTickCount64());
                calibration.reset();
                controls.lock_changed = false;
                trace_state();
            }
            if (controls.reset) {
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
                    try { serial->purge(); } catch (const std::exception&) { release(); }
                }
                if (!controls.paused()) controls.acquire = true;
                controls.reset = false;
                if (!bridge.enabled()) std::cout << (agent.paused() ? "paused\n" : "resumed\n");
            }
            if (controls.acquire && !controls.paused()) {
                controls.acquire = false;
                if (!serial) acquire();
            }
            if (controls.feature_reload) {
                controls.feature_reload = false;
                try {
                    const auto candidate = bind_wake_route(read_config(config_path), port);
                    const bool changed = config.camera != candidate.camera || config.power != candidate.power ||
                        config.away_action != candidate.away_action;
                    if (changed) {
                        if (can_reuse_proof(candidate)) {
                            invalidate_policy_epoch();
                            sensor.flush();
                            try { serial->purge(); } catch (const std::exception&) { release(); }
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
            if (controls.reload) {
                controls.reload = false;
                try {
                    auto candidate = bind_wake_route(read_config(config_path), port);
                    if (can_reuse_proof(candidate)) {
                        invalidate_policy_epoch();
                        sensor.flush();
                        try { serial->purge(); } catch (const std::exception&) { release(); }
                    } else forget_learned();
                    power.allow_software_shade(candidate.away_action == AwayAction::software_shade);
                    agent.reconfigure(GetTickCount64(), candidate, system_reduced_motion());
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
                    if (const auto bytes = serial->begin()) {
                        feed(*bytes);
                        continue;
                    }
                }
                std::array<HANDLE, 3> events{};
                const bool serial_pending = serial && serial->pending();
                DWORD count = 0;
                if (serial && serial->health_signal()) events[count++] = serial->health_signal();
                const DWORD read_index = count;
                if (serial_pending) events[count++] = serial->signal();
                if (const auto pending = camera.signal()) events[count++] = pending;
                auto wait = timeout(agent, calibration);
                if (const auto deadline = learned_probe.deadline()) {
                    const auto now = GetTickCount64();
                    wait = std::min<DWORD>(wait, static_cast<DWORD>(*deadline > now ? *deadline - now : 0));
                }
                if (serial) wait = serial->health_wait(wait);
                const auto result = MsgWaitForMultipleObjectsEx(count, events.data(),
                    agent.software_shading() && config.shade_dismiss_input ? std::min<DWORD>(wait, 80) : wait,
                                                                QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                if (result == WAIT_FAILED) system_error("waiting for USB or Windows events");
                // Dispatch queued system transitions before processing a completed read.
                if (serial_pending && result == WAIT_OBJECT_0 + read_index &&
                    !PeekMessageW(&message, nullptr, 0, 0, PM_NOREMOVE)) feed(serial->finish());
            } catch (const std::exception& error) {
                if (!serial) throw;
                release();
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

// This runs on the already-owned exclusive Serial object. It never opens,
// resets or purges a device. A new connection must use a new nonce and proof.
static bool verify_capture_handle(Serial& serial, const char* port, const char* board,
                                  const char* firmware, const pressense::DesktopBridge* preview) {
    using pressense::calibrated::OwnedCaptureProof;
    std::array<char, 8> nonce{};
    std::random_device random;
    std::uniform_int_distribution<unsigned> nibble(0, 15);
    for (char& c : nonce) c = "0123456789abcdef"[nibble(random)];
    constexpr std::uint64_t epoch = 1; // one handle and one proof in this process
    const auto started = GetTickCount64();
    OwnedCaptureProof proof({port, port, board, firmware, epoch},
                            std::string_view(nonce.data(), nonce.size()), started);
    const auto request = proof.request(epoch, started);
    if (!request || !serial.begin_health_request(*request, started)) return false;
    while (proof.state() == OwnedCaptureProof::State::verifying && (!preview || !preview->stopping())) {
        const bool failed = serial.take_health_write_failure() || !serial.health_transport_trusted();
        proof.service(epoch, GetTickCount64(), failed ? OwnedCaptureProof::WriteStatus::failed :
            serial.health_signal() ? OwnedCaptureProof::WriteStatus::pending : OwnedCaptureProof::WriteStatus::complete);
        if (proof.state() != OwnedCaptureProof::State::verifying) break;
        if (!serial.pending()) {
            if (const auto data = serial.begin()) {
                (void)proof.receive(epoch, GetTickCount64(), *data);
                continue;
            }
        }
        const auto ready = WaitForSingleObject(serial.signal(), serial.health_wait(25));
        if (ready == WAIT_TIMEOUT) continue;
        if (ready != WAIT_OBJECT_0) system_error("waiting for verified radar data");
        (void)proof.receive(epoch, GetTickCount64(), serial.finish());
    }
    return proof.state() == OwnedCaptureProof::State::ready;
}

int record_serial_verified(const char* port, const char* board, const char* firmware,
                           pressense::DesktopBridge* preview) {
    using namespace pressense;
    if (!calibrated::RadarHealthProbe::supports_route({port, port, board, firmware, 1})) {
        std::cerr << "The selected bridge metadata cannot be verified for learned capture.\n";
        return 2;
    }
    Serial serial(port_path(port));
    if (!verify_capture_handle(serial, port, board, firmware, preview)) {
        std::cerr << "Could not verify the selected bridge board, firmware and fresh radar reports.\n";
        return 2;
    }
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
        RadarParser parser;
        // The proof batch is discarded. Bound startup independently of proof
        // and normal streaming, including silent or malformed reads.
        const auto verified_at = GetTickCount64();
        constexpr std::uint64_t first_report_ms = 1500;
        bool awaiting_first = true;
        preview->event(verified_at, Link::attached);
        try {
            while (!preview->stopping()) {
                const auto now = GetTickCount64();
                const auto elapsed = now - verified_at;
                if (awaiting_first && elapsed >= first_report_ms) {
                    preview->event(now, Link::lost);
                    std::cerr << "Verified bridge, but no fresh preview report within 1500 ms. Check radar power and UART, then validate again.\n";
                    return 2;
                }
                const auto wait_ms = awaiting_first
                    ? static_cast<unsigned long>(std::min<std::uint64_t>(100, first_report_ms - elapsed))
                    : 100UL;
                read_batch([&](const auto bytes) {
                    const auto received = GetTickCount64();
                    if (preview->stopping() || (awaiting_first &&
                        (received <= verified_at || received - verified_at >= first_report_ms))) return;
                    for (const auto byte : bytes) {
                        if (const auto report = parser.push(byte)) {
                            const auto at = GetTickCount64();
                            if (preview->stopping() || (awaiting_first && at - verified_at >= first_report_ms)) return;
                            view.state.observe(at, report->sample);
                            if (preview->preview_frame(at, view, report->sample, verified_at,
                                    first_report_ms, awaiting_first, [] { return GetTickCount64(); })) {
                                awaiting_first = false;
                            }
                        }
                    }
                }, wait_ms);
            }
        } catch (const std::runtime_error&) {
            preview->event(GetTickCount64(), Link::lost);
            throw;
        }
        return 0;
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
