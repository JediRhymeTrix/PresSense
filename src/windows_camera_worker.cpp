#include "human_detector.hpp"
#include "camera_exposure.hpp"

#include <windows.h>
#include <bcrypt.h>
#include <mfapi.h>
#include <mferror.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <wrl/client.h>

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

using Microsoft::WRL::ComPtr;
using namespace pressense;

constexpr auto video_stream = static_cast<DWORD>(MF_SOURCE_READER_FIRST_VIDEO_STREAM);
constexpr std::string_view model_digest = "47fd5599d6fa17608f03e0eb0ae230baa6e597d7e8a2c8199fe00abea55a701f";

void required(HRESULT status) {
    if (FAILED(status)) throw status;
}

CameraResult capture_error(HRESULT code) {
    if (code == E_ACCESSDENIED || code == HRESULT_FROM_WIN32(ERROR_ACCESS_DISABLED_BY_POLICY))
        return CameraResult::denied;
    if (code == HRESULT_FROM_WIN32(ERROR_BUSY) || code == HRESULT_FROM_WIN32(ERROR_DEVICE_IN_USE) ||
        code == HRESULT_FROM_WIN32(ERROR_SHARING_VIOLATION) || code == MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED)
        return CameraResult::busy;
    if (code == HRESULT_FROM_WIN32(ERROR_DEVICE_NOT_CONNECTED) || code == MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED)
        return CameraResult::missing;
    return CameraResult::unavailable;
}

class MediaFoundation {
public:
    MediaFoundation() {
        required(CoInitializeEx(nullptr, COINIT_MULTITHREADED | COINIT_DISABLE_OLE1DDE));
        const auto status = MFStartup(MF_VERSION);
        if (FAILED(status)) CoUninitialize();
        required(status);
    }
    ~MediaFoundation() { MFShutdown(); CoUninitialize(); }
};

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

std::wstring attribute(IMFAttributes* attributes, const GUID& key) {
    WCHAR* data = nullptr;
    UINT32 length = 0;
    required(attributes->GetAllocatedString(key, &data, &length));
    const std::unique_ptr<WCHAR, decltype(&CoTaskMemFree)> buffer(data, &CoTaskMemFree);
    if (length > 4096) throw std::runtime_error("Camera identity too long");
    return {data, length};
}

std::string camera_id(IMFActivate* device, const Hash& hash) {
    const auto id = attribute(device, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK);
    return hash.digest({reinterpret_cast<const std::uint8_t*>(id.data()), id.size() * sizeof(wchar_t)});
}

std::string display_label(IMFActivate* device) {
    const auto name = attribute(device, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME);
    if (name.empty()) return "Camera";
    const auto count = static_cast<int>(name.size());
    const auto bytes = WideCharToMultiByte(CP_UTF8, 0, name.data(), count, nullptr, 0, nullptr, nullptr);
    if (bytes <= 0) return "Camera";
    std::string result(static_cast<std::size_t>(bytes), '\0');
    if (!WideCharToMultiByte(CP_UTF8, 0, name.data(), count, result.data(), bytes, nullptr, nullptr))
        return "Camera";
    for (auto& byte : result) if (static_cast<unsigned char>(byte) < 32) byte = ' ';
    return result;
}

class Devices {
public:
    Devices() {
        ComPtr<IMFAttributes> attributes;
        required(MFCreateAttributes(&attributes, 1));
        required(attributes->SetGUID(MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID));
        required(MFEnumDeviceSources(attributes.Get(), &devices_, &count_));
    }

    ~Devices() {
        for (UINT32 index = 0; index < count_; ++index) devices_[index]->Release();
        CoTaskMemFree(devices_);
    }

    std::span<IMFActivate*> list() const { return {devices_, count_}; }

private:
    IMFActivate** devices_ = nullptr;
    UINT32 count_ = 0;
};

struct Dimensions {
    UINT32 width = 0;
    UINT32 height = 0;
};

Dimensions format_camera(IMFSourceReader& reader) {
    Dimensions best;
    ComPtr<IMFMediaType> native;
    for (DWORD index = 0; index < 128; ++index) {
        ComPtr<IMFMediaType> type;
        const auto status = reader.GetNativeMediaType(video_stream, index, &type);
        if (status == MF_E_NO_MORE_TYPES) break;
        required(status);
        Dimensions candidate;
        if (FAILED(MFGetAttributeSize(type.Get(), MF_MT_FRAME_SIZE, &candidate.width, &candidate.height))) continue;
        if (candidate.width < 160 || candidate.height < 120 || candidate.width > 1280 || candidate.height > 720)
            continue;
        const auto area = candidate.width * candidate.height;
        const auto previous = best.width * best.height;
        constexpr auto preferred = 640u * 480u;
        const auto rate = [](UINT32 pixels) { return pixels <= preferred ? preferred - pixels : pixels; };
        if (!native || rate(area) < rate(previous)) {
            best = candidate;
            native = std::move(type);
        }
    }
    if (!native) throw std::runtime_error("No supported webcam resolution");

    required(reader.SetCurrentMediaType(video_stream, nullptr, native.Get()));
    ComPtr<IMFMediaType> output;
    required(MFCreateMediaType(&output));
    required(output->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
    required(output->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_RGB32));
    required(MFSetAttributeSize(output.Get(), MF_MT_FRAME_SIZE, best.width, best.height));
    required(reader.SetCurrentMediaType(video_stream, nullptr, output.Get()));
    required(reader.GetCurrentMediaType(video_stream, &output));
    Dimensions actual;
    required(MFGetAttributeSize(output.Get(), MF_MT_FRAME_SIZE, &actual.width, &actual.height));
    if (actual.width != best.width || actual.height != best.height)
        throw std::runtime_error("Unexpected webcam resolution");
    return actual;
}

struct LinearLock {
    IMFMediaBuffer* buffer;
    ~LinearLock() { buffer->Unlock(); }
};

struct FrameLock {
    IMF2DBuffer2* buffer;
    ~FrameLock() { buffer->Unlock2D(); }
};

struct SampleFrame {
    Exposure exposure{};
    std::vector<float> tensor;
};

SampleFrame convert_frame(IMFSample& sample, Dimensions size, LONG default_stride) {
    ComPtr<IMFMediaBuffer> buffer;
    required(sample.ConvertToContiguousBuffer(&buffer));
    const auto width = static_cast<int>(size.width);
    const auto height = static_cast<int>(size.height);
    const auto convert = [&](BYTE* top, LONG stride, BYTE* first, DWORD length) {
        const auto row_size = static_cast<std::int64_t>(width) * 4;
        const auto delta = static_cast<std::int64_t>(stride) * (height - 1);
        const auto offset = static_cast<std::int64_t>(reinterpret_cast<std::uintptr_t>(top)) -
                            static_cast<std::int64_t>(reinterpret_cast<std::uintptr_t>(first));
        if (!top || !first || std::abs(static_cast<std::int64_t>(stride)) < row_size ||
            offset + std::min<std::int64_t>(0, delta) < 0 ||
            offset + std::max<std::int64_t>(0, delta) + row_size > length)
            throw std::runtime_error("Invalid webcam buffer");
        const BgraFrame frame{top, stride, width, height};
        unsigned total = 0, low = 255, high = 0, above_noise = 0;
        for (int y = 1; y <= 8; ++y) {
            for (int x = 1; x <= 8; ++x) {
                const auto* bgr = frame.top + (y * height / 9) * stride + (x * width / 9) * 4;
                const auto luma = (29u * bgr[0] + 150u * bgr[1] + 77u * bgr[2]) / 256;
                total += luma;
                low = std::min(low, luma);
                high = std::max(high, luma);
                above_noise += luma >= 12;
            }
        }
        const Exposure exposure{total / 64, high - low, above_noise};
        return SampleFrame{exposure, exposure.quality() ? person_input(frame) : std::vector<float>{}};
    };

    ComPtr<IMF2DBuffer2> surface;
    BYTE* top = nullptr;
    BYTE* first = nullptr;
    DWORD length = 0;
    if (SUCCEEDED(buffer.As(&surface))) {
        LONG stride = 0;
        required(surface->Lock2DSize(MF2DBuffer_LockFlags_Read, &top, &stride, &first, &length));
        const FrameLock lock{surface.Get()};
        return convert(top, stride, first, length);
    }
    required(buffer->Lock(&first, nullptr, &length));
    const LinearLock lock{buffer.Get()};
    const auto offset = default_stride < 0 ? -static_cast<std::int64_t>(default_stride) * (height - 1) : 0;
    if (!first || offset > length) throw std::runtime_error("Invalid linear webcam buffer");
    return convert(first + offset, default_stride, first, length);
}

struct Burst {
    CameraResult status = CameraResult::uncertain;
    std::vector<std::vector<float>> frames;
};

struct TestProgress {
    HANDLE ready;
    HANDLE sampled;
    ULONGLONG start = GetTickCount64();
    void mark(const char* phase) const {
        if (ready) std::cout << "stage " << phase << ' ' << (GetTickCount64() - start) << std::endl;
    }
};

Burst capture(std::string_view selected, const Hash& hash, const TestProgress& progress) {
    progress.mark("enumeration");
    const MediaFoundation media;
    const Devices cameras;
    ComPtr<IMFMediaSource> source;
    for (auto* device : cameras.list()) {
        if (camera_id(device, hash) == selected) {
            progress.mark("activation");
            required(device->ActivateObject(IID_PPV_ARGS(&source)));
            break;
        }
    }
    if (!source) return {CameraResult::missing, {}};
    struct Shutdown {
        IMFMediaSource* device;
        ~Shutdown() { device->Shutdown(); }
    } shutdown{source.Get()};

    progress.mark("format");
    ComPtr<IMFAttributes> attributes;
    required(MFCreateAttributes(&attributes, 1));
    required(attributes->SetUINT32(MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, TRUE));
    ComPtr<IMFSourceReader> reader;
    required(MFCreateSourceReaderFromMediaSource(source.Get(), attributes.Get(), &reader));
    required(reader->SetStreamSelection(static_cast<DWORD>(MF_SOURCE_READER_ALL_STREAMS), FALSE));
    required(reader->SetStreamSelection(video_stream, TRUE));
    const auto size = format_camera(*reader.Get());
    ComPtr<IMFMediaType> negotiated;
    required(reader->GetCurrentMediaType(video_stream, &negotiated));
    UINT32 stride_bits = 0;
    LONG stride = 0;
    if (SUCCEEDED(negotiated->GetUINT32(MF_MT_DEFAULT_STRIDE, &stride_bits))) stride = std::bit_cast<LONG>(stride_bits);
    else required(MFGetStrideForBitmapInfoHeader(MFVideoFormat_RGB32.Data1, size.width, &stride));

    progress.mark("first-frame");
    Burst burst;
    ExposureBurst exposure;
    ULONGLONG first_frame = 0;
    const bool manual = progress.ready != nullptr;
    const auto allowance = manual ? 750u : 350u;
    for (unsigned read = 0; read < (manual ? 24u : 12u) && burst.frames.size() < 3; ++read) {
        if (first_frame && GetTickCount64() - first_frame >= allowance) break;
        DWORD flags = 0;
        ComPtr<IMFSample> sample;
        required(reader->ReadSample(video_stream, 0, nullptr, &flags, nullptr, &sample));
        if (flags & MF_SOURCE_READERF_ERROR) return {CameraResult::unavailable, {}};
        if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) return {CameraResult::uncertain, {}};
        if (flags & MF_SOURCE_READERF_ENDOFSTREAM) break;
        if (!sample) continue;
        if (!first_frame) {
            first_frame = GetTickCount64();
            progress.mark("sampling");
            if (progress.sampled && !SetEvent(progress.sampled)) return {CameraResult::unavailable, {}};
        }
        if (GetTickCount64() - first_frame >= allowance) break;
        auto frame = convert_frame(*sample.Get(), size, stride);
        const auto stable = exposure.record(frame.exposure);
        if (stable < 2) burst.frames.clear();
        if (stable) burst.frames.push_back(std::move(frame.tensor));
    }
    if (burst.frames.size() < 2) {
        burst.frames.clear();
        if (exposure.reported >= 3 && exposure.dark == exposure.reported) burst.status = CameraResult::dark;
    }
    if (manual) {
        std::cout << "exposure " << exposure.reported << ' ' << exposure.dark << ' '
                  << exposure.dim << ' ' << burst.frames.size() << std::endl;
    }
    progress.mark("release");
    return burst;
}

CameraResult verify(std::string_view selected, unsigned sensitivity, const Hash& hash,
                    const TestProgress& progress, unsigned wake) {
    progress.mark("model");
    const DetectorPackage package(worker_directory(), hash);
    HumanDetector detector(package.model);
    // Release the selected camera before running inference on the bounded tensors.
    if (progress.ready && !SetEvent(progress.ready)) return CameraResult::unavailable;
    auto burst = capture(selected, hash, progress);
    progress.mark("inference");
    std::vector<float> scores;
    for (auto& frame : burst.frames) {
        scores.push_back(detector.score(frame));
        if (HumanDetector::classify(scores.back(), std::min(sensitivity, wake)) == CameraResult::person) break;
    }
    const auto result = [&](unsigned level) {
        unsigned clear = 0;
        for (const auto score : scores) {
            const auto outcome = HumanDetector::classify(score, level);
            if (outcome == CameraResult::person) return outcome;
            if (outcome == CameraResult::clear) ++clear;
        }
        return clear >= 2 && clear == burst.frames.size() ? CameraResult::clear : burst.status;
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
            const MediaFoundation media;
            const Hash hash;
            const Devices devices;
            for (auto* device : devices.list()) std::cout << camera_id(device, hash) << '\t' << display_label(device) << '\n';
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
    } catch (HRESULT code) {
        return camera_exit_code(capture_error(code));
    } catch (const std::exception& error) {
        std::cerr << "Camera helper: " << error.what() << '\n';
        return camera_exit_code(CameraResult::unavailable);
    }
    return 2;
}
