#include "linux_v4l2.hpp"

#include "human_detector.hpp"

#include <fcntl.h>
#include <libudev.h>
#include <linux/videodev2.h>
#include <openssl/evp.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include <chrono>
#include <fstream>
#include <memory>
#include <stdexcept>

namespace pressense {
namespace {

using Clock = std::chrono::steady_clock;
constexpr auto capture_budget = std::chrono::milliseconds(1100);
constexpr unsigned max_cameras = 64;
constexpr unsigned max_samples = 4;
constexpr unsigned max_side = 1280;
constexpr unsigned max_height = 720;
constexpr unsigned max_buffer = 4 * 1024 * 1024;
constexpr auto video_capture = V4L2_BUF_TYPE_VIDEO_CAPTURE;

std::string_view property(udev_device* device, const char* key) {
    if (const auto* value = udev_device_get_property_value(device, key)) return value;
    return {};
}

std::string_view attribute(udev_device* device, const char* key) {
    if (const auto* value = udev_device_get_sysattr_value(device, key)) return value;
    return {};
}

std::string camera_key(udev_device* video, udev_device* usb, std::string_view boot, std::string_view initialized) {
    const auto index = attribute(video, "index");
    const auto vendor = attribute(usb, "idVendor");
    const auto product = attribute(usb, "idProduct");
    const auto serial = attribute(usb, "serial");
    auto* interface = udev_device_get_parent_with_subsystem_devtype(video, "usb", "usb_interface");
    const auto channel = interface ? attribute(interface, "bInterfaceNumber") : std::string_view{};
    if (index.empty() || vendor.empty() || product.empty() || channel.empty()) return {};
    std::string identity = "pressense:linux-v4l2:";
    identity += vendor;
    identity += ':';
    identity += product;
    identity += ':';
    identity += channel;
    identity += ':';
    identity += index;
    if (!serial.empty()) {
        identity += ":serial:";
        identity += serial;
        return identity;
    }
    // Without a hardware serial this selection is valid only for this attachment.
    // A replacement plugged into the same port must never inherit approval.
    const auto path = property(video, "ID_PATH");
    if (path.empty() || boot.empty()) return {};
    identity += ":attachment:";
    identity += path;
    identity += ':';
    identity += boot;
    identity += ':';
    identity += initialized;
    return identity;
}

std::string camera_label(udev_device* device) {
    auto name = property(device, "ID_V4L_PRODUCT");
    if (name.empty()) name = "USB camera";
    std::string label(name.substr(0, 128));
    for (auto& byte : label) if (static_cast<unsigned char>(byte) < 32 || byte == 127) byte = ' ';
    return label;
}

struct Descriptor {
    explicit Descriptor(int value) : fd(value) {}
    ~Descriptor() { if (fd >= 0) close(fd); }
    Descriptor(const Descriptor&) = delete;
    Descriptor& operator=(const Descriptor&) = delete;
    int fd;
};

int control(int fd, unsigned long request, void* parameter) {
    int result;
    do { result = ioctl(fd, request, parameter); } while (result < 0 && errno == EINTR);
    return result;
}

void required(int fd, unsigned long request, void* parameter) {
    if (control(fd, request, parameter) < 0) throw v4l2_error(errno);
}

bool supported_layout(const v4l2_pix_format& format) {
    return format.pixelformat == V4L2_PIX_FMT_YUYV && format.width >= 160 &&
        format.width <= max_side && format.width % 2 == 0 &&
        format.height >= 120 && format.height <= max_height &&
        format.bytesperline >= format.width * 2 && format.bytesperline <= 4096;
}

V4l2Frame configure(int fd) {
    v4l2_capability info{};
    required(fd, VIDIOC_QUERYCAP, &info);
    const auto capabilities = info.capabilities & V4L2_CAP_DEVICE_CAPS ? info.device_caps : info.capabilities;
    if (!(capabilities & V4L2_CAP_VIDEO_CAPTURE) || !(capabilities & V4L2_CAP_STREAMING))
        throw CameraResult::unavailable;

    v4l2_format format{};
    bool matched = false;
    for (const auto width : {640u, 320u, 1280u}) {
        format = {};
        format.type = video_capture;
        format.fmt.pix.width = width;
        format.fmt.pix.height = width == 1280 ? 720 : width * 3 / 4;
        format.fmt.pix.pixelformat = V4L2_PIX_FMT_YUYV;
        format.fmt.pix.field = V4L2_FIELD_ANY;
        if (control(fd, VIDIOC_TRY_FMT, &format) < 0) {
            if (errno != EINVAL && errno != ENOTTY) throw v4l2_error(errno);
        } else if (supported_layout(format.fmt.pix)) {
            matched = true;
            break;
        }
    }
    if (!matched) throw CameraResult::unavailable;
    required(fd, VIDIOC_S_FMT, &format);
    const auto& pixel = format.fmt.pix;
    if (!supported_layout(pixel)) throw CameraResult::unavailable;
    const auto encoding = pixel.ycbcr_enc == V4L2_YCBCR_ENC_DEFAULT
        ? static_cast<unsigned>(V4L2_MAP_YCBCR_ENC_DEFAULT(pixel.colorspace)) : pixel.ycbcr_enc;
    const auto quantization = pixel.quantization == V4L2_QUANTIZATION_DEFAULT
        ? static_cast<unsigned>(V4L2_MAP_QUANTIZATION_DEFAULT(false, pixel.colorspace, encoding)) : pixel.quantization;
    return {pixel.width, pixel.height, pixel.bytesperline,
        quantization == V4L2_QUANTIZATION_FULL_RANGE, encoding == V4L2_YCBCR_ENC_709};
}

class Stream {
public:
    explicit Stream(int fd) : fd_(fd) {}
    ~Stream() {
        if (streaming_) {
            auto type = video_capture;
            (void)control(fd_, VIDIOC_STREAMOFF, &type);
        }
        for (const auto& buffer : buffers_) {
            if (buffer.address != MAP_FAILED) munmap(buffer.address, buffer.size);
        }
    }
    Stream(const Stream&) = delete;
    Stream& operator=(const Stream&) = delete;

    void start() {
        v4l2_requestbuffers request{};
        request.type = video_capture;
        request.memory = V4L2_MEMORY_MMAP;
        request.count = 3;
        required(fd_, VIDIOC_REQBUFS, &request);
        const auto count = std::min(request.count, static_cast<__u32>(buffers_.size()));
        if (!count) throw CameraResult::busy;
        for (unsigned index = 0; index < count; ++index) {
            auto item = descriptor();
            item.index = index;
            required(fd_, VIDIOC_QUERYBUF, &item);
            if (!item.length || item.length > max_buffer) throw CameraResult::unavailable;
            auto* address = mmap(nullptr, item.length, PROT_READ | PROT_WRITE, MAP_SHARED, fd_, item.m.offset);
            if (address == MAP_FAILED) throw v4l2_error(errno);
            buffers_[index] = {address, item.length};
            required(fd_, VIDIOC_QBUF, &item);
        }
        auto type = video_capture;
        required(fd_, VIDIOC_STREAMON, &type);
        streaming_ = true;
    }

    V4l2Burst capture(const V4l2Frame& format, Clock::time_point deadline) const {
        unsigned samples = 0;
        unsigned dark = 0;
        V4l2Burst burst;
        while (samples < max_samples) {
            const auto now = Clock::now();
            if (now >= deadline) break;
            pollfd waiting{fd_, POLLIN, 0};
            const auto delay = std::chrono::ceil<std::chrono::milliseconds>(deadline - now).count();
            const auto status = poll(&waiting, 1, static_cast<int>(delay));
            if (status < 0 && errno == EINTR) continue;
            if (status < 0) throw v4l2_error(errno);
            if (status == 0) break;
            if (waiting.revents & (POLLHUP | POLLNVAL)) throw CameraResult::missing;
            if (!(waiting.revents & POLLIN)) throw CameraResult::unavailable;
            auto item = descriptor();
            if (control(fd_, VIDIOC_DQBUF, &item) < 0) {
                if (errno == EAGAIN) continue;
                throw v4l2_error(errno);
            }
            if (item.index >= buffers_.size()) throw CameraResult::unavailable;
            if (++samples > 1 && !(item.flags & V4L2_BUF_FLAG_ERROR)) {
                const auto& buffer = buffers_[item.index];
                const auto minimum = static_cast<std::size_t>(format.stride) * (format.height - 1) + format.width * 2;
                if (buffer.address == MAP_FAILED || item.bytesused > buffer.size || item.bytesused < minimum)
                    throw CameraResult::uncertain;
                auto tensor = v4l2_tensor({static_cast<const std::uint8_t*>(buffer.address), item.bytesused}, format);
                if (tensor.empty()) ++dark;
                else burst.frames.push_back(std::move(tensor));
            }
            required(fd_, VIDIOC_QBUF, &item);
        }
        if (samples == 0) burst.status = CameraResult::timeout;
        else if (dark >= 2 && burst.frames.empty()) burst.status = CameraResult::dark;
        return burst;
    }

private:
    static v4l2_buffer descriptor() {
        v4l2_buffer buffer{};
        buffer.type = video_capture;
        buffer.memory = V4L2_MEMORY_MMAP;
        return buffer;
    }

    struct Buffer { void* address = MAP_FAILED; std::size_t size = 0; };
    std::array<Buffer, 4> buffers_{};
    int fd_;
    bool streaming_ = false;
};

std::uint8_t channel(int value) {
    return static_cast<std::uint8_t>(std::clamp(value / 256, 0, 255));
}

} // namespace

std::string camera_sha256(std::span<const std::uint8_t> bytes) {
    std::array<unsigned char, 32> digest{};
    unsigned size = 0;
    if (EVP_Digest(bytes.data(), bytes.size(), digest.data(), &size, EVP_sha256(), nullptr) != 1 ||
        size != digest.size()) throw std::runtime_error("Could not calculate SHA-256");
    constexpr std::string_view hex = "0123456789abcdef";
    std::string result;
    result.reserve(size * 2);
    for (const auto byte : digest) {
        result += hex[byte >> 4];
        result += hex[byte & 15];
    }
    return result;
}

CameraResult v4l2_error(int code) {
    switch (code) {
        case EACCES: case EPERM: return CameraResult::denied;
        case EBUSY: return CameraResult::busy;
        case ENODEV: case ENXIO: case ENOENT: return CameraResult::missing;
        case ETIMEDOUT: return CameraResult::timeout;
        default: return CameraResult::unavailable;
    }
}

std::vector<V4l2Camera> v4l2_cameras() {
    const std::unique_ptr<udev, decltype(&udev_unref)> context(udev_new(), udev_unref);
    if (!context) throw CameraResult::unavailable;
    const std::unique_ptr<udev_enumerate, decltype(&udev_enumerate_unref)> list(
        udev_enumerate_new(context.get()), udev_enumerate_unref);
    if (!list || udev_enumerate_add_match_subsystem(list.get(), "video4linux") < 0 ||
        udev_enumerate_scan_devices(list.get()) < 0) throw CameraResult::unavailable;
    std::ifstream boot_file("/proc/sys/kernel/random/boot_id");
    std::string boot;
    std::getline(boot_file, boot);
    std::vector<V4l2Camera> cameras;
    udev_list_entry* entry;
    unsigned seen = 0;
    udev_list_entry_foreach(entry, udev_enumerate_get_list_entry(list.get())) {
        // Fail closed rather than ignoring possible duplicate identities beyond the cap.
        if (++seen > max_cameras) throw CameraResult::unavailable;
        const auto* path = udev_list_entry_get_name(entry);
        const std::unique_ptr<udev_device, decltype(&udev_device_unref)> video(
            udev_device_new_from_syspath(context.get(), path), udev_device_unref);
        if (!video || !udev_device_get_is_initialized(video.get()) ||
            property(video.get(), "ID_V4L_CAPABILITIES").find(":capture:") == std::string_view::npos) continue;
        auto* usb = udev_device_get_parent_with_subsystem_devtype(video.get(), "usb", "usb_device");
        const auto* node = udev_device_get_devnode(video.get());
        if (!usb || !node || !std::string_view(node).starts_with("/dev/video")) continue;
        const std::string attachment(property(video.get(), "USEC_INITIALIZED"));
        if (attachment.empty()) continue;
        const auto key = camera_key(video.get(), usb, boot, attachment);
        if (key.empty()) continue;
        cameras.push_back({camera_sha256({reinterpret_cast<const std::uint8_t*>(key.data()), key.size()}),
            node, camera_label(video.get()), attachment, udev_device_get_devnum(video.get())});
    }
    return cameras;
}

const V4l2Camera* v4l2_selected(std::span<const V4l2Camera> cameras, std::string_view token) {
    const V4l2Camera* selected = nullptr;
    for (const auto& camera : cameras) {
        if (camera.token != token) continue;
        if (selected) return nullptr;
        selected = &camera;
    }
    return selected;
}

bool same_v4l2_attachment(const V4l2Camera& original, const V4l2Camera* current) {
    return current && original.token == current->token && original.number == current->number &&
        original.node == current->node && original.attachment == current->attachment;
}

std::vector<float> v4l2_tensor(std::span<const std::uint8_t> bytes, V4l2Frame frame) {
    if (frame.width < 160 || frame.width > max_side || frame.width % 2 != 0 ||
        frame.height < 120 || frame.height > max_height || frame.stride < frame.width * 2 ||
        frame.stride > 4096 || bytes.size() < static_cast<std::size_t>(frame.stride) * (frame.height - 1) + frame.width * 2)
        return {};
    std::vector<std::uint8_t> bgra(frame.width * frame.height * 4);
    const int y_scale = frame.full_range ? 256 : 298;
    const int r = frame.bt709 ? (frame.full_range ? 403 : 459) : (frame.full_range ? 359 : 409);
    const int b = frame.bt709 ? (frame.full_range ? 475 : 541) : (frame.full_range ? 454 : 516);
    const int gu = frame.bt709 ? (frame.full_range ? 48 : 55) : (frame.full_range ? 88 : 100);
    const int gv = frame.bt709 ? (frame.full_range ? 120 : 136) : (frame.full_range ? 183 : 208);
    for (unsigned y = 0; y < frame.height; ++y) {
        const auto* row = bytes.data() + y * frame.stride;
        auto* pixels = bgra.data() + y * frame.width * 4;
        for (unsigned x = 0; x < frame.width; x += 2) {
            const auto u = static_cast<int>(row[x * 2 + 1]) - 128;
            const auto v = static_cast<int>(row[x * 2 + 3]) - 128;
            for (unsigned i = 0; i < 2; ++i) {
                const auto luma = y_scale * std::max(0, static_cast<int>(row[(x + i) * 2]) - (frame.full_range ? 0 : 16));
                auto* pixel = pixels + (x + i) * 4;
                pixel[0] = channel(luma + b * u);
                pixel[1] = channel(luma - gu * u - gv * v);
                pixel[2] = channel(luma + r * v);
            }
        }
    }
    const BgraFrame converted{bgra.data(), static_cast<std::ptrdiff_t>(frame.width * 4),
        static_cast<int>(frame.width), static_cast<int>(frame.height)};
    return sufficiently_lit(converted) ? person_input(converted) : std::vector<float>{};
}

V4l2Burst v4l2_capture(const V4l2Camera& device) {
    const auto deadline = Clock::now() + capture_budget;
    const Descriptor opened(open(device.node.c_str(), O_RDWR | O_NONBLOCK | O_CLOEXEC | O_NOFOLLOW));
    if (opened.fd < 0) throw v4l2_error(errno);
    struct stat identity{};
    if (fstat(opened.fd, &identity) != 0 || !S_ISCHR(identity.st_mode) || identity.st_rdev != device.number)
        throw CameraResult::missing;
    // A video node can be reused between discovery and open. Bind the already-open
    // descriptor back to a fresh, unique match before issuing any camera ioctls.
    const auto cameras = v4l2_cameras();
    const auto* current = v4l2_selected(cameras, device.token);
    if (!same_v4l2_attachment(device, current)) throw CameraResult::missing;
    const auto format = configure(opened.fd);
    Stream stream(opened.fd);
    stream.start();
    return stream.capture(format, deadline);
}

} // namespace pressense
