//! Pure, private per-output eligibility for the opt-in playback timer.
//! No session discovery, clocks, effects, persistence or window/display handles.
#![allow(dead_code)]

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Playback {
    Playing,
    NotPlaying, // Complete sample; all reported sessions paused/stopped or absent.
    Unavailable, // Incomplete/unreadable, unsupported, timed out, stale or revoked.
}

/// One gate per output route. The owner assigns a fresh, never-reused scope
/// whenever watcher, rule or display identity changes. Mismatched events are
/// inert and cannot manufacture a new playing interval.
#[derive(Default)]
pub(crate) struct Gate {
    scope: Option<u64>,
    since_ms: Option<u64>,
    last_ms: u64,
    revision: u64,
    observation: u64,
    owned: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Permit {
    scope: u64,
    revision: u64,
    observation: u64,
}

impl Gate {
    /// Returns true only when this mode owns a cover that needs retirement.
    /// Repeated same-scope updates do not reset the idle interval.
    pub(crate) fn arm(&mut self, scope: Option<u64>) -> bool {
        if self.scope != scope {
            self.scope = scope;
            self.since_ms = None;
            self.last_ms = 0;
            self.observation = 0;
            self.revoke()
        } else { false }
    }

    fn revoke(&mut self) -> bool {
        if let Some(next) = self.revision.checked_add(1) {
            self.revision = next;
        } else {
            self.scope = None;
            self.since_ms = None;
        }
        std::mem::take(&mut self.owned)
    }

    /// Observation is the native mailbox version, not a player timestamp. A
    /// version change always retires the prior interval and permit, even if
    /// the newest aggregate is again Playing: a pause may have coalesced.
    /// Zero is a terminal native overflow/revocation marker for this scope.
    pub(crate) fn observe(&mut self, scope: u64, observation: u64,
        state: Playback, now_ms: u64) -> bool {
        if self.scope != Some(scope) { return false; }
        if observation == 0 {
            self.since_ms = None;
            self.scope = None;
            return self.revoke();
        }
        if observation < self.observation { return false; }
        if now_ms < self.last_ms {
            self.since_ms = None;
            return self.revoke();
        }
        self.last_ms = now_ms;
        let new = observation != self.observation;
        if !new && state == Playback::Playing { return false; }
        self.observation = observation;
        self.since_ms = (state == Playback::Playing).then_some(now_ms);
        self.revoke()
    }

    /// Call for current effective per-output focus/pointer/input activity only.
    pub(crate) fn activity(&mut self, scope: u64, now_ms: u64) -> bool {
        if self.scope != Some(scope) { return false; }
        let ordered = now_ms >= self.last_ms;
        self.last_ms = self.last_ms.max(now_ms);
        self.since_ms = self.since_ms.filter(|_| ordered).map(|_| now_ms);
        self.revoke()
    }

    /// Use the effective idle timeout; existing Idle::step, desktop and route
    /// ownership are independent mandatory gates at the actual effect dispatch.
    pub(crate) fn permit(&self, scope: u64, now_ms: u64, idle_ms: u64,
        existing_idle_eligible: bool) -> Option<Permit> {
        let since = self.since_ms?;
        (self.scope == Some(scope) && !self.owned && existing_idle_eligible
            && now_ms >= self.last_ms && now_ms.checked_sub(since)? >= idle_ms)
            .then_some(Permit { scope, revision: self.revision, observation: self.observation })
    }

    /// Invoke immediately before the owner applies a cover. Track ownership
    /// only on successful dispatch, and separately retry cover retirement
    /// through the owner's existing cleanup even after this gate disarms.
    pub(crate) fn commit(&mut self, permit: Permit, now_ms: u64, idle_ms: u64,
        existing_idle_eligible: bool, native_current: impl FnOnce(u64) -> bool,
        apply: impl FnOnce() -> bool) -> bool {
        if self.permit(permit.scope, now_ms, idle_ms, existing_idle_eligible) != Some(permit)
            || !native_current(permit.observation) {
            return false;
        }
        self.owned = apply();
        self.owned
    }
}

/// Shared effective-worker clock; OLED's existing Idle owns per-screen
/// activity, while this independently requires a stable playback interval.
#[derive(Default)]
pub(crate) struct Interval(Option<(u64, u64)>);
impl Interval {
    pub(crate) fn reset(&mut self) { self.0 = None; }
    pub(crate) fn update(&mut self, positive: Option<u64>, now_ms: u64) {
        if let Some(version) = positive.filter(|version| *version != 0) {
            if self.0.is_none_or(|(previous, since)| previous != version || now_ms < since) {
                self.0 = Some((version, now_ms));
            }
        } else { self.reset(); }
    }
    pub(crate) fn eligible(&self, now_ms: u64, timeout_ms: u64) -> bool {
        self.0.is_some_and(|(_, since)| now_ms.checked_sub(since)
            .is_some_and(|elapsed| elapsed >= timeout_ms))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const S: u64 = 1;
    fn started() -> Gate {
        let mut gate = Gate::default();
        assert!(!gate.arm(Some(S)));
        assert!(!gate.observe(S, 1, Playback::Playing, 100));
        gate
    }
    #[test]
    fn positive_edge_requires_full_timeout_and_preserves_existing_activity() {
        let mut gate = started();
        gate.observe(S, 1, Playback::Playing, 110);
        assert_eq!(gate.permit(S, 119, 20, true), None);
        assert_eq!(gate.permit(S, 120, 20, false), None);
        let allowed = gate.permit(S, 120, 20, true).unwrap();
        assert!(!gate.activity(S, 120));
        assert!(!gate.commit(allowed, 140, 20, true, |_| true, || panic!("stale permit")));
        assert!(gate.permit(S, 140, 20, true).is_some());
    }
    #[test]
    fn ineligible_edge_retires_owned_cover_and_rapid_reentry_waits() {
        let mut gate = started();
        let allowed = gate.permit(S, 120, 20, true).unwrap();
        assert!(gate.commit(allowed, 120, 20, true, |_| true, || true));
        assert_eq!(gate.permit(S, 120, 20, true), None);
        assert!(gate.observe(S, 2, Playback::NotPlaying, 121));
        assert!(!gate.observe(S, 2, Playback::NotPlaying, 121));
        gate.observe(S, 3, Playback::Playing, 121);
        assert_eq!(gate.permit(S, 140, 20, true), None);
        assert!(gate.permit(S, 141, 20, true).is_some());
    }
    #[test]
    fn existing_guards_and_replaced_scope_deny_late_permit() {
        let mut gate = started();
        let allowed = gate.permit(S, 120, 20, true).unwrap();
        assert!(!gate.commit(allowed, 120, 20, false, |_| true, || panic!("not idle")));
        assert!(!gate.arm(Some(2)));
        assert!(!gate.observe(S, 4, Playback::Playing, 125));
        assert!(!gate.commit(allowed, 200, 20, true, |_| true, || panic!("replaced route")));
        assert_eq!(gate.permit(2, 200, 20, true), None);
    }
    #[test]
    fn only_successful_owned_cover_is_retired() {
        let mut left = started();
        let mut right = started();
        let permit = left.permit(S, 120, 20, true).unwrap();
        assert!(left.commit(permit, 120, 20, true, |_| true, || true));
        let permit = right.permit(S, 120, 20, true).unwrap();
        assert!(!right.commit(permit, 120, 20, true, |_| true, || false));
        assert!(left.arm(None));
        assert!(!right.arm(None));
        assert!(!left.arm(None));
    }
    #[test]
    fn invalid_timestamp_fails_closed() {
        let mut gate = started();
        let permit = gate.permit(S, 120, 20, true).unwrap();
        assert!(gate.commit(permit, 120, 20, true, |_| true, || true));
        assert!(gate.observe(S, 2, Playback::Playing, 99));
        assert_eq!(gate.permit(S, 200, 20, true), None);
    }
    #[test]
    fn coalesced_loss_and_same_positive_retires_old_cover_and_permit() {
        let mut gate = started();
        let permit = gate.permit(S, 120, 20, true).unwrap();
        assert!(!gate.commit(permit, 120, 20, true, |_| false, || panic!("native version invalid")));
        assert!(gate.commit(permit, 120, 20, true, |v| v == 1, || true));
        assert!(gate.observe(S, 3, Playback::Playing, 121));
        assert!(!gate.observe(S, 2, Playback::NotPlaying, 122));
        assert!(!gate.commit(permit, 141, 20, true, |_| true, || panic!("prior interval")));
        assert_eq!(gate.permit(S, 140, 20, true), None);
        assert!(gate.permit(S, 141, 20, true).is_some());
    }

    #[test]
    fn overflow_and_unavailable_cannot_authorize() {
        let mut gate = started();
        gate.observe(S, 2, Playback::Unavailable, 120);
        assert_eq!(gate.permit(S, 140, 20, true), None);
        assert!(!gate.observe(S, 2, Playback::Playing, 141));
        assert_eq!(gate.permit(S, 200, 20, true), None);
        gate.observe(S, 0, Playback::Unavailable, 201);
        gate.observe(S, u64::MAX, Playback::Playing, 202);
        assert_eq!(gate.permit(S, 222, 20, true), None);
    }

    #[test]
    fn worker_interval_does_not_bypass_existing_selected_screen_idle() {
        let mut interval = Interval::default();
        interval.update(Some(2), 10);
        interval.update(Some(2), 40);
        assert!(!interval.eligible(59, 50));
        assert!(interval.eligible(60, 50));
        interval.update(Some(4), 61); // Coalesced new native generation.
        assert!(!interval.eligible(110, 50));
        assert!(interval.eligible(111, 50));
        interval.update(None, 112);
        assert!(!interval.eligible(1000, 50));
    }
}
