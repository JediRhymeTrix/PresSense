// Windows SDK smoke test, run from an isolated writable QA scratch directory.
// cl /std:c++20 /EHsc /W4 /WX /permissive- /Isrc tests\windows_health_sdk.cpp
// Uses a new delete-on-close scratch file, never a serial or display device.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include "windows_health_write.hpp"
#include "calibrated_health.hpp"
#include <iostream>

int main() {
    using namespace pressense;
    calibrated::RadarHealthProbe proof({"COM7", "COM7", "esp32s3", "0.2.0", 1}, "01abcdef", 0);
    const auto packet = proof.take_request(0);
    if (!packet) return 1;
    const HANDLE file = CreateFileW(L".\\pressense-overlapped-write-test.tmp",
        GENERIC_READ | GENERIC_WRITE | DELETE, 0, nullptr, CREATE_NEW,
        FILE_ATTRIBUTE_TEMPORARY | FILE_FLAG_OVERLAPPED | FILE_FLAG_DELETE_ON_CLOSE, nullptr);
    if (file == INVALID_HANDLE_VALUE) return 2;
    const auto check = [&]() -> int {
        WindowsHealthWrite write(file);
        const auto scratch_file = [](HANDLE) noexcept { return true; };
        const auto start = GetTickCount64();
        if (!write.begin(*packet, start, scratch_file) || write.begin(*packet, start, scratch_file)) return 3;
        if (const auto event = write.signal()) {
            if (WaitForSingleObject(event, 2000) != WAIT_OBJECT_0) return 4;
            write.service(GetTickCount64());
        }
        if (write.signal() || write.take_failure()) return 5;
        LARGE_INTEGER length{};
        if (!GetFileSizeEx(file, &length) || length.QuadPart != 14) return 6;
        // The write is complete. Read the file from offset zero on the same handle.
        OVERLAPPED read{};
        std::array<char, 14> actual{};
        DWORD count = 0;
        if (!ReadFile(file, actual.data(), 14, nullptr, &read) && GetLastError() != ERROR_IO_PENDING) return 7;
        if (!GetOverlappedResult(file, &read, &count, TRUE) || count != 14 || actual != *packet) return 8;
        return 0;
    };
    const int result = check();
    CloseHandle(file);
    if (!result) std::cout << "Windows SDK overlapped file smoke passed. No serial device used.\n";
    return result;
}
