#pragma once

#include <array>
#include <cstddef>
#include <optional>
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
bool try_write_health_request(int fd, std::span<const char, 14> request);
std::optional<std::array<char, 8>> native_health_nonce();

} // namespace pressense
