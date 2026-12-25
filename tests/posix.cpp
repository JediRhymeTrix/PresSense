#include "posix_serial.hpp"

#include <array>
#include <cstdlib>
#include <fcntl.h>
#include <iostream>
#include <string_view>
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
    char lease_path[] = "/tmp/pressense-ci-lease-XXXXXX";
    Fd created{mkstemp(lease_path)};
    check(created.value >= 0, "create isolated lease fixture");
    {
        Fd owner{open_owned_lease(lease_path)};
        check(owner.value >= 0, "open the per-user agent lease");
        Fd second{open_owned_lease(lease_path)};
        check(second.value == -1, "a second agent cannot acquire the lease");
    }
    Fd regained{open_owned_lease(lease_path)};
    check(regained.value >= 0, "closing the old lease permits handoff");
    check(unlink(lease_path) == 0, "remove isolated lease fixture");

    Fd master{posix_openpt(O_RDWR | O_NOCTTY)};
    check(master.value >= 0, "open pseudo-terminal");
    check(grantpt(master.value) == 0 && unlockpt(master.value) == 0, "grant pseudo-terminal slave");
    auto* path = ptsname(master.value);
    check(path != nullptr, "obtain tty slave path");
    Fd reader{open_serial(path)};
    check(reader.value >= 0, "open raw exclusive serial reader");
#ifndef __APPLE__
    Fd second{open_serial(path)};
    check(second.value == -1, "second reader cannot acquire the Linux tty");
#endif
    // The macOS fixture verifies raw PTY data and hangup. It permits a second
    // open even after TIOCEXCL, so test the app's real per-user lease above.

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

    constexpr std::array<char, 14> request{'P','S','H','?',' ','a','1','b','2','c','3','d','4','\n'};
    check(!try_write_health_request(master.value, request), "refuse writes on a blocking descriptor");
    check(try_write_health_request(reader.value, request), "send the bounded request on the already-open descriptor");
    pollfd master_event{master.value, POLLIN, 0};
    check(poll(&master_event, 1, 1000) == 1, "wait for the synthetic bridge to receive the request");
    std::array<char, 14> query{};
    check(::read(master.value, query.data(), query.size()) == static_cast<ssize_t>(query.size()) &&
          query == request, "deliver exact challenge bytes without touching line settings");
    const auto nonce = native_health_nonce();
    check(nonce && std::string_view(nonce->data(), nonce->size()).find_first_not_of("0123456789abcdef") ==
          std::string_view::npos, "use a fixed hexadecimal nonce");

    close(master.value);
    master.value = -1;
    check(poll(&event, 1, 1000) == 1, "serial removal wakes the reader");
    check(read_serial(reader.value, bytes).status == ReadStatus::removed, "recognize disconnected serial");
}
