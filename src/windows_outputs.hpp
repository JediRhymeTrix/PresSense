#pragma once
#include <windows.h>
#include <algorithm>
#include <string>
#include <vector>
#include <stdexcept>

namespace pressense {
// A kernel object exists only while an owner has the handle, including after a crash.
inline HANDLE try_output_owner(bool oled_worker = false) {
    HANDLE h = CreateEventW(nullptr, TRUE, FALSE, oled_worker ?
        L"Local\\PresSense.OLED.owner.v1" : L"Local\\PresSense.display.operation.v1");
    if (h && GetLastError() == ERROR_ALREADY_EXISTS) {
        CloseHandle(h);
        return nullptr;
    }
    return h;
}

struct Output {
    std::wstring source;
    std::wstring label;
    std::wstring path;
    bool known_sdr;
    bool cloned;
    DISPLAYCONFIG_RATIONAL configured_rate;
    DISPLAYCONFIG_2DREGION active_size;
    bool color_known;
    bool available;
};

inline std::vector<Output> active_outputs() {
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
            const bool identified = DisplayConfigGetDeviceInfo(&target.header) == ERROR_SUCCESS;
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
                               path.targetInfo.targetAvailable ? path.targetInfo.refreshRate : DISPLAYCONFIG_RATIONAL{}, size, color_known,
                               identified && path.targetInfo.targetAvailable != FALSE});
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

inline BOOL CALLBACK find_rect(HMONITOR monitor, HDC, LPRECT, LPARAM opaque) {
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

inline std::wstring parse_monitor_path(const char* argument) {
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

inline constexpr UINT oled_raise_flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER;

inline DWORD oled_cover_style(bool sdr, BYTE opacity) {
    if (!opacity || (!sdr && opacity != 255)) return 0;
    // Layered + transparent lets mouse events reach windows in other processes even at 255.
    return WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
}

inline bool advanced_blackout(const Output& target, const std::vector<Output>& outputs) {
    if (!target.color_known || target.known_sdr || outputs.size() < 2) return false;
    return std::all_of(outputs.begin(), outputs.end(), [&](const Output& out) {
        return out.available && !out.cloned && !out.path.empty() && !out.source.empty() &&
            std::none_of(outputs.begin(), outputs.end(), [&](const Output& other) {
                return &out != &other && (!_wcsicmp(out.path.c_str(), other.path.c_str()) ||
                                          !_wcsicmp(out.source.c_str(), other.source.c_str()));
            });
    });
}

inline const Output& unique_output(const std::wstring& path, const std::vector<Output>& outputs) {
    const auto matches = [&](const Output& out) { return _wcsicmp(path.c_str(), out.path.c_str()) == 0; };
    const auto match = std::find_if(outputs.begin(), outputs.end(), matches);
    if (match == outputs.end() || match->cloned ||
        std::count_if(outputs.begin(), outputs.end(), matches) != 1) {
        throw std::runtime_error("select one matching, non-cloned monitor");
    }
    return *match;
}

inline MonitorRect monitor_bounds(const Output& output) {
    MonitorRect target{output.source};
    EnumDisplayMonitors(nullptr, nullptr, find_rect, reinterpret_cast<LPARAM>(&target));
    if (!target.monitor || target.rect.right <= target.rect.left || target.rect.bottom <= target.rect.top) {
        throw std::runtime_error("monitor bounds unavailable");
    }
    return target;
}

inline const Output& software_blackout_target(const std::wstring& path, const std::vector<Output>& outputs) {
    const auto& target = unique_output(path, outputs);
    if (!target.available || (!target.known_sdr && !advanced_blackout(target, outputs))) {
        throw std::runtime_error("software blackout route unavailable");
    }
    return target;
}

struct SoftwareBlackoutRoute {
    MonitorRect bounds;
    bool sdr;
};

inline SoftwareBlackoutRoute software_blackout_route(const std::wstring& path, const std::vector<Output>& outputs) {
    const auto& match = software_blackout_target(path, outputs);
    return {monitor_bounds(match), match.known_sdr};
}

inline MonitorRect resolve_monitor(const std::wstring& path, bool require_sdr) {
    const auto outputs = active_outputs();
    const auto& match = unique_output(path, outputs);
    if (require_sdr && !match.known_sdr) throw std::runtime_error("overlay requires known SDR mode");
    return monitor_bounds(match);
}

} // namespace pressense
