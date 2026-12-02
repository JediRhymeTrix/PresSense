#pragma once

#include <cstddef>
#include <cstdint>
#include <span>

namespace pressense {

enum class ReadStatus { data, retry, removed };
struct SerialRead {
    ReadStatus status;
    std::size_t bytes = 0;
};

int open_owned_lease(const char* path);
int open_serial(const char* path);
SerialRead read_serial(int fd, std::span<std::uint8_t> buffer);

} // namespace pressense
