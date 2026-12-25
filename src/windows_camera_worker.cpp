#include "human_detector.hpp"
#include "lab.hpp"

#include <windows.h>
#include <bcrypt.h>
#include <onnxruntime_c_api.h>

#include <algorithm>
#include <array>
#include <bit>
#include <cstdlib>
#include <charconv>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>

namespace {

using namespace pressense;
constexpr std::string_view camera_key = "50cc93344800aaa51cd17829dccd304952917fe0679722a5ec2787a7d2137bb8";
constexpr std::string_view model_digest = "47fd5599d6fa17608f03e0eb0ae230baa6e597d7e8a2c8199fe00abea55a701f";

class Hash {
public:
    Hash() {
        if (BCryptOpenAlgorithmProvider(&algorithm_, BCRYPT_SHA256_ALGORITHM, nullptr, 0) < 0)
            throw std::runtime_error("Could not start SHA-256");
    }
    ~Hash() { BCryptCloseAlgorithmProvider(algorithm_, 0); }

    std::string digest(std::span<const std::uint8_t> bytes) const {
        DWORD size = 0, returned = 0;
        if (BCryptGetProperty(algorithm_, BCRYPT_OBJECT_LENGTH, reinterpret_cast<PUCHAR>(&size),
                              static_cast<ULONG>(sizeof(size)), &returned, 0) < 0 || !size || size > 65536)
            throw std::runtime_error("Could not get SHA-256 object size");
        std::vector<std::uint8_t> object(size);
        BCRYPT_HASH_HANDLE handle = nullptr;
        if (BCryptCreateHash(algorithm_, &handle, object.data(), size, nullptr, 0, 0) < 0)
            throw std::runtime_error("Could not create SHA-256");
        std::array<std::uint8_t, 32> digest{};
        const auto okay = BCryptHashData(handle, const_cast<PUCHAR>(bytes.data()), static_cast<ULONG>(bytes.size()), 0) >= 0 &&
                          BCryptFinishHash(handle, digest.data(), static_cast<ULONG>(digest.size()), 0) >= 0;
        BCryptDestroyHash(handle);
        if (!okay) throw std::runtime_error("Could not verify SHA-256");
        constexpr std::string_view hex = "0123456789abcdef";
        std::string result;
        for (const auto byte : digest) {
            result += hex[byte >> 4];
            result += hex[byte & 15];
        }
        return result;
    }

private:
    BCRYPT_ALG_HANDLE algorithm_ = nullptr;
};

std::filesystem::path worker_directory() {
    wchar_t path[32768];
    const auto length = GetModuleFileNameW(nullptr, path, static_cast<DWORD>(std::size(path)));
    if (!length || length >= std::size(path)) throw std::runtime_error("No camera package path");
    return std::filesystem::path(std::wstring_view(path, length)).parent_path();
}

class DetectorPackage {
public:
    DetectorPackage(const std::filesystem::path& directory, const Hash& hash) {
        const auto path = directory / L"person.onnx";
        const auto size = std::filesystem::file_size(path);
        if (!size || size > 13'000'000) throw std::runtime_error("Invalid person detector size");
        model.resize(static_cast<std::size_t>(size));
        std::ifstream input(path, std::ios::binary);
        if (!input.read(reinterpret_cast<char*>(model.data()), static_cast<std::streamsize>(size)) ||
            hash.digest(model) != model_digest) throw std::runtime_error("Person detector checksum mismatch");

        library = LoadLibraryExW((directory / L"onnxruntime.dll").c_str(), nullptr,
                                 LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
        if (!library) throw std::runtime_error("Could not load the packaged ONNX Runtime");
        using GetRuntime = const OrtApiBase*(ORT_API_CALL*)();
        // GetProcAddress returns an untyped Windows function pointer.
        const auto raw = GetProcAddress(library, "OrtGetApiBase");
        static_assert(sizeof(raw) == sizeof(GetRuntime));
        const auto get_runtime = std::bit_cast<GetRuntime>(raw);
        if (!get_runtime || !HumanDetector::initialize(get_runtime())) {
            FreeLibrary(library);
            library = nullptr;
            throw std::runtime_error("Incompatible ONNX Runtime");
        }
    }

    ~DetectorPackage() { if (library) FreeLibrary(library); }
    std::vector<std::uint8_t> model;

private:
    HMODULE library = nullptr;
};

struct TestProgress {
    HANDLE ready;
    HANDLE sampled;
    ULONGLONG start = GetTickCount64();
    void mark(const char* phase) const {
        if (ready) std::cout << "stage " << phase << ' ' << (GetTickCount64() - start) << std::endl;
    }
};

CameraResult verify(std::string_view selected, unsigned sensitivity, const Hash& hash,
                    const TestProgress& progress, unsigned wake) {
    progress.mark("model");
    const DetectorPackage package(worker_directory(), hash);
    HumanDetector detector(package.model);
    if (progress.ready && !SetEvent(progress.ready)) return CameraResult::unavailable;
    progress.mark("enumeration");
    Sleep(25);
    auto state = lab::get("camera","person");
    lab::log("camera.snapshot " + state);
    if (selected != camera_key || state == "absent") return CameraResult::missing;
    progress.mark("activation");
    Sleep(55);
    if (state == "denied") return CameraResult::denied;
    if (state == "busy") return CameraResult::busy;
    if (state == "invalid") return CameraResult::unavailable;
    progress.mark("format");
    Sleep(35);
    progress.mark("first-frame");
    if (state == "timeout") { Sleep(3000); return CameraResult::timeout; }
    Sleep(105);
    progress.mark("sampling");
    if (progress.sampled && !SetEvent(progress.sampled)) return CameraResult::unavailable;
    std::vector<float> scores;
    for (unsigned i = 0; i < 3; ++i) {
        Sleep(33);
        state = lab::get("camera","person");
        if (state == "absent" || state == "interrupted") return CameraResult::missing;
        if (state == "person") scores.push_back(0.97f);
        else if (state == "empty") scores.push_back(0.01f);
        else if (state == "uncertain") scores.push_back(0.50f);
        else if (state != "dark") return CameraResult::unavailable;
    }
    if (progress.ready) std::cout << "exposure 3 " << (scores.empty() ? 3 : 0)
                                 << " 0 " << scores.size() << std::endl;
    progress.mark("release");
    progress.mark("inference");
    Sleep(45);
    const auto result = [&](unsigned level) {
        unsigned clear = 0;
        for (const auto score : scores) {
            const auto outcome = HumanDetector::classify(score, level);
            if (outcome == CameraResult::person) return outcome;
            if (outcome == CameraResult::clear) ++clear;
        }
        return clear >= 2 && clear == scores.size() ? CameraResult::clear :
               scores.empty() ? CameraResult::dark : CameraResult::uncertain;
    };
    const auto primary = result(sensitivity);
    if (progress.ready) {
        progress.mark("finished");
        std::cout << "sleep " << camera_exit_code(primary) << "\nwake " << camera_exit_code(result(wake)) << std::endl;
    }
    return primary;
}

} // namespace

int main(int argc, char** argv) {
    try {
        if (argc == 2 && std::string_view(argv[1]) == "list") {
            const auto state = lab::get("camera","person");
            Sleep(45);
            if (state == "invalid") std::cout << "malformed descriptor\n";
            else if (state != "absent") std::cout << camera_key << "\tUSB Webcam HD\n";
            return 0;
        }
        if (argc == 2 && std::string_view(argv[1]) == "self-test") {
            const Hash hash;
            const DetectorPackage package(worker_directory(), hash);
            HumanDetector detector(package.model);
            std::vector<float> neutral(3 * person_input_side * person_input_side);
            if (detector.detect(neutral, 65) != CameraResult::clear) return 1;
            // One score can give distinct outcomes without reopening the device.
            if (HumanDetector::classify(0.5f, 1) != CameraResult::clear ||
                HumanDetector::classify(0.5f, 65) != CameraResult::uncertain ||
                HumanDetector::classify(0.5f, 100) != CameraResult::person) return 1;
            std::cout << "Packaged ONNX Runtime and pinned MediaPipe detector passed CPU inference\n";
            return 0;
        }
        if ((argc == 4 || argc == 7) && std::string_view(argv[1]) == "snapshot") {
            if (const auto sensitivity = camera_sensitivity(argv[2], argv[3])) {
                const auto wake = camera_sensitivity(argv[2], argc == 7 ? argv[5] : argv[3]);
                if (!wake) return 2;
                std::uintptr_t signal = 0;
                std::uintptr_t sampled = 0;
                const auto parse_event = [](std::string_view token, std::uintptr_t& handle) {
                    const auto end = token.data() + token.size();
                    const auto parsed = std::from_chars(token.data(), end, handle);
                    return handle && parsed.ec == std::errc{} && parsed.ptr == end;
                };
                if (argc == 7 && (!parse_event(argv[4], signal) || !parse_event(argv[6], sampled) ||
                                  signal == sampled)) return 2;
                const TestProgress progress{reinterpret_cast<HANDLE>(signal), reinterpret_cast<HANDLE>(sampled)};
                const Hash hash;
                return camera_exit_code(verify(argv[2], *sensitivity, hash, progress, *wake));
            }
        }
    } catch (const std::exception& error) {
        std::cerr << "Camera helper: " << error.what() << '\n';
        return camera_exit_code(CameraResult::unavailable);
    }
    return 2;
}
