#pragma once

#include "presence_actions.hpp"

#include <array>
#include <memory>
#include <string_view>
#include <sys/types.h>

struct sd_bus;

namespace pressense {

bool kde_wayland_environment();

class LinuxSession final : public ActionBackend {
public:
    LinuxSession();
    ~LinuxSession() override;
    LinuxSession(const LinuxSession&) = delete;
    LinuxSession& operator=(const LinuxSession&) = delete;

    int session_fd() const;
    void refresh();
    std::array<sd_bus*, 4> buses() const;
    void process();
    bool active() const;
    bool owns_compositor(pid_t compositor) const;
    bool sleeping() const;
    bool locked() const;

    bool set(IdleRequest kind, bool enabled) override;
    bool supports_lock() const override { return false; }
    bool lock_session() override { return false; }

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

} // namespace pressense
