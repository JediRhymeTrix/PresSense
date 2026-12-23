use std::time::{Duration, Instant};

use crate::{telemetry::{Frame, Presence}, tuning_model::Draft};

// The desktop preview mirrors the native gate policy but has no actuator.
#[derive(Default)]
pub struct Comparison {
    pub saved: Lane,
    pub draft: Lane,
}

pub struct Lane {
    config: Option<GatePolicy>,
    last: Option<Instant>,
    since: Option<Instant>,
    pub state: Presence,
    pub reason: &'static str,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct GatePolicy {
    motion: [u8; 9],
    still: [u8; 9],
    hysteresis: u8,
    stale: Duration,
    absence: Duration,
    returning: Duration,
}

impl From<&Draft> for GatePolicy {
    fn from(value: &Draft) -> Self {
        Self {
            motion: value.motion, still: value.still, hysteresis: value.hysteresis.min(30) as u8,
            stale: Duration::from_millis(value.stale),
            absence: Duration::from_millis(value.absence),
            returning: Duration::from_millis(value.return_delay),
        }
    }
}

impl Default for Lane {
    fn default() -> Self {
        Self { config: None, last: None, since: None, state: Presence::Unknown,
            reason: "Waiting for fresh radar data" }
    }
}

pub fn gate_hit(threshold: u8, value: u8, hysteresis: u8) -> bool {
    threshold != 0 && value >= threshold.saturating_sub(hysteresis).max(1)
}

impl Lane {
    pub fn reset(&mut self, reason: &'static str) {
        *self = Self { reason, ..Self::default() };
    }

    pub fn update(&mut self, draft: &Draft, frame: Option<(Instant, Frame)>, now: Instant) -> Option<Instant> {
        let config = GatePolicy::from(draft);
        let changed = self.config.is_some_and(|prior| prior != config);
        let previous = self.last;
        if changed { self.reset("Thresholds or timing changed; waiting for the next reading"); }
        self.config = Some(config);
        if self.last.is_some_and(|last| now.saturating_duration_since(last) >= config.stale) {
            self.reset("Radar reading expired");
            self.config = Some(config);
        }
        let Some((stamp, frame)) = frame else {
            self.reset("Waiting for fresh radar data");
            return None;
        };
        if stamp > now || now.duration_since(stamp) >= config.stale {
            return None;
        }
        if previous.is_some_and(|last| stamp <= last) {
            if changed { self.last = previous; }
            return self.last.map(|last| last + config.stale);
        }
        if self.last.is_some_and(|last| stamp.duration_since(last) >= config.stale) {
            self.since = None;
            self.state = Presence::Unknown;
        }
        self.last = Some(stamp);

        let holding = matches!(self.state, Presence::Present | Presence::Pending);
        let hysteresis = if holding { config.hysteresis } else { 0 };
        let positive = [(config.motion, frame.motion), (config.still, frame.still)]
            .into_iter().any(|(thresholds, energy)| thresholds.into_iter().zip(energy)
                .any(|(threshold, value)| gate_hit(threshold, value, hysteresis)));
        match (self.state, positive) {
            (Presence::Away, true) => {
                let since = *self.since.get_or_insert(stamp);
                if stamp.duration_since(since) >= config.returning {
                    self.state = Presence::Present;
                    self.reason = "Return confirmed";
                    self.since = None;
                } else {
                    self.reason = "Waiting for return debounce";
                }
            }
            (_, true) => {
                self.state = Presence::Present;
                self.reason = "Radar gate supports presence";
                self.since = None;
            }
            (Presence::Away, false) => {
                self.reason = "Absence confirmed";
                self.since = None;
            }
            (_, false) => {
                let since = *self.since.get_or_insert(stamp);
                if stamp.duration_since(since) >= config.absence {
                    self.state = Presence::Away;
                    self.reason = "Absence confirmed";
                    self.since = None;
                } else {
                    self.state = Presence::Pending;
                    self.reason = "Waiting for away delay";
                }
            }
        }
        Some(stamp + config.stale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_frames_independent_delays_hysteresis_and_staleness() {
        let mut saved = Draft::load("");
        saved.motion = [20; 9];
        saved.still = [0; 9];
        saved.hysteresis = 5;
        saved.absence = 400;
        saved.return_delay = 200;
        saved.stale = 550;
        let mut draft = saved.clone();
        draft.absence = 200;
        draft.return_delay = 0;
        draft.hysteresis = 0;
        let t = Instant::now();
        let mut lanes = Comparison::default();
        for (ms, energy, saved_state, draft_state) in [
            (0, 20, Presence::Present, Presence::Present),
            (100, 15, Presence::Present, Presence::Pending),
            (300, 0, Presence::Pending, Presence::Away),
            (700, 0, Presence::Away, Presence::Away),
            (800, 20, Presence::Away, Presence::Present),
            (900, 0, Presence::Away, Presence::Pending),
            (1000, 20, Presence::Away, Presence::Present),
            (1200, 20, Presence::Present, Presence::Present),
            (1750, 0, Presence::Pending, Presence::Pending),
        ] {
            let stamp = t + Duration::from_millis(ms);
            let frame = Frame { presence: Presence::Unknown, gate: None, display_ok: false, motion: [energy; 9], still: [0; 9] };
            lanes.saved.update(&saved, Some((stamp, frame)), stamp);
            lanes.draft.update(&draft, Some((stamp, frame)), stamp);
            assert_eq!((lanes.saved.state, lanes.draft.state), (saved_state, draft_state), "at {ms}");
        }
    }

    #[test]
    fn duplicate_frame_cannot_rearm_after_edit_and_disconnect_clears_timeline() {
        let mut draft = Draft::load("");
        draft.motion = [30; 9];
        let t = Instant::now();
        let frame = Frame { presence: Presence::Away, gate: None, display_ok: true, motion: [40; 9], still: [0; 9] };
        let mut lane = Lane::default();
        lane.update(&draft, Some((t, frame)), t);
        draft.absence += 100;
        lane.update(&draft, Some((t, frame)), t);
        assert_eq!(lane.state, Presence::Unknown);
        lane.update(&draft, Some((t, frame)), t);
        assert_eq!(lane.state, Presence::Unknown);
        lane.update(&draft, None, t);
        let later = t + Duration::from_millis(100);
        lane.update(&draft, Some((later, frame)), later);
        assert_eq!(lane.state, Presence::Present);
    }
}
