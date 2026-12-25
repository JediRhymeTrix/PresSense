#pragma once

#include "posix_serial.hpp"
#include "recording.hpp"

#include <cerrno>
#include <poll.h>
#include <unistd.h>

namespace pressense {

struct RecordingDescriptor {
    explicit RecordingDescriptor(int value) : fd(value) {}
    RecordingDescriptor(const RecordingDescriptor&) = delete;
    RecordingDescriptor& operator=(const RecordingDescriptor&) = delete;
    int fd;
    ~RecordingDescriptor() { reset(-1); }
    void reset(int next) {
        if (fd >= 0) close(fd);
        fd = next;
    }
};

inline int record_posix(const auto& open_selected) {
    RecordingDescriptor serial{open_selected()};
    if (serial.fd < 0)
        throw std::runtime_error("Cannot open the selected radar. Stop monitoring and verify port access.");
    std::cerr << "Recording. Enter lean, away, blip, return, sit, or stop. Start seated.\n";
    RecordingRun run(std::cout);
    run.recording.link(0, true);
    std::array<std::uint8_t, 512> bytes{};
    while (run.running()) {
        if (serial.fd < 0) {
            std::this_thread::sleep_for(std::chrono::milliseconds(250));
            if (!run.running()) break;
            serial.reset(open_selected());
            if (serial.fd >= 0) run.recording.link(run.now(), true);
            continue;
        }
        pollfd input{serial.fd, POLLIN, 0};
        const auto ready = poll(&input, 1, 100);
        if (ready == 0 || (ready < 0 && errno == EINTR)) continue;
        if (ready > 0 && (input.revents & POLLIN)) {
            const auto result = read_serial(serial.fd, bytes);
            if (result.status == ReadStatus::data) {
                run.recording.ingest(run.now(), std::span(bytes).first(result.bytes));
                continue;
            }
            if (result.status == ReadStatus::retry && !(input.revents & (POLLHUP | POLLERR | POLLNVAL))) continue;
        }
        run.recording.link(run.now(), false);
        serial.reset(-1);
    }
    serial.reset(-1);
    run.recording.finish(run.now());
    return 0;
}

} // namespace pressense
