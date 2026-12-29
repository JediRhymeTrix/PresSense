#define NOMINMAX
#include "windows_outputs.hpp"
#include "oled_playback_cover.hpp"
#include <highlevelmonitorconfigurationapi.h>
#include <physicalmonitorenumerationapi.h>
#include <tlhelp32.h>
#include <array>
#include <dwmapi.h>
#include <cwchar>

extern "C" bool ps_local_session();
extern "C" bool ps_oled_desktop() {
    if (!ps_local_session()) return false;
    const auto desktop = OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS);
    if (!desktop) return false;
    wchar_t name[64]{};
    DWORD length = 0;
    const bool ok = GetUserObjectInformationW(desktop, UOI_NAME, name, sizeof(name), &length) &&
                    !_wcsicmp(name, L"Default");
    CloseDesktop(desktop);
    return ok;
}

namespace {
thread_local bool display_changed = false;
LRESULT CALLBACK cover_proc(HWND window, UINT message, WPARAM w, LPARAM l) {
    switch (message) {
    case WM_DISPLAYCHANGE:
    case WM_POWERBROADCAST:
        display_changed = true;
        break;
    case WM_NCHITTEST: return HTTRANSPARENT;
    case WM_MOUSEACTIVATE: return MA_NOACTIVATE;
    case WM_PAINT: {
        PAINTSTRUCT paint{};
        const auto dc = BeginPaint(window, &paint);
        FillRect(dc, &paint.rcPaint, static_cast<HBRUSH>(GetStockObject(BLACK_BRUSH)));
        EndPaint(window, &paint);
        return 0;
    }
    }
    return DefWindowProcW(window, message, w, l);
}

ATOM cover_class() {
    WNDCLASSW cls{};
    cls.lpfnWndProc = cover_proc;
    cls.hInstance = GetModuleHandleW(nullptr);
    cls.hbrBackground = static_cast<HBRUSH>(GetStockObject(BLACK_BRUSH));
    cls.lpszClassName = L"PresSense.OLED.Blackout";
    return RegisterClassW(&cls);
}
using namespace pressense;
struct Route {
    RECT rect;
    HMONITOR monitor;
    bool sdr;
};
struct Level { DWORD low, value, high; };
struct Physical {
    PHYSICAL_MONITOR output{};
    ~Physical() { if (output.hPhysicalMonitor) DestroyPhysicalMonitor(output.hPhysicalMonitor); }
    HANDLE open(HMONITOR monitor) {
        DWORD count = 0;
        if (!GetNumberOfPhysicalMonitorsFromHMONITOR(monitor,&count) || count!=1 ||
            !GetPhysicalMonitorsFromHMONITOR(monitor,1,&output)) return nullptr;
        DWORD caps=0, temperatures=0;
        if (!GetMonitorCapabilities(output.hPhysicalMonitor,&caps,&temperatures) ||
            !(caps & MC_CAPS_BRIGHTNESS)) return nullptr;
        return output.hPhysicalMonitor;
    }
};
bool level(HANDLE h, Level& l) {
    return h && GetMonitorBrightness(h,&l.low,&l.value,&l.high) &&
        l.low<l.high && l.low<=l.value && l.value<=l.high;
}
}

extern "C" HANDLE ps_oled_claim(bool worker) { return try_output_owner(worker); }
extern "C" void ps_oled_release(HANDLE owner) { CloseHandle(owner); }

extern "C" bool ps_oled_route(const char* id, Route* out) noexcept {
    try {
        if (!ps_oled_desktop()) return false;
        const auto outputs = active_outputs();
        const auto route = software_blackout_route(parse_monitor_path(id), outputs);
        *out = {route.bounds.rect, route.bounds.monitor, route.sdr};
        return true;
    } catch (...) {return false;}
}

static bool current(const char* id, const Route* expected) {
    Route actual{};
    return ps_oled_route(id, &actual) && actual.sdr == expected->sdr &&
           actual.monitor == expected->monitor && EqualRect(&actual.rect, &expected->rect);
}

extern "C" bool ps_oled_read(const char* id, const Route* target, Level* result) {
    if (!target->sdr || !current(id, target)) return false;
    Physical physical;
    auto h = physical.open(target->monitor);
    return current(id, target) && level(h, *result);
}

extern "C" bool ps_oled_change(const char* id, const Route* expected, Level before, DWORD value, ULONGLONG until,
                               bool (*allowed)(const void*), const void* context) {
    if (!expected->sdr || value < before.low || value > before.high || !current(id, expected)) return false;
    Physical physical;
    auto h = physical.open(expected->monitor);
    Level now{};
    if (!current(id, expected) || !level(h, now) || now.low != before.low ||
        now.high != before.high || now.value != before.value) return false;
    // A slow read must not initiate a late write after the owner has timed out.
    return current(id, expected) && allowed(context) && GetTickCount64() < until &&
           SetMonitorBrightness(h, value) &&
           current(id, expected) && level(h, now) && now.value == value;
}

extern "C" bool ps_oled_raise(HWND window) {
    return SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, pressense::oled_raise_flags) &&
           (GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
}

extern "C" HWND ps_oled_cover(const Route* route, BYTE opacity) {
    const DWORD style = pressense::oled_cover_style(route->sdr, opacity);
    if (!style || !ps_oled_desktop()) return nullptr;
    static const ATOM atom = cover_class();
    if (!atom) return nullptr;
    HWND window = CreateWindowExW(style,
        reinterpret_cast<LPCWSTR>(static_cast<ULONG_PTR>(atom)), L"", WS_POPUP, 0, 0, 0, 0, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    if (!window) return nullptr;
    if (!SetLayeredWindowAttributes(window, 0, opacity, LWA_ALPHA)) {
        DestroyWindow(window);
        return nullptr;
    }
    return window;
}

// The owner revalidates the target on the driver thread before showing it.
extern "C" bool ps_oled_show(HWND window, const Route* route) {
    const auto r = route->rect;
    if (display_changed || !ps_oled_desktop() ||
        !SetWindowPos(window, HWND_TOPMOST, r.left, r.top, r.right-r.left, r.bottom-r.top,
                      SWP_NOACTIVATE | SWP_SHOWWINDOW) || !ps_oled_raise(window)) return false;
    UpdateWindow(window);
    return true;
}

extern "C" bool ps_oled_raise_guarded(HWND window, const void* context, bool (*current)(const void*)) {
    if (!context || !current) return false;
    return pressense::guarded_playback_raise(
        [] { return !display_changed && ps_oled_desktop(); },
        [&] { return current(context); }, [&] { return ps_oled_raise(window); });
}

// Playback-sensitive route only. The borrowed synchronous callback checks
// the current permit; it never runs media-provider or device operations.
extern "C" bool ps_oled_show_playback(HWND window, const Route* route,
    const void* context, bool (*current)(const void*)) {
    const auto r = route->rect;
    if (!context || !current) return false;
    return pressense::guarded_playback_cover(
        [] { return !display_changed && ps_oled_desktop(); },
        [&] { return current(context); },
        [&] { return SetWindowPos(window, HWND_TOPMOST, r.left, r.top, r.right-r.left,
            r.bottom-r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW) != 0; },
        [&] { return ps_oled_raise(window); },
        [&] { UpdateWindow(window); });
}

extern "C" void ps_oled_close(HWND window) { if(window) DestroyWindow(window); }

// Only executable base names leave this adapter. Never inspect window text.
static bool foreground_name(HWND hwnd, DWORD expected, HANDLE exact, wchar_t* name) {
    DWORD pid=0;
    if (!hwnd || !GetWindowThreadProcessId(hwnd,&pid) || (expected && pid != expected)) return false;
    if (expected) {
        DWORD own_session = 0, app_session = 0;
        if (!ps_oled_desktop() || !ProcessIdToSessionId(GetCurrentProcessId(), &own_session) ||
            !ProcessIdToSessionId(pid, &app_session) || own_session != app_session ||
            hwnd != GetForegroundWindow() || !exact || GetProcessId(exact) != expected ||
            WaitForSingleObject(exact, 0) != WAIT_TIMEOUT) return false;
    }
    HANDLE process=exact ? exact : OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,FALSE,pid);
    if(!process)return false;
    std::array<wchar_t,32768> path{};
    DWORD size=static_cast<DWORD>(path.size());
    const auto ok=QueryFullProcessImageNameW(process,0,path.data(),&size);
    DWORD unchanged = 0;
    const bool scoped = !expected || (ps_oled_desktop() && GetWindowThreadProcessId(hwnd, &unchanged) &&
                                       unchanged == expected && GetProcessId(process) == expected &&
                                       WaitForSingleObject(process, 0) == WAIT_TIMEOUT);
    if (!exact) CloseHandle(process);
    if(!ok || !scoped || hwnd!=GetForegroundWindow())return false;
    const auto slash=std::wcsrchr(path.data(),L'\\');
    return slash && wcscpy_s(name,MAX_PATH,slash+1)==0;
}

extern "C" bool ps_oled_foreground(wchar_t* name) {
    return foreground_name(GetForegroundWindow(), 0, nullptr, name);
}

extern "C" bool ps_oled_foreground_scoped(HWND hwnd, DWORD pid, HANDLE exact, wchar_t* name) {
    return pid != 0 && foreground_name(hwnd, pid, exact, name);
}

extern "C" bool ps_oled_apps(void* data, void (*receive)(void*, const wchar_t*,size_t)) {
    DWORD session=0;
    if(!ProcessIdToSessionId(GetCurrentProcessId(),&session))return false;
    HANDLE list=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0);
    if(list==INVALID_HANDLE_VALUE)return false;
    PROCESSENTRY32W entry{};
    entry.dwSize=sizeof(entry);
    BOOL has=Process32FirstW(list,&entry);
    const bool ready=has!=FALSE;
    while(has){
        DWORD owner=0;
        if(ProcessIdToSessionId(entry.th32ProcessID,&owner) && owner==session)
            receive(data,entry.szExeFile,wcsnlen_s(entry.szExeFile,MAX_PATH));
        has=Process32NextW(list,&entry);
    }
    const bool ok=ready && GetLastError()==ERROR_NO_MORE_FILES;
    CloseHandle(list);
    return ok;
}

extern "C" bool ps_oled_sample(POINT* cursor, RECT* focus, DWORD* tick, bool need_focus) {
    MSG msg{};
    bool stable=true;
    while(PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)){
        if(msg.message==WM_DISPLAYCHANGE || msg.message==WM_POWERBROADCAST)stable=false;
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    if (display_changed) { display_changed = false; return false; }
    LASTINPUTINFO input{sizeof(input),0};
    if(!stable || !GetCursorPos(cursor) || !GetLastInputInfo(&input))return false;
    *tick=input.dwTime;
    if(!need_focus)return true;
    auto hwnd=GetForegroundWindow();
    return hwnd && !IsIconic(hwnd) && SUCCEEDED(DwmGetWindowAttribute(
        hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, focus, sizeof(*focus))) &&
        !IsRectEmpty(focus) && hwnd == GetForegroundWindow();
}
