#pragma once

#include "display_groups.hpp"
#include "media_pause.hpp"

#include <iosfwd>
#include <memory>
#include <sys/types.h>

namespace pressense {

class LinuxDpms final : public DisplayPower {
public:
    LinuxDpms();
    ~LinuxDpms() override;
    LinuxDpms(const LinuxDpms&) = delete;
    LinuxDpms& operator=(const LinuxDpms&) = delete;

    int fd() const;
    short prepare_wait();
    void finish_wait(short events);
    void tick(Millis now);
    void settle_restore();
    std::optional<Millis> deadline() const;
    bool take_topology_change();
    bool topology_pending() const;
    bool take_manual_wake();
    bool advertised() const;
    pid_t compositor() const;
    void print(std::ostream& out) const;
    void scope(bool owned_session, bool unlocked, bool explicit_opt_in);

    bool healthy() const override;
    bool notification_route(AwayAction, std::span<const std::string>) const override;
    bool supports_sleep(std::span<const std::string> selected) const override;
    bool sleep_displays() override;
    void pause_current_media(bool toggle, MediaDeadline cutoff) noexcept override { media_pause_.request(toggle, cutoff); }
    void cancel_media_pause() noexcept override { media_pause_.cancel(); }
    bool wake_displays() override;

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
    MediaPauseWorker media_pause_;
};

} // namespace pressense
