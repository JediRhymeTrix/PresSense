#pragma once

#include <string>
#include <string_view>
#include <vector>
#include <sys/types.h>

struct udev;
struct udev_monitor;

namespace pressense {

struct LinuxRadarDevice {
    std::string node;
    std::string stable;
    dev_t device_number;
};

class LinuxRadarDiscovery {
public:
    LinuxRadarDiscovery();
    ~LinuxRadarDiscovery();
    LinuxRadarDiscovery(const LinuxRadarDiscovery&) = delete;
    LinuxRadarDiscovery& operator=(const LinuxRadarDiscovery&) = delete;

    int fd() const;
    bool changed();
    std::vector<LinuxRadarDevice> devices() const;

private:
    udev* context_ = nullptr;
    udev_monitor* monitor_ = nullptr;
};

bool stable_linux_radar_route(std::string_view path);

} // namespace pressense
