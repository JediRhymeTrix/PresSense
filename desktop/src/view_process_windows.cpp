#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <string>
#include <vector>

namespace {
struct Handle {
    HANDLE value{};
    ~Handle() { if (value) CloseHandle(value); }
    HANDLE release() { HANDLE result = value; value = nullptr; return result; }
};
struct Attributes {
    LPPROC_THREAD_ATTRIBUTE_LIST value{};
    ~Attributes() { if (value) DeleteProcThreadAttributeList(value); }
};
}

extern "C" DWORD ps_start_readonly_view(const wchar_t* exe, HANDLE* pid, HANDLE* send, HANDLE* recv, HANDLE* lifetime_job, BOOL headless) noexcept {
    try {
        Handle child_read, child_write, parent_read, parent_write, job;
        job.value = CreateJobObjectW(nullptr, nullptr);
        if (!job.value) return GetLastError();
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION budget{};
        budget.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if (!SetInformationJobObject(job.value, JobObjectExtendedLimitInformation, &budget, sizeof(budget)))
            return GetLastError();
        SECURITY_ATTRIBUTES inherited{sizeof(SECURITY_ATTRIBUTES), nullptr, TRUE};
        if (!CreatePipe(&child_read.value, &parent_write.value, &inherited, 0) ||
            !CreatePipe(&parent_read.value, &child_write.value, &inherited, 0) ||
            !SetHandleInformation(parent_read.value, HANDLE_FLAG_INHERIT, 0) ||
            !SetHandleInformation(parent_write.value, HANDLE_FLAG_INHERIT, 0))
            return GetLastError();

        SIZE_T bytes{};
        InitializeProcThreadAttributeList(nullptr, 2, 0, &bytes);
        if (!bytes) return GetLastError();
        // vector allocation is aligned for the opaque Windows attribute list.
        std::vector<unsigned char> allocation(bytes);
        auto* list = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(allocation.data());
        if (!InitializeProcThreadAttributeList(list, 2, 0, &bytes)) return GetLastError();
        Attributes attributes{list};
        HANDLE handles[] = {child_read.value, child_write.value};
        if (!UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                handles, sizeof(handles), nullptr, nullptr) ||
            !UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST,
                &job.value, sizeof(job.value), nullptr, nullptr))
            return GetLastError();

        STARTUPINFOEXW info{};
        info.StartupInfo.cb = sizeof(info);
        info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        info.StartupInfo.hStdInput = child_read.value;
        info.StartupInfo.hStdOutput = child_write.value;
        // Only the protocol writes to the output. Windows has no stderr handle
        // in this child; application diagnostics are not part of the protocol.
        info.StartupInfo.hStdError = nullptr;
        info.lpAttributeList = list;
        auto command = std::wstring(L"\"") + exe + (headless ? L"\" --internal-readonly-view-headless" : L"\" --internal-readonly-view");
        PROCESS_INFORMATION process{};
        if (!CreateProcessW(exe, command.data(), nullptr, nullptr, TRUE,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW, nullptr, nullptr,
                &info.StartupInfo, &process))
            return GetLastError();
        Handle process_handle{process.hProcess};
        Handle thread_handle{process.hThread};
        *pid = process_handle.release();
        *send = parent_write.release();
        *recv = parent_read.release();
        *lifetime_job = job.release();
        return ERROR_SUCCESS;
    } catch (...) {
        return ERROR_NOT_ENOUGH_MEMORY;
    }
}

extern "C" BOOL ps_has_view_streams() noexcept {
    return GetFileType(GetStdHandle(STD_INPUT_HANDLE)) == FILE_TYPE_PIPE &&
           GetFileType(GetStdHandle(STD_OUTPUT_HANDLE)) == FILE_TYPE_PIPE;
}

extern "C" unsigned long long ps_view_ticks() noexcept {
    LARGE_INTEGER counter{}, frequency{};
    if (!QueryPerformanceCounter(&counter) || !QueryPerformanceFrequency(&frequency) ||
        counter.QuadPart < 0 || frequency.QuadPart <= 0)
        return 0;
    const auto ticks = static_cast<unsigned long long>(counter.QuadPart);
    const auto hz = static_cast<unsigned long long>(frequency.QuadPart);
    return (ticks / hz) * 1000000 + (ticks % hz) * 1000000 / hz;
}

extern "C" BOOL ps_view_same_session(DWORD pid) noexcept {
    DWORD peer{}, local{};
    return pid && ProcessIdToSessionId(pid, &peer) &&
           ProcessIdToSessionId(GetCurrentProcessId(), &local) && peer == local;
}
