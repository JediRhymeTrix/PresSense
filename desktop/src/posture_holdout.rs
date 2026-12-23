//! Non-actuating evaluation of an independently acquired and already decoded
//! holdout. This scorer does not accept files, certify provenance, or apply settings.
use crate::calibrated_model::{CalibratedModel, Evaluator, ModelRow, Observation, Phase, Pose, Timing, Transition};

const MAX_ROWS: usize = 50_000;
const MAX_DURATION: u64 = 30 * 60 * 1000;
const MIN_SCORABLE_MS: u64 = 1000;
const MIN_SCORABLE_REPORTS: u32 = 3;
const REQUIRED_COVERAGE_PERCENT: u64 = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boundaries {
    /// Sit, Lean, Depart, Away, Approach, Return; then capture end.
    pub marks_ms: [u64; 7],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhaseScore {
    pub duration_ms: u64,
    pub matching_ms: u64,
    pub different_ms: u64,
    pub pending_ms: u64,
    pub uncertain_ms: u64,
    pub unavailable_ms: u64,
    pub matching_reports: u32,
}

impl PhaseScore {
    fn adequate(self) -> bool {
        self.duration_ms >= MIN_SCORABLE_MS && self.matching_reports >= MIN_SCORABLE_REPORTS &&
            self.different_ms == 0 &&
            self.matching_ms.saturating_mul(100) >= REQUIRED_COVERAGE_PERCENT.saturating_mul(self.duration_ms)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Timing, Labels, NotEnoughData, WrongEpoch, FrameOrder, InvalidEnergy, Model, NotIndependent,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Score {
    pub sit: PhaseScore,
    pub lean: PhaseScore,
    pub away: PhaseScore,
    pub returned: PhaseScore,
    pub away_delay_ms: Option<u64>,
    pub return_delay_ms: Option<u64>,
    pub return_band_reports: u32,
    pub unexpected_transitions: u32,
    pub expired_gaps: u32,
}

impl Score {
    /// Numerical gate only. Approval still requires independently captured live
    /// data from the exact same selected bridge, at a later capture, explicitly
    /// accepted by the operator for the exact frozen draft and timing.
    pub fn continuous_match(&self) -> bool {
        self.sit.adequate() && self.lean.adequate() && self.away.adequate() &&
            self.returned.adequate() && self.return_band_reports != 0 &&
            self.away_delay_ms.is_some() && self.return_delay_ms.is_some() &&
            self.unexpected_transitions == 0 && self.expired_gaps == 0
    }
}

/// Labels and rows come from the same independent live recording. Recordings
/// accept distinct sequence IDs sharing a timestamp but never later/out-of-order
/// rows, forged extra time, or a source handoff. `training` contains the four
/// original training windows; reject replaying one unchanged waveform in place
/// of its independent phase even if only time/sequence or source ID changed.
pub fn score(model: &CalibratedModel, timing: Timing, recording_epoch: u64,
             training: [&[ModelRow]; 4], bounds: Boundaries, rows: &[ModelRow]) -> Result<Score, Failure> {
    if rows.len() < 4 * MIN_SCORABLE_REPORTS as usize || rows.len() > MAX_ROWS {
        return Err(Failure::NotEnoughData);
    }
    let [sit, lean, depart, away, approach, returned, end] = bounds.marks_ms;
    if sit != 0 || end > MAX_DURATION || bounds.marks_ms.windows(2).any(|p| p[0] >= p[1]) {
        return Err(Failure::Labels);
    }
    let mut classifier = Evaluator::new(model, recording_epoch, timing).ok_or(Failure::Model)?;
    let boundary = timing.stale_ms.min(500);
    let starts = [
        sit.saturating_add(timing.posture_ms + boundary),
        lean.saturating_add(timing.posture_ms + boundary),
        away.saturating_add(timing.away_ms + boundary),
        returned.saturating_add(timing.return_ms + boundary),
    ];
    let ends = [lean, depart, approach, end];
    if starts.iter().zip(&ends).any(|(start, finish)| finish.saturating_sub(*start) < MIN_SCORABLE_MS) {
        return Err(Failure::Timing);
    }

    let phase_starts = [sit, lean, away, returned];
    for (stage, original) in training.into_iter().enumerate() {
        if original.is_empty() { return Err(Failure::NotIndependent); }
        let independent = rows.iter().filter(|row|
            (phase_starts[stage]..ends[stage]).contains(&row.timestamp));
        // Neither correlated adjacent rows nor the same waveform with a new
        // clock can stand in for genuinely separate acquisition.
        if independent.clone().count() == original.len() &&
            independent.zip(original).all(|(new, old)| new.energies == old.energies) {
            return Err(Failure::NotIndependent);
        }
    }

    let mut scores = std::array::from_fn::<_, 4, _>(|i|
        PhaseScore { duration_ms: ends[i] - starts[i], ..PhaseScore::default() });
    let mut result = Score::default();
    let mut previous: Option<(&ModelRow, Observation)> = None;
    for row in rows {
        if row.epoch != recording_epoch { return Err(Failure::WrongEpoch); }
        if row.timestamp >= end || previous.is_some_and(|(prior, _)|
            row.sequence <= prior.sequence || row.timestamp < prior.timestamp) { return Err(Failure::FrameOrder); }
        if row.energies.iter().any(|value| *value > 100) { return Err(Failure::InvalidEnergy); }
        if let Some((prior, observed)) = previous {
            account(&mut scores, starts, ends, prior.timestamp, row.timestamp,
                    Some(observed), timing.stale_ms);
            if row.timestamp - prior.timestamp >= timing.stale_ms {
                result.expired_gaps = result.expired_gaps.saturating_add(1);
            }
        } else {
            account(&mut scores, starts, ends, sit, row.timestamp, None, timing.stale_ms);
        }

        let reading = classifier.observe(*row).ok_or(Failure::Model)?;
        match reading.transition {
            Transition::EnterAway if (away..approach).contains(&row.timestamp) && result.away_delay_ms.is_none() => {
                result.away_delay_ms = Some(row.timestamp - away);
            }
            Transition::ConfirmReturn if (approach..end).contains(&row.timestamp) &&
                result.away_delay_ms.is_some() && result.return_delay_ms.is_none() => {
                result.return_delay_ms = Some(row.timestamp - approach);
            }
            Transition::None => (),
            _ => result.unexpected_transitions = result.unexpected_transitions.saturating_add(1),
        }
        if (approach..end).contains(&row.timestamp) && reading.matched == Some(Pose::Return) {
            result.return_band_reports = result.return_band_reports.saturating_add(1);
        }
        for i in 0..scores.len() {
            if (starts[i]..ends[i]).contains(&row.timestamp) && verdict(i, reading) == Verdict::Matching {
                scores[i].matching_reports = scores[i].matching_reports.saturating_add(1);
            }
        }
        previous = Some((row, reading));
    }
    let (last, observation) = previous.ok_or(Failure::NotEnoughData)?;
    account(&mut scores, starts, ends, last.timestamp, end, Some(observation), timing.stale_ms);
    if end - last.timestamp > timing.stale_ms {
        result.expired_gaps = result.expired_gaps.saturating_add(1);
    }
    [result.sit, result.lean, result.away, result.returned] = scores;
    Ok(result)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict { Matching, Different, Pending, Uncertain, Unavailable }

fn verdict(stage: usize, reading: Observation) -> Verdict {
    if reading.pending.is_some() { return Verdict::Pending; }
    if reading.overlap || reading.matched.is_none() { return Verdict::Uncertain; }
    let expected = match stage { 0 => Some(Pose::Sit), 1 => Some(Pose::Lean), 2 => Some(Pose::Away), _ => None };
    match stage {
        0..=2 if reading.stable == expected && reading.matched == expected => Verdict::Matching,
        3 if matches!(reading.phase, Phase::Occupied | Phase::ReturnConfirmed) =>
            Verdict::Matching,
        _ if reading.phase == Phase::Unobserved => Verdict::Unavailable,
        _ => Verdict::Different,
    }
}

fn account(scores: &mut [PhaseScore; 4], starts: [u64; 4], ends: [u64; 4],
           from: u64, to: u64, reading: Option<Observation>, stale_ms: u64) {
    let fresh_until = reading.map_or(from, |_| from.saturating_add(stale_ms));
    for i in 0..scores.len() {
        let start = starts[i].max(from);
        let end = ends[i].min(to);
        if end <= start { continue; }
        let known_end = fresh_until.min(end);
        let covered = known_end.saturating_sub(start);
        let stat = &mut scores[i];
        if let Some(reading) = reading {
            match verdict(i, reading) {
                Verdict::Matching => stat.matching_ms += covered,
                Verdict::Different => stat.different_ms += covered,
                Verdict::Pending => stat.pending_ms += covered,
                Verdict::Uncertain => stat.uncertain_ms += covered,
                Verdict::Unavailable => stat.unavailable_ms += covered,
            }
        }
        stat.unavailable_ms += end - start - covered;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIGNALS: [(u8, u8); 4] = [(31, 69), (13, 38), (3, 3), (83, 31)];

    fn row(timestamp: u64, sequence: u64, epoch: u64, pose: usize, offset: u8) -> ModelRow {
        let mut energies = [0; 18];
        energies[1] = SIGNALS[pose].0 + offset;
        energies[12] = SIGNALS[pose].1 + offset;
        ModelRow { timestamp, sequence, epoch, energies }
    }

    fn training() -> [Vec<ModelRow>; 4] {
        std::array::from_fn(|stage| (0..16).map(|n|
            row(8000 * stage as u64 + 400 * n, 16 * stage as u64 + n, 2, stage, (n % 3) as u8)).collect())
    }

    fn fixture() -> (Timing, Boundaries, Vec<ModelRow>) {
        let timing = Timing { away_ms: 900, return_ms: 100, posture_ms: 100,
            stale_ms: 350, return_indication_ms: 1500 };
        let bounds = Boundaries { marks_ms: [0, 3000, 6000, 7200, 11_000, 12_500, 16_000] };
        let rows = (0..16_000).step_by(200).enumerate().map(|(seq, at)| {
            let pose = match at { 0..=2999 => 0, 3000..=7199 => 1, 7200..=10999 => 2,
                11_000..=12_499 => 3, _ => 0 };
            row(at, seq as u64, 3, pose, 1)
        }).collect();
        (timing, bounds, rows)
    }

    #[test]
    fn independent_holdout_requires_all_postures_and_valid_transitions() {
        let original = training();
        let stages = original.each_ref().map(|v| v.as_slice());
        let model = CalibratedModel::fit(stages).unwrap().model;
        let (timing, bounds, rows) = fixture();
        let result = score(&model, timing, 3, stages, bounds, &rows).unwrap();
        assert!(result.continuous_match(), "{result:?}");
        assert_eq!(result.away_delay_ms, Some(1000));
        assert_eq!(result.return_delay_ms, Some(200));
        let mut wrong_posture = rows.clone();
        for r in wrong_posture.iter_mut().filter(|r| (3000..6000).contains(&r.timestamp)) {
            r.energies = row(0, 0, 0, 0, 1).energies;
        }
        let result = score(&model, timing, 3, stages, bounds, &wrong_posture).unwrap();
        assert!(!result.continuous_match() && result.lean.different_ms != 0);
        let mut loses_link = rows.clone();
        loses_link.retain(|r| !(8000..9000).contains(&r.timestamp));
        let result = score(&model, timing, 3, stages, bounds, &loses_link).unwrap();
        assert!(!result.continuous_match() && result.expired_gaps != 0);
        let mut duplicate = rows.clone();
        duplicate.insert(12, rows[12]);
        assert_eq!(score(&model, timing, 3, stages, bounds, &duplicate), Err(Failure::FrameOrder));
        duplicate[12].epoch = 2;
        assert_eq!(score(&model, timing, 3, stages, bounds, &duplicate), Err(Failure::WrongEpoch));
    }

    #[test]
    fn re_timestamped_training_waveform_cannot_substitute_for_an_independent_pose() {
        let original = training();
        let stages = original.each_ref().map(|v| v.as_slice());
        let model = CalibratedModel::fit(stages).unwrap().model;
        let (timing, bounds, mut rows) = fixture();
        for (replacement, prior) in rows.iter_mut().filter(|row| row.timestamp < 3000)
            .zip(&original[0]) { replacement.energies = prior.energies; }
        let replacement = original[0][15].energies;
        rows.insert(15, ModelRow { timestamp: 2950, sequence: 15, epoch: 3, energies: replacement });
        for (position, row) in rows.iter_mut().enumerate() { row.sequence = position as u64; }
        assert_eq!(score(&model, timing, 3, stages, bounds, &rows), Err(Failure::NotIndependent));
    }
}
