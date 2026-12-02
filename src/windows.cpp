#include "calibration.hpp"

#include <windows.h>
#include <dbt.h>
#include <highlevelmonitorconfigurationapi.h>
#include <physicalmonitorenumerationapi.h>
#include <wtsapi32.h>

#include <array>
#include <cwchar>
#include <iostream>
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

struct Output {
    std::wstring source;
    std::wstring label;
    std::wstring path;
    bool known_sdr;
    bool cloned;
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

        std::vector<Output> outputs;
        for (const auto& path : paths) {
            DISPLAYCONFIG_SOURCE_DEVICE_NAME source{};
            source.header = {DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, sizeof(source),
                             path.sourceInfo.adapterId, path.sourceInfo.id};
            DISPLAYCONFIG_TARGET_DEVICE_NAME target{};
            target.header = {DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, sizeof(target),
                             path.targetInfo.adapterId, path.targetInfo.id};
            if (DisplayConfigGetDeviceInfo(&source.header) != ERROR_SUCCESS) continue;
            DisplayConfigGetDeviceInfo(&target.header);
            DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO color{};
            color.header = {DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, sizeof(color),
                            path.targetInfo.adapterId, path.targetInfo.id};
            const bool sdr = DisplayConfigGetDeviceInfo(&color.header) == ERROR_SUCCESS &&
                             !color.advancedColorEnabled;
            const auto same_source = [&](const DISPLAYCONFIG_PATH_INFO& other) {
                return path.sourceInfo.id == other.sourceInfo.id &&
                       path.sourceInfo.adapterId.LowPart == other.sourceInfo.adapterId.LowPart &&
                       path.sourceInfo.adapterId.HighPart == other.sourceInfo.adapterId.HighPart;
            };
            const bool cloned = std::count_if(paths.begin(), paths.end(), same_source) > 1;
            outputs.push_back({source.viewGdiDeviceName, target.monitorFriendlyDeviceName,
                               target.monitorDevicePath, sdr, cloned});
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

class NativeDisplay : public Display {
public:
    explicit NativeDisplay(const char* path) {
        if (!path) return;
        path_ = parse_monitor_path(path);
        resolve_monitor(path_, true);
        window_.value = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE |
                                       WS_EX_TOOLWINDOW, shade_class, L"", WS_POPUP,
                                       0, 0, 0, 0, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
        if (!window_.value) system_error("creating overlay");
    }

    bool shade(Shade shade) override {
        const auto percent = shade.opacity;
        if (path_.empty()) {
            if (percent == 0) std::cout << "dry-run restored\n";
            else if (!shaded_) std::cout << "dry-run shading\n";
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
                std::cerr << error.what() << '\n';
                return false;
            }
        }
        if (shade.coverage != coverage_ && !set_coverage(shade.coverage)) return false;
        const auto alpha = static_cast<BYTE>((255 * percent + 50) / 100);
        if (!SetLayeredWindowAttributes(window_.value, 0, alpha, LWA_ALPHA)) return false;
        if (!shaded_ && !SetWindowPos(window_.value, HWND_TOPMOST, bounds_.left, bounds_.top,
                                     bounds_.right - bounds_.left, bounds_.bottom - bounds_.top,
                                     SWP_NOACTIVATE | SWP_SHOWWINDOW)) return false;
        shaded_ = true;
        return true;
    }

private:
    bool set_coverage(int coverage) {
        if (coverage == 1000) {
            if (!SetWindowRgn(window_.value, nullptr, TRUE)) return false;
        } else {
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
        }
        coverage_ = coverage;
        return true;
    }

    std::wstring path_;
    Window window_{nullptr};
    RECT bounds_{};
    bool shaded_ = false;
    int coverage_ = 1000;
};

HANDLE open_port(const char* port) {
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
    const auto device = L"\\\\.\\COM" + std::to_wstring(index);
    return CreateFileW(device.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
                       OPEN_EXISTING, FILE_FLAG_OVERLAPPED, nullptr);
}

class Serial {
public:
    explicit Serial(const char* port)
        : port_(open_port(port)), event(CreateEventW(nullptr, TRUE, FALSE, nullptr)) {
        if (port_.value == INVALID_HANDLE_VALUE) system_error("opening USB COM port");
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
        if (pending_) {
            CancelIoEx(port_.value, &operation_);
            DWORD discarded = 0;
            GetOverlappedResult(port_.value, &operation_, &discarded, TRUE);
        }
    }

    void purge() {
        // This run loop does not submit any write operations.
        if (!PurgeComm(port_.value, PURGE_RXABORT | PURGE_RXCLEAR)) system_error("flushing USB input");
        if (pending_) {
            DWORD discarded = 0;
            GetOverlappedResult(port_.value, &operation_, &discarded, TRUE);
            pending_ = false;
        }
        next_size_ = 1;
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
    Handle event;
    OVERLAPPED operation_{};
    std::array<std::uint8_t, 256> bytes_{};
    DWORD next_size_ = 1;
    bool pending_ = false;
};

struct Control {
    bool quit = false;
    bool changed_display = false;
    bool removed = false;
    bool locked = false;
    bool suspended = false;
    bool manual = false;
    bool reset = false;
    bool reload = false;
    bool status = false;
    bool calibrate = false;

    bool paused() const { return locked || suspended || manual; }
};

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
        controls->changed_display = true;
        return 0;
    case WM_DEVICECHANGE:
        if (wparam == DBT_DEVICEREMOVEPENDING || wparam == DBT_DEVICEREMOVECOMPLETE) {
            const auto* info = reinterpret_cast<const DEV_BROADCAST_HDR*>(lparam);
            if (info && info->dbch_devicetype == DBT_DEVTYP_HANDLE) controls->removed = true;
        }
        return TRUE;
    case WM_WTSSESSION_CHANGE:
        if (wparam == WTS_SESSION_LOCK || wparam == WTS_SESSION_UNLOCK ||
            wparam == WTS_CONSOLE_DISCONNECT || wparam == WTS_REMOTE_DISCONNECT) {
            controls->locked = wparam != WTS_SESSION_UNLOCK;
            controls->reset = true;
        }
        return 0;
    case WM_POWERBROADCAST:
        if (wparam == PBT_APMSUSPEND || wparam == PBT_APMRESUMEAUTOMATIC ||
            wparam == PBT_APMRESUMESUSPEND) {
            controls->suspended = wparam == PBT_APMSUSPEND;
            controls->reset = true;
        }
        return TRUE;
    case WM_HOTKEY:
        if (wparam == pause_key) { controls->manual = !controls->manual; controls->reset = true; }
        if (wparam == reload_key) controls->reload = true;
        if (wparam == status_key) controls->status = true;
        if (wparam == calibration_key) controls->calibrate = true;
        return 0;
    }
    return DefWindowProcW(window, message, wparam, lparam);
}

bool session_unlocked() {
    WCHAR* bytes = nullptr;
    DWORD length = 0;
    if (!WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION,
                                     WTSSessionInfoEx, &bytes, &length)) return false;
    const auto* info = reinterpret_cast<const WTSINFOEXW*>(bytes);
    const bool unlocked = length >= sizeof(*info) && info->Level == 1 &&
                          info->Data.WTSInfoExLevel1.SessionState == WTSActive &&
                          info->Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_UNLOCK;
    WTSFreeMemory(bytes);
    return unlocked;
}

struct Notifications {
    HWND window;
    HDEVNOTIFY device = nullptr;
    ~Notifications() {
        if (device) UnregisterDeviceNotification(device);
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

DWORD timeout(const Agent& agent, const std::optional<Calibration>& calibration) {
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

int live(const char* port, const char* config_path, const char* monitor_path) {
    auto config = read_config(config_path);
    if (monitor_path && !SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)) {
        system_error("enabling per-monitor DPI awareness");
    }
    register_windows();
    Serial serial(port);
    Control controls;
    Window control{CreateWindowExW(0, control_class, L"PresSense", WS_OVERLAPPED,
                                  0, 0, 0, 0, nullptr, nullptr, GetModuleHandleW(nullptr), &controls)};
    if (!control.value) system_error("creating control window");
    Notifications notifications{control.value};
    if (!WTSRegisterSessionNotification(control.value, NOTIFY_FOR_THIS_SESSION)) {
        system_error("subscribing to session changes");
    }
    controls.locked = !session_unlocked();
    if (controls.locked) throw std::runtime_error("start PresSense in an unlocked interactive session");

    DEV_BROADCAST_HANDLE filter{};
    filter.dbch_size = sizeof(filter);
    filter.dbch_devicetype = DBT_DEVTYP_HANDLE;
    filter.dbch_handle = serial.port();
    notifications.device = RegisterDeviceNotificationW(control.value, &filter, DEVICE_NOTIFY_WINDOW_HANDLE);
    if (!notifications.device) std::cerr << "USB event registration unavailable. Stale-data watchdog active.\n";
    constexpr UINT modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
    if (!RegisterHotKey(control.value, pause_key, modifiers, VK_F9) ||
        !RegisterHotKey(control.value, reload_key, modifiers, VK_F10) ||
        !RegisterHotKey(control.value, status_key, modifiers, VK_F11) ||
        !RegisterHotKey(control.value, calibration_key, modifiers, VK_F8)) {
        system_error("registering Ctrl+Alt+F8 through F11");
    }

    NativeDisplay display(monitor_path);
    Agent agent(config, display);
    RadarParser parser;
    std::optional<Calibration> calibration;
    State previous = State::unknown;
    const auto trace_state = [&] {
        if (agent.presence().state() != previous) {
            previous = agent.presence().state();
            std::cout << name(previous) << " " << name(agent.presence().reason()) << std::endl;
        }
    };
    const auto feed = [&](std::span<const std::uint8_t> bytes) {
        for (const auto byte : bytes) {
            if (const auto report = parser.push(byte)) {
                const auto now = GetTickCount64();
                if (calibration) calibration->observe(now, report->sample);
                else agent.observe(now, report->sample);
                trace_state();
            }
        }
    };

    std::cout << (monitor_path ? "Experimental SDR overlay" : "Dry run")
              << ". Ctrl+Alt+F8 calibrate, F9 pause, F10 reload, F11 status. Ctrl+C exits.\n";
    try {
        for (;;) {
            MSG message{};
            for (int i = 0; i < 32 && PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE); ++i) {
                if (message.message == WM_QUIT) controls.quit = true;
                DispatchMessageW(&message);
            }
            if (controls.quit || controls.removed || controls.changed_display) {
                auto reason = Reason::finished;
                if (controls.removed) reason = Reason::disconnected;
                if (controls.changed_display) reason = Reason::display_changed;
                agent.reset(GetTickCount64(), reason);
                std::cout << name(reason) << '\n';
                return 0;
            }
            if (controls.reset) {
                calibration.reset();
                agent.pause(GetTickCount64(), controls.paused());
                trace_state();
                parser.reset();
                serial.purge();
                controls.reset = false;
                std::cout << (agent.paused() ? "paused\n" : "resumed\n");
            }
            if (controls.reload) {
                controls.reload = false;
                try {
                    config = read_config(config_path);
                    calibration.reset();
                    agent.reconfigure(GetTickCount64(), config);
                    trace_state();
                    std::cout << "config reloaded\n";
                } catch (const std::exception& error) {
                    std::cerr << "config unchanged. " << error.what() << '\n';
                }
            }
            if (controls.calibrate) {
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
            if (controls.status) {
                controls.status = false;
                std::cout << name(agent.presence().state()) << " "
                          << name(agent.presence().reason()) << " margin="
                          << agent.presence().margin() << (agent.paused() ? " paused" : "")
                          << (calibration ? " calibrating" : "") << '\n';
            }
            agent.tick(GetTickCount64());
            trace_state();
            if (!agent.display_ok()) throw std::runtime_error("overlay stopped after a display error");

            if (!serial.pending() && !controls.paused()) {
                if (const auto bytes = serial.begin()) {
                    feed(*bytes);
                    continue;
                }
            }
            const auto event = serial.signal();
            const DWORD count = serial.pending() ? 1 : 0;
            const auto result = MsgWaitForMultipleObjectsEx(count, &event, timeout(agent, calibration),
                                                            QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            if (result == WAIT_FAILED) system_error("waiting for USB or Windows events");
            // Let any queued system transitions clear/purge input before processing it.
            if (count && result == WAIT_OBJECT_0 &&
                !PeekMessageW(&message, nullptr, 0, 0, PM_NOREMOVE)) feed(serial.finish());
        }
    } catch (...) {
        agent.reset(GetTickCount64(), Reason::disconnected);
        throw;
    }
}
