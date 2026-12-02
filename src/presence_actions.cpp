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
    lock_attempted_ = false;
    lock_at_.reset();
}

void PresenceActions::update(Millis now, State state, bool return_evidence) {
    if (state != State::away) {
        lock_attempted_ = false;
        lock_at_.reset();
    }
    if (state == State::present && !confirmed_present_) {
        confirmed_present_ = true;
        if (policy_.display && !display_) display_ = backend_.set(IdleRequest::display, true);
        if (policy_.system && !system_) system_ = backend_.set(IdleRequest::system, true);
    }
    // Pending loss after confirmed presence does not churn native assertions.
    // Startup pending never acquires one, and unknown means loss of ownership.
    if ((state == State::away || state == State::unknown) && confirmed_present_) {
        confirmed_present_ = false;
        release();
    }
    if (state != State::away || !policy_.lock_ms || !backend_.supports_lock() || lock_attempted_) return;
    if (return_evidence) {
        lock_at_.reset();
        return;
    }
    if (!lock_at_) lock_at_ = now + policy_.lock_ms;
    if (now >= *lock_at_) {
        lock_at_.reset();
        lock_attempted_ = true;
        (void)backend_.lock_session();
    }
}

} // namespace pressense
