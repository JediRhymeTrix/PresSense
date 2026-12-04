#include "linux_serial.hpp"

#include <libudev.h>

#include <algorithm>
#include <memory>

namespace pressense {
namespace {
constexpr std::string_view stable_prefix = "/dev/serial/by-id/";

bool matches(udev_device* device) {
    auto* usb = udev_device_get_parent_with_subsystem_devtype(device, "usb", "usb_device");
    if (!usb) return false;
    const auto* vendor = udev_device_get_sysattr_value(usb, "idVendor");
    const auto* product = udev_device_get_sysattr_value(usb, "idProduct");
    return vendor && product && std::string_view(vendor) == "303a" && std::string_view(product) == "1001";
}
}

bool stable_linux_radar_route(std::string_view path) {
    if (!path.starts_with(stable_prefix)) return false;
    const auto name = path.substr(stable_prefix.size());
    return !name.empty() && name != "." && name != ".." && name.size() <= 128 - stable_prefix.size() &&
           name.find('/') == name.npos && std::ranges::none_of(name, [](unsigned char byte) {
               return byte < 33 || byte > 126;
           });
}

LinuxRadarDiscovery::LinuxRadarDiscovery() {
    context_ = udev_new();
    if (!context_) return;
    monitor_ = udev_monitor_new_from_netlink(context_, "udev");
    if (monitor_ && (udev_monitor_filter_add_match_subsystem_devtype(monitor_, "tty", nullptr) < 0 ||
                     udev_monitor_enable_receiving(monitor_) < 0)) {
        monitor_ = udev_monitor_unref(monitor_);
    }
}

LinuxRadarDiscovery::~LinuxRadarDiscovery() {
    udev_monitor_unref(monitor_);
    udev_unref(context_);
}

int LinuxRadarDiscovery::fd() const { return monitor_ ? udev_monitor_get_fd(monitor_) : -1; }

bool LinuxRadarDiscovery::changed() {
    if (!monitor_) return false;
    bool received = false;
    for (unsigned count = 0; count < 64; ++count) {
        auto* event = udev_monitor_receive_device(monitor_);
        if (!event) break;
        received = true;
        udev_device_unref(event);
    }
    return received;
}

std::vector<LinuxRadarDevice> LinuxRadarDiscovery::devices() const {
    if (!context_) return {};
    const std::unique_ptr<udev_enumerate, decltype(&udev_enumerate_unref)> list(
        udev_enumerate_new(context_), udev_enumerate_unref);
    if (!list || udev_enumerate_add_match_subsystem(list.get(), "tty") < 0 ||
        udev_enumerate_scan_devices(list.get()) < 0) return {};
    std::vector<LinuxRadarDevice> result;
    auto* entry = udev_enumerate_get_list_entry(list.get());
    for (; entry; entry = udev_list_entry_get_next(entry)) {
        const std::unique_ptr<udev_device, decltype(&udev_device_unref)> device(
            udev_device_new_from_syspath(context_, udev_list_entry_get_name(entry)), udev_device_unref);
        if (!device || !matches(device.get())) continue;
        const auto* node = udev_device_get_devnode(device.get());
        if (!node || !std::string_view(node).starts_with("/dev/ttyACM")) continue;
        LinuxRadarDevice found{node, {}, udev_device_get_devnum(device.get())};
        auto* link = udev_device_get_devlinks_list_entry(device.get());
        for (; link; link = udev_list_entry_get_next(link)) {
            const std::string_view path = udev_list_entry_get_name(link);
            if (stable_linux_radar_route(path) && (found.stable.empty() || path < found.stable)) found.stable = path;
        }
        result.push_back(std::move(found));
    }
    std::ranges::sort(result, {}, &LinuxRadarDevice::node);
    return result;
}

} // namespace pressense
