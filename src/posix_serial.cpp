#include "posix_serial.hpp"

#include <cerrno>
#include <fcntl.h>
#include <sys/file.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <termios.h>
#include <unistd.h>

namespace pressense {

int open_owned_lease(const char* path) {
    const int fd = ::open(path, O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC, 0600);
    if (fd < 0) return -1;
    struct stat info{};
    if (fstat(fd, &info) != 0 || !S_ISREG(info.st_mode) ||
        info.st_uid != getuid() || flock(fd, LOCK_EX | LOCK_NB) != 0) {
        close(fd);
        return -1;
    }
    return fd;
}

int open_serial(const char* path) {
    const int fd = ::open(path, O_RDWR | O_NOCTTY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) return -1;
#ifndef __APPLE__
    if (flock(fd, LOCK_EX | LOCK_NB) != 0) {
        close(fd);
        return -1;
    }
#endif
    termios tty{};
    if (ioctl(fd, TIOCEXCL) != 0 || tcgetattr(fd, &tty) != 0) {
        close(fd);
        return -1;
    }
    cfmakeraw(&tty);
    tty.c_cflag |= CLOCAL | CREAD;
#ifdef CRTSCTS
    tty.c_cflag &= ~CRTSCTS;
#else
    tty.c_cflag &= ~(CCTS_OFLOW | CRTS_IFLOW);
#endif
    if (cfsetspeed(&tty, B115200) != 0 || tcsetattr(fd, TCSAFLUSH, &tty) != 0) {
        close(fd);
        return -1;
    }
    return fd;
}

SerialRead read_serial(int fd, std::span<std::uint8_t> buffer) {
    const auto count = ::read(fd, buffer.data(), buffer.size());
    if (count > 0) return {ReadStatus::data, static_cast<std::size_t>(count)};
    if (count < 0 && (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR)) {
        return {ReadStatus::retry};
    }
    return {ReadStatus::removed};
}

} // namespace pressense
