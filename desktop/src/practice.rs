//! Synthetic input clock. No access to the operator's capture labels or draft.
use crate::telemetry::{Frame, Presence};
use std::time::Duration;

pub fn signal(elapsed: Duration) -> (&'static str, u64, Option<Frame>) {
    let second = elapsed.as_secs() % 68;
    let (label, end, energy) = match second {
        0..=15 => ("Seated", 16, 66),
        16..=31 => ("Leaning back", 32, 30),
        32..=34 => ("Leaving · motion continues", 35, 57),
        35..=50 => ("Empty desk", 51, 6),
        51..=65 => ("Returned", 66, 78),
        _ => return ("Signal gap", 68 - second, None),
    };
    let mut motion = [0; 9];
    let mut still = [0; 9];
    motion[2] = energy + ((elapsed.as_millis() / 200) % 3) as u8;
    still[2] = energy / 2;
    motion[3] = energy / 4;
    (label, end - second, Some(Frame { motion, still, presence: Presence::Unknown,
        gate: Some(2), display_ok: false }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_exit_then_gap_without_fabricated_empty_frames() {
        let at = |second| signal(Duration::from_secs(second)).2;
        assert!(at(34).unwrap().motion[2] > 50);
        assert!(at(35).unwrap().motion[2] < 10);
        assert!(at(51).unwrap().motion[2] > 70);
        assert!(at(66).is_none() && at(67).is_none());
        assert!(at(68).unwrap().motion[2] > 60);
    }
}
