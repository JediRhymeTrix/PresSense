#include "presence_actions.hpp"

namespace pressense {

PresenceActions::~PresenceActions() { release(); }

void PresenceActions::release() {
    if (display_) display_ = !backend_.set(IdleRequest::display, false);
    if (system_) system_ = !backend_.set(IdleRequest::system, false);
}

void PresenceActions::configure(PowerPolicy policy) {
    release();
    policy_ = policy;
    confirmed_present_ = false;
    display_attempted_ = false;
    lock_attempted_ = false;
    lock_at_.reset();
}

bool PresenceActions::update(Millis now, State state, bool return_evidence, bool allow_display) {
    if (state != State::away) {
        lock_attempted_ = false;
        lock_at_.reset();
    }
    if (state == State::present && !confirmed_present_) {
        confirmed_present_ = true;
        if (policy_.system && !system_) system_ = backend_.set(IdleRequest::system, true);
    }
    if (!allow_display && display_) display_ = !backend_.set(IdleRequest::display, false);
    if (state == State::present && allow_display && policy_.display && !display_ && !display_attempted_) {
        display_attempted_ = true;
        display_ = backend_.set(IdleRequest::display, true);
    }
    // Pending loss after confirmed presence does not churn native assertions.
    // Startup pending never acquires one, and unknown means loss of ownership.
    if ((state == State::away || state == State::unknown) && confirmed_present_) {
        confirmed_present_ = false;
        display_attempted_ = false;
        release();
    }
    if (state != State::away || !policy_.lock_ms || lock_attempted_) return false;
    if (return_evidence) {
        lock_at_.reset();
        return false;
    }
    if (!lock_at_) {
        if (!backend_.supports_lock()) {
            lock_attempted_ = true;
            return false;
        }
        lock_at_ = now + policy_.lock_ms;
    }
    if (now >= *lock_at_) {
        lock_at_.reset();
        lock_attempted_ = true;
        return backend_.lock_session();
    }
    return false;
}

} // namespace pressense
