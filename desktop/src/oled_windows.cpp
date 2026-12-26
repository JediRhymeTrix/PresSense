#define NOMINMAX
#include "windows_outputs.hpp"
#include <highlevelmonitorconfigurationapi.h>
#include <physicalmonitorenumerationapi.h>
#include <tlhelp32.h>
#include <array>
#include <cwchar>

namespace {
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
        const auto m=resolve_monitor(parse_monitor_path(id),true);
        *out={m.rect,m.monitor,true};
        return true;
    } catch (...) {return false;}
}

extern "C" bool ps_oled_read(const Route* target, Level* result) {
    Physical physical;
    return level(physical.open(target->monitor),*result);
}

extern "C" bool ps_oled_change(const char* id, const Route* expected, Level before, DWORD value) {
    Route actual{};
    if (!ps_oled_route(id,&actual) || !actual.sdr || actual.monitor!=expected->monitor ||
        !EqualRect(&actual.rect,&expected->rect) || value<before.low || value>before.high) return false;
    Physical physical;
    auto h=physical.open(actual.monitor);
    Level now{};
    if(!level(h,now) || now.low!=before.low || now.high!=before.high || now.value!=before.value)
        return false;
    return SetMonitorBrightness(h,value) && level(h,now) && now.value==value;
}

extern "C" HWND ps_oled_cover(const Route* route, BYTE opacity) {
    if (!route->sdr) return nullptr;
    auto r=route->rect;
    HWND window=CreateWindowExW(WS_EX_LAYERED|WS_EX_NOACTIVATE|WS_EX_TRANSPARENT|WS_EX_TOOLWINDOW,
        L"STATIC",L"",WS_POPUP|SS_BLACKRECT,0,0,0,0,nullptr,nullptr,GetModuleHandleW(nullptr),nullptr);
    if (!window) return nullptr;
    if (!SetLayeredWindowAttributes(window,0,opacity,LWA_ALPHA) ||
        !SetWindowPos(window,HWND_TOPMOST,r.left,r.top,r.right-r.left,r.bottom-r.top,
                      SWP_NOACTIVATE|SWP_SHOWWINDOW)) {
        DestroyWindow(window);
        return nullptr;
    }
    return window;
}

extern "C" void ps_oled_close(HWND window) { if(window) DestroyWindow(window); }

// Only executable base names leave this adapter. Never inspect window text.
extern "C" bool ps_oled_foreground(wchar_t* name) {
    auto hwnd=GetForegroundWindow();
    DWORD pid=0;
    if (!hwnd || !GetWindowThreadProcessId(hwnd,&pid)) return false;
    HANDLE process=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,FALSE,pid);
    if(!process)return false;
    std::array<wchar_t,32768> path{};
    DWORD size=static_cast<DWORD>(path.size());
    const auto ok=QueryFullProcessImageNameW(process,0,path.data(),&size);
    CloseHandle(process);
    if(!ok || hwnd!=GetForegroundWindow())return false;
    const auto slash=std::wcsrchr(path.data(),L'\\');
    return slash && wcscpy_s(name,MAX_PATH,slash+1)==0;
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
    LASTINPUTINFO input{sizeof(input),0};
    if(!stable || !GetCursorPos(cursor) || !GetLastInputInfo(&input))return false;
    *tick=input.dwTime;
    if(!need_focus)return true;
    auto hwnd=GetForegroundWindow();
    return hwnd && !IsIconic(hwnd) && GetWindowRect(hwnd,focus) && !IsRectEmpty(focus);
}
