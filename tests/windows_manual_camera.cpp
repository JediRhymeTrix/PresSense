// Compile as a standalone fixture in an isolated directory, then copy this
// fixture beside itself as camera/pressense-camera.exe. No MF or camera access.
#include "camera_windows.hpp"
#include <iostream>
#include <string>

int main(int argc, char** argv) {
    using namespace pressense;
    static_assert(camera_capture_limit == 1800);
    if (argc == 7) {
        if (std::string_view(argv[1]) != "snapshot" || std::string_view(argv[3]) != "65" ||
            std::string_view(argv[5]) != "70") return 2;
        const std::string_view mode(argv[2]);
        if (mode == "startup") Sleep(8000);
        if (!SetEvent(reinterpret_cast<HANDLE>(std::stoull(argv[4])))) return 2;
        if (mode == "device") Sleep(8000);
        if (mode == "slow") Sleep(1700);
        if (!SetEvent(reinterpret_cast<HANDLE>(std::stoull(argv[6])))) return 2;
        Sleep(mode == "samples" ? 8000 : 500);
        return camera_exit_code(CameraResult::clear);
    }
    if (argc != 1) return 2;
    for (const auto mode : {"slow", "startup", "device", "samples"}) {
        const auto start = GetTickCount64();
        const auto result = camera_test(mode, 65, 70);
        const auto ms = GetTickCount64() - start;
        std::cout << mode << " " << name(result) << " " << ms << " ms\n";
        const auto expected = std::string_view(mode) == "slow" ? CameraResult::clear : CameraResult::timeout;
        if (result != expected || ms > 5000) return 1;
    }
}
