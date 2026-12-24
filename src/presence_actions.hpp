#pragma once

#include "presence.hpp"

namespace pressense {

enum class IdleRequest { display, system };

class ActionBackend {
public:
    virtual ~ActionBackend() = default;
    virtual bool set(IdleRequest kind, bool enabled) = 0;
    virtual bool supports_lock() const = 0;
    virtual bool lock_session() = 0;
};

class PresenceActions {
public:
    PresenceActions(PowerPolicy policy, ActionBackend& backend) : policy_(policy), backend_(backend) {}
    ~PresenceActions();
    PresenceActions(const PresenceActions&) = delete;
    PresenceActions& operator=(const PresenceActions&) = delete;

    void configure(PowerPolicy policy);
    bool update(Millis now, State state, bool return_evidence = false, bool allow_display = true);
    std::optional<Millis> deadline() const { return lock_at_; }
    bool supports_lock() const { return backend_.supports_lock(); }

private:
    void release();

    PowerPolicy policy_;
    ActionBackend& backend_;
    std::optional<Millis> lock_at_;
    bool confirmed_present_ = false;
    bool lock_attempted_ = false;
    bool display_ = false;
    bool display_attempted_ = false;
    bool system_ = false;
};

} // namespace pressense
