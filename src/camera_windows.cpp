#include "camera_windows.hpp"

#include <filesystem>
#include <shellapi.h>
#include <iostream>
#include <string>

namespace pressense {
namespace {

std::filesystem::path worker_path() {
    wchar_t executable[32768];
    const auto size = GetModuleFileNameW(nullptr, executable, static_cast<DWORD>(std::size(executable)));
    if (!size || size >= std::size(executable)) return {};
    return std::filesystem::path(std::wstring_view(executable, size)).parent_path() /
           L"camera" / L"pressense-camera.exe";
}

bool packaged_camera() {
    std::error_code error;
    const auto worker = worker_path();
    if (worker.empty()) return false;
    return std::filesystem::is_regular_file(worker, error) &&
           std::filesystem::is_regular_file(worker.parent_path() / L"person.onnx", error) &&
           std::filesystem::is_regular_file(worker.parent_path() / L"onnxruntime.dll", error);
}

class CameraChild {
public:
    ~CameraChild() {
        if (job) CloseHandle(job); // Kill the in-flight worker on cancel or parent loss.
        if (process) CloseHandle(process);
    }

    bool launch(std::wstring_view args, bool output) {
        const auto path = worker_path();
        if (path.empty()) return false;
        auto command = L"\"" + path.native() + L"\" ";
        command += args;
        job = CreateJobObjectW(nullptr, nullptr);
        if (!job) return false;
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits, sizeof(limits))) return false;

        STARTUPINFOW startup{};
        startup.cb = sizeof(startup);
        PROCESS_INFORMATION child{};
        if (output) {
            startup.dwFlags = STARTF_USESTDHANDLES;
            startup.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
            startup.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
            startup.hStdError = GetStdHandle(STD_ERROR_HANDLE);
        }
        if (!CreateProcessW(path.c_str(), command.data(), nullptr, nullptr, output ? TRUE : FALSE,
                            CREATE_NO_WINDOW | CREATE_SUSPENDED, nullptr, nullptr, &startup, &child)) return false;
        process = child.hProcess;
        const auto started = AssignProcessToJobObject(job, process) && ResumeThread(child.hThread) != DWORD(-1);
        if (!started) TerminateProcess(process, 1);
        CloseHandle(child.hThread);
        return started;
    }

    int wait(DWORD milliseconds) const {
        if (WaitForSingleObject(process, milliseconds) == WAIT_TIMEOUT) return camera_exit_code(CameraResult::timeout);
        DWORD result = 1;
        return GetExitCodeProcess(process, &result) && result <= 255 ? static_cast<int>(result) : 1;
    }

    HANDLE job = nullptr;
    HANDLE process = nullptr;
};

std::wstring snapshot_arguments(std::string_view device, unsigned sensitivity) {
    return L"snapshot " + std::wstring(device.begin(), device.end()) + L" " + std::to_wstring(sensitivity);
}

} // namespace

VerifierCapabilities WindowsCameraProbe::capabilities() const {
    return {"windows-mf-mediapipe", VerifierConsent::privacy_settings, true, packaged_camera()};
}

bool WindowsCameraProbe::start(std::string_view device, unsigned sensitivity) {
    cancel();
    CameraChild child;
    if (!child.launch(snapshot_arguments(device, sensitivity), false)) return false;
    job_ = std::exchange(child.job, nullptr);
    process_ = std::exchange(child.process, nullptr);
    return true;
}

std::optional<CameraResult> WindowsCameraProbe::take_result() {
    if (!process_ || WaitForSingleObject(process_, 0) != WAIT_OBJECT_0) return std::nullopt;
    DWORD result = 1;
    if (!GetExitCodeProcess(process_, &result) || result > 255) return CameraResult::unavailable;
    return camera_result_from_exit(static_cast<int>(result));
}

void WindowsCameraProbe::cancel() {
    if (job_) CloseHandle(std::exchange(job_, nullptr));
    if (process_) CloseHandle(std::exchange(process_, nullptr));
}

int camera_list() {
    CameraChild child;
    if (!child.launch(L"list", true)) return camera_exit_code(CameraResult::unavailable);
    return child.wait(3000);
}

int camera_self_test() {
    CameraChild child;
    if (!child.launch(L"self-test", true)) return 1;
    return child.wait(10000);
}

int camera_status() { return packaged_camera() ? 0 : 1; }

int camera_permission() {
    const auto result = ShellExecuteW(nullptr, L"open", L"ms-settings:privacy-webcam",
                                     nullptr, nullptr, SW_SHOWNORMAL);
    return reinterpret_cast<INT_PTR>(result) > 32 ? 0 : 1;
}

CameraResult camera_test(std::string_view device, unsigned sensitivity, unsigned wake) {
    // Manual checks alone give the verified model a separate, bounded cold start.
    // The live probe never enters this path.
    SECURITY_ATTRIBUTES security{sizeof(SECURITY_ATTRIBUTES), nullptr, TRUE};
    struct Event {
        HANDLE handle;
        ~Event() { if (handle) CloseHandle(handle); }
    };
    Event ready{CreateEventW(&security, TRUE, FALSE, nullptr)};
    Event sampled{CreateEventW(&security, TRUE, FALSE, nullptr)};
    if (!ready.handle || !sampled.handle) return CameraResult::unavailable;
    CameraChild child;
    const auto args = snapshot_arguments(device, sensitivity) + L" " +
        std::to_wstring(reinterpret_cast<std::uintptr_t>(ready.handle)) + L" " + std::to_wstring(wake) +
        L" " + std::to_wstring(reinterpret_cast<std::uintptr_t>(sampled.handle));
    if (!child.launch(args, true)) return CameraResult::unavailable;
    // Distinct one-shot milestones cannot be coalesced or refresh a deadline.
    const auto phase = [&](HANDLE event, DWORD budget) -> std::optional<CameraResult> {
        const HANDLE signals[] = {child.process, event};
        switch (WaitForMultipleObjects(2, signals, FALSE, budget)) {
            case WAIT_OBJECT_0: return camera_result_from_exit(child.wait(0));
            case WAIT_OBJECT_0 + 1: return std::nullopt;
            case WAIT_TIMEOUT: return CameraResult::timeout;
            default: return CameraResult::unavailable;
        }
    };
    if (auto result = phase(ready.handle, 1200)) return *result;
    if (auto result = phase(sampled.handle, 2500)) return *result;
    return camera_result_from_exit(child.wait(2200));
}

} // namespace pressense
