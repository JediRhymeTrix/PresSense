#include "posix_serial.hpp"

#include <array>
#include <cstdlib>
#include <fcntl.h>
#include <iostream>
#include <poll.h>
#include <unistd.h>

using namespace pressense;

namespace {

void check(bool condition, const char* message) {
    if (!condition) {
        std::cerr << message << '\n';
        std::exit(EXIT_FAILURE);
    }
}

struct Fd {
    int value;
    ~Fd() { if (value >= 0) close(value); }
};

} // namespace

int main() {
    Fd master{posix_openpt(O_RDWR | O_NOCTTY)};
    check(master.value >= 0, "open pseudo-terminal");
    check(grantpt(master.value) == 0 && unlockpt(master.value) == 0, "grant pseudo-terminal slave");
    auto* path = ptsname(master.value);
    check(path != nullptr, "obtain tty slave path");
    Fd reader{open_serial(path)};
    check(reader.value >= 0, "open raw exclusive serial reader");
    check(open_serial(path) == -1, "second reader cannot acquire the owned port");

    const std::array<std::uint8_t, 7> engineering_prefix{244, 243, 242, 241, 35, 0, 1};
    check(write(master.value, engineering_prefix.data(), engineering_prefix.size()) ==
          static_cast<ssize_t>(engineering_prefix.size()), "provide synthetic sensor bytes");
    pollfd event{reader.value, POLLIN, 0};
    check(poll(&event, 1, 1000) == 1, "wait for readable serial device");
    std::array<std::uint8_t, 7> bytes{};
    const auto data = read_serial(reader.value, bytes);
    check(data.status == ReadStatus::data && data.bytes == bytes.size() &&
          bytes == engineering_prefix, "read serial data verbatim");
    check(read_serial(reader.value, bytes).status == ReadStatus::retry, "empty input is retryable");

    close(master.value);
    master.value = -1;
    check(poll(&event, 1, 1000) == 1, "serial removal wakes the reader");
    check(read_serial(reader.value, bytes).status == ReadStatus::removed, "recognize disconnected serial");
}
