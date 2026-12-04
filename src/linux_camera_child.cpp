#include "linux_camera.hpp"

#include <fcntl.h>
#include <signal.h>
#include <spawn.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

#include <cerrno>
#include <vector>

extern char** environ;

namespace pressense {

LinuxCameraChild::~LinuxCameraChild() {
    cancel();
    (void)take_exit();
    if (ready_ >= 0) close(ready_);
}

bool LinuxCameraChild::launch(const std::filesystem::path& path, std::span<std::string> command, bool output) {
    if (pid_ >= 0 || path.empty() || command.empty()) return false;
    const auto parent_pid = getpid();
    const auto test_fd = static_cast<int>(syscall(SYS_pidfd_open, parent_pid, 0));
    if (test_fd < 0) return false;
    close(test_fd);
    const auto parent = std::to_string(parent_pid);
    std::vector<char*> args;
    args.reserve(command.size() + 3);
    args.push_back(const_cast<char*>(path.c_str()));
    args.push_back(const_cast<char*>(parent.c_str()));
    for (auto& entry : command) args.push_back(entry.data());
    args.push_back(nullptr);

    posix_spawn_file_actions_t files;
    if (posix_spawn_file_actions_init(&files) != 0) return false;
    bool prepared = posix_spawn_file_actions_addopen(&files, STDIN_FILENO, "/dev/null", O_RDONLY, 0) == 0;
    if (!output) {
        prepared = prepared &&
            posix_spawn_file_actions_addopen(&files, STDOUT_FILENO, "/dev/null", O_WRONLY, 0) == 0 &&
            posix_spawn_file_actions_addopen(&files, STDERR_FILENO, "/dev/null", O_WRONLY, 0) == 0;
    }
    prepared = prepared && posix_spawn_file_actions_addclosefrom_np(&files, STDERR_FILENO + 1) == 0;
    pid_t child = -1;
    const auto started = prepared && posix_spawn(&child, path.c_str(), &files, nullptr, args.data(), environ) == 0;
    posix_spawn_file_actions_destroy(&files);
    if (!started) return false;

    const auto fd = static_cast<int>(syscall(SYS_pidfd_open, child, 0));
    if (fd < 0) {
        // A resource failure after launch must still stop and reap the worker.
        kill(child, SIGKILL);
        while (waitpid(child, nullptr, 0) < 0 && errno == EINTR) {}
        return false;
    }
    pid_ = child;
    ready_ = fd;
    canceled_ = false;
    return true;
}

std::optional<int> LinuxCameraChild::take_exit() {
    if (pid_ < 0) return std::nullopt;
    int status = 0;
    pid_t ended;
    do { ended = waitpid(pid_, &status, WNOHANG); } while (ended < 0 && errno == EINTR);
    if (ended == 0) return std::nullopt;
    close(ready_);
    ready_ = -1;
    pid_ = -1;
    if (canceled_) return std::nullopt;
    return ended > 0 && WIFEXITED(status) ? WEXITSTATUS(status) : camera_exit_code(CameraResult::unavailable);
}

void LinuxCameraChild::cancel() {
    if (pid_ >= 0 && !canceled_) {
        canceled_ = true;
        // This child is never reaped anywhere else, so its PID cannot be reused here.
        kill(pid_, SIGKILL);
    }
}

void LinuxCameraChild::reap_canceled() {
    if (canceled_) (void)take_exit();
}

} // namespace pressense
