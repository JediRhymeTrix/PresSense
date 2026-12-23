#pragma once

#include "saver_close_episode.hpp"

#include <windows.h>
#include <wtsapi32.h>
#include <wintrust.h>
#include <softpub.h>

#include <cstring>
#include <iterator>
#include <memory>
#include <string>
#include <type_traits>
#include <utility>
#include <cwchar>

namespace pressense {

class WindowsSaverClose {
    struct HandleCloser { void operator()(void* h) const { CloseHandle(h); } };
    struct DesktopCloser { void operator()(HDESK h) const { CloseDesktop(h); } };
    using Handle = std::unique_ptr<void, HandleCloser>;
    using Desktop = std::unique_ptr<std::remove_pointer_t<HDESK>, DesktopCloser>;

    struct Target {
        Desktop desktop;
        Handle process;
        Handle image;
        HWND window = nullptr;
        DWORD pid = 0;
        DWORD thread = 0;
        std::wstring desktop_name;
        std::wstring configured_path;
    };

public:
    using ScopeCheck = bool (*)(void*);
    WindowsSaverClose(ScopeCheck scope, void* state) : scope_(scope), state_(state) {}

    static bool configured() { return !configured_path().empty(); }
    static bool running() { return get_flag(SPI_GETSCREENSAVERRUNNING) == true; }

    bool start(HWND owner) const {
        if (!start_eligible()) return false;
        const auto path = configured_path();
        auto image = open_image(path);
        if (!image || !trusted_image(image.get(), path) ||
            configured_path() != path || !start_eligible()) return false;
        DWORD pid = 0;
        if (!GetWindowThreadProcessId(owner, &pid) || pid != GetCurrentProcessId()) return false;
        const auto secure = get_flag(SPI_GETSCREENSAVESECURE);
        if (!secure || !start_eligible() || configured_path() != path) return false;
        (void)DefWindowProcW(owner, WM_SYSCOMMAND, SC_SCREENSAVE | (*secure ? SCF_ISSECURE : 0), 0);
        return true;
    }

    SaverCloseContext context() const {
        const auto query = [](UINT action) -> std::optional<bool> {
            BOOL value = FALSE;
            if (!SystemParametersInfoW(action, 0, &value, 0)) return {};
            return value != FALSE;
        };
        SaverCloseContext result;
        result.status = {query(SPI_GETSCREENSAVEACTIVE), query(SPI_GETSCREENSAVERRUNNING),
                         query(SPI_GETSCREENSAVESECURE)};
        result.all_active_outputs_authorized = scope_ && scope_(state_);
        if (result.status.running != true || result.status.secure_resume != false ||
            !result.all_active_outputs_authorized || !active_local_unlocked() || !policy_allows_close())
            return result;
        result.active_local_unlocked = true;
        result.nonsecure_policy_confirmed = true;
        Desktop desktop(OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS));
        result.permitted_desktop = permitted_name(desktop_name(desktop.get()));
        return result;
    }

    std::optional<Target> find_unique_trusted_configured_saver() const {
        if (!context().eligible()) return {};
        Target result;
        result.configured_path = configured_path();
        if (result.configured_path.empty()) return {};
        result.image = open_image(result.configured_path);
        if (!result.image || !trusted_image(result.image.get(), result.configured_path)) return {};
        result.desktop.reset(OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS));
        result.desktop_name = desktop_name(result.desktop.get());
        if (!permitted_name(result.desktop_name) || !context().eligible()) return {};
        Search search{&result, false};
        if (!EnumDesktopWindows(result.desktop.get(), visit, reinterpret_cast<LPARAM>(&search)) ||
            search.ambiguous || !result.window) return {};
        return result;
    }

    bool revalidate_and_close_once(const Target& target) const {
        if (!context().eligible() || configured_path() != target.configured_path ||
            WaitForSingleObject(target.process.get(), 0) != WAIT_TIMEOUT) return false;
        const auto current_image = open_image(target.configured_path);
        if (!current_image || !same_image(target.image.get(), current_image.get())) return false;
        Desktop current(OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS));
        if (desktop_name(current.get()) != target.desktop_name) return false;
        HWND found = nullptr;
        WindowCheck check{target.window, &found};
        if (!EnumDesktopWindows(current.get(), find_window, reinterpret_cast<LPARAM>(&check)) ||
            found != target.window) return false;
        DWORD pid = 0;
        const DWORD thread = GetWindowThreadProcessId(target.window, &pid);
        if (thread != target.thread || pid != target.pid || !IsWindowVisible(target.window) ||
            !context().eligible()) return false;
        DWORD_PTR result = 0;
        return SendMessageTimeoutW(target.window, WM_CLOSE, 0, 0,
                                  SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT, 750, &result) != 0;
    }

private:
    static std::optional<bool> get_flag(UINT action) {
        BOOL value = FALSE;
        if (!SystemParametersInfoW(action, 0, &value, 0)) return {};
        return value != FALSE;
    }

    bool start_eligible() const {
        if (!scope_ || !scope_(state_) || !active_local_unlocked() ||
            get_flag(SPI_GETSCREENSAVEACTIVE) != true ||
            get_flag(SPI_GETSCREENSAVERRUNNING) != false) return false;
        Desktop current(OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS));
        return desktop_name(current.get()) == L"Default";
    }

    static bool active_local_unlocked() {
        wchar_t station[64]{};
        DWORD size_needed = 0;
        const auto window_station = GetProcessWindowStation();
        if (!window_station || !GetUserObjectInformationW(window_station, UOI_NAME,
                station, sizeof(station), &size_needed) || std::wstring_view(station) != L"WinSta0")
            return false;
        DWORD id = 0;
        if (!ProcessIdToSessionId(GetCurrentProcessId(), &id) || id == 0 ||
            id != WTSGetActiveConsoleSessionId()) return false;
        wchar_t* bytes = nullptr;
        DWORD size = 0;
        if (!WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, id, WTSSessionInfoEx, &bytes, &size))
            return false;
        bool eligible = false;
        if (bytes && size >= sizeof(WTSINFOEXW)) {
            const auto& info = *reinterpret_cast<const WTSINFOEXW*>(bytes);
            eligible = info.Level == 1 && info.Data.WTSInfoExLevel1.SessionId == id &&
                info.Data.WTSInfoExLevel1.SessionState == WTSActive &&
                info.Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_UNLOCK;
        }
        WTSFreeMemory(bytes);
        return eligible;
    }

    static bool policy_allows_close() {
        constexpr auto key = L"Software\\Policies\\Microsoft\\Windows\\Control Panel\\Desktop";
        for (HKEY hive : {HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE}) {
            wchar_t secure[8]{};
            DWORD size = sizeof(secure);
            const auto status = RegGetValueW(hive, key, L"ScreenSaverIsSecure",
                                             RRF_RT_REG_SZ, nullptr, secure, &size);
            if (status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND) continue;
            if (status != ERROR_SUCCESS || std::wstring_view(secure) != L"0") return false;
        }
        return true;
    }

    static std::wstring configured_path() {
        constexpr auto policy_key = L"Software\\Policies\\Microsoft\\Windows\\Control Panel\\Desktop";
        for (HKEY hive : {HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE}) {
            DWORD size = 0;
            const auto status = RegGetValueW(hive, policy_key, L"SCRNSAVE.EXE",
                                              RRF_RT_ANY, nullptr, nullptr, &size);
            if (status != ERROR_FILE_NOT_FOUND && status != ERROR_PATH_NOT_FOUND) return {};
        }
        wchar_t path[32768]{};
        DWORD size = sizeof(path);
        if (RegGetValueW(HKEY_CURRENT_USER, L"Control Panel\\Desktop", L"SCRNSAVE.EXE",
                         RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, nullptr, path, &size) != ERROR_SUCCESS)
            return {};
        std::wstring value(path);
        if (value.size() >= 2 && value.front() == L'"' && value.back() == L'"')
            value = value.substr(1, value.size() - 2);
        if (value.size() < 7 || value[1] != L':' || value[2] != L'\\' ||
            _wcsicmp(value.c_str() + value.size() - 4, L".scr") != 0) return {};
        return value;
    }

    static std::wstring desktop_name(HDESK desktop) {
        wchar_t name[64]{};
        DWORD size = 0;
        if (!desktop || !GetUserObjectInformationW(desktop, UOI_NAME, name, sizeof(name), &size)) return {};
        return name;
    }

    static bool permitted_name(std::wstring_view name) {
        return name == L"Screen-saver";
    }

    static Handle open_image(const std::wstring& path) {
        const auto file = CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                                      OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
        if (file == INVALID_HANDLE_VALUE) return {};
        Handle handle(file);
        BY_HANDLE_FILE_INFORMATION info{};
        if (!GetFileInformationByHandle(file, &info) ||
            (info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY))) return {};
        return handle;
    }

    static bool same_image(HANDLE first, HANDLE second) {
        FILE_ID_INFO a{}, b{};
        return GetFileInformationByHandleEx(first, FileIdInfo, &a, sizeof(a)) &&
               GetFileInformationByHandleEx(second, FileIdInfo, &b, sizeof(b)) &&
               a.VolumeSerialNumber == b.VolumeSerialNumber &&
               std::memcmp(a.FileId.Identifier, b.FileId.Identifier, sizeof(a.FileId.Identifier)) == 0;
    }

    static bool trusted_image(HANDLE file, const std::wstring& path) {
        WINTRUST_FILE_INFO image{};
        image.cbStruct = sizeof(image);
        image.pcwszFilePath = path.c_str();
        image.hFile = file;
        WINTRUST_DATA data{};
        data.cbStruct = sizeof(data);
        data.dwUIChoice = WTD_UI_NONE;
        data.fdwRevocationChecks = WTD_REVOKE_NONE;
        data.dwUnionChoice = WTD_CHOICE_FILE;
        data.pFile = &image;
        data.dwStateAction = WTD_STATEACTION_VERIFY;
        data.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;
        GUID policy = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        const LONG status = WinVerifyTrust(nullptr, &policy, &data);
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(nullptr, &policy, &data);
        return status == ERROR_SUCCESS;
    }

    struct Search { Target* target; bool ambiguous; };
    struct WindowCheck { HWND sought; HWND* found; };

    static BOOL CALLBACK find_window(HWND window, LPARAM arg) {
        const auto& check = *reinterpret_cast<WindowCheck*>(arg);
        if (window == check.sought) *check.found = window;
        return TRUE;
    }

    static BOOL CALLBACK visit(HWND window, LPARAM arg) noexcept {
        try {
            auto& search = *reinterpret_cast<Search*>(arg);
            auto& target = *search.target;
            if (!IsWindowVisible(window)) return TRUE;
            DWORD pid = 0;
            const DWORD thread = GetWindowThreadProcessId(window, &pid);
            DWORD session = 0;
            if (!thread || !ProcessIdToSessionId(pid, &session) ||
                session != WTSGetActiveConsoleSessionId()) return TRUE;
            Handle process(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE, pid));
            if (!process || WaitForSingleObject(process.get(), 0) != WAIT_TIMEOUT) return TRUE;
            wchar_t path[32768]{};
            DWORD length = static_cast<DWORD>(std::size(path));
            if (!QueryFullProcessImageNameW(process.get(), 0, path, &length)) return TRUE;
            auto image = open_image(path);
            if (!image || !same_image(image.get(), target.image.get())) return TRUE;
            if (target.window) {
                search.ambiguous = true;
                return FALSE;
            }
            target.window = window;
            target.thread = thread;
            target.pid = pid;
            target.process = std::move(process);
            return TRUE;
        } catch (...) {
            return FALSE;
        }
    }

    ScopeCheck scope_;
    void* state_;
};

} // namespace pressense
