//! Read-only learned posture comparison. It cannot modify Draft, persist a
//! profile, accept a holdout, or dispatch any camera or display action.
use std::{collections::VecDeque, time::Instant};

use crate::{
    calibrated_model::{CalibratedModel, Evaluator, Fit, FitFailure, ModelRow, Observation, Pose, Timing},
    tuning_model::Draft,
};

const HISTORY: usize = 512;

#[derive(Default)]
pub struct PosturePreview {
    epoch: u64,
    sequence: u64,
    origin: Option<Instant>,
    sealed_epoch: Option<u64>,
    history: VecDeque<ModelRow>,
    draft: Option<CalibratedModel>,
    evaluator: Option<Evaluator>,
    timing: Option<Timing>,
    pub tolerance: [u8; 4],
    pub separated_pairs: u8,
    pub observation: Option<Observation>,
    pub note: Option<&'static str>,
}

impl PosturePreview {
    pub fn connected(&self) -> bool { self.origin.is_some() }
    pub fn active(&self) -> bool { self.draft.is_some() }
    pub fn offline(&self) -> bool { self.sealed_epoch.is_some() }
    pub fn epoch(&self) -> Option<u64> { self.connected().then_some(self.epoch).or(self.sealed_epoch) }

    pub fn clear_candidate(&mut self) {
        self.draft = None;
        self.evaluator = None;
        self.observation = None;
        self.timing = None;
        self.note = None;
    }

    pub fn gap(&mut self) {
        self.history.clear();
        self.observation = None;
        if let Some(evaluator) = &mut self.evaluator { evaluator.reset(self.epoch); }
    }

    pub fn interrupt(&mut self) {
        let bound = self.origin.take().is_some();
        let sealed = self.sealed_epoch.take().is_some();
        if bound || sealed {
            self.epoch = self.epoch.wrapping_add(1);
        }
        self.sequence = 0;
        self.history.clear();
        self.clear_candidate();
    }

    pub fn seal_offline(&mut self) {
        if self.origin.take().is_some() { self.sealed_epoch = Some(self.epoch); }
        self.history.clear();
        self.observation = None;
        self.evaluator = None;
        self.timing = None;
    }

    pub fn push(&mut self, received: Instant, energies: [u8; 18], draft: &Draft) -> Option<ModelRow> {
        if self.offline() { self.interrupt(); }
        let origin = *self.origin.get_or_insert(received);
        let timestamp = u64::try_from(received.checked_duration_since(origin)?.as_millis()).ok()?;
        if energies.iter().any(|energy| *energy > 100) ||
            self.history.back().is_some_and(|previous| timestamp < previous.timestamp) {
            self.interrupt();
            return None;
        }
        let sequence = self.sequence;
        // Overflow means there is no trustworthy continuous sequence left.
        let Some(next) = sequence.checked_add(1) else { self.interrupt(); return None; };
        self.sequence = next;
        let row = ModelRow { timestamp, sequence, epoch: self.epoch, energies };
        if self.history.len() == HISTORY { self.history.pop_front(); }
        self.history.push_back(row);
        if self.active() {
            let timing = timing(draft);
            if self.timing != Some(timing) {
                self.rebuild(timing);
            } else if let Some(evaluator) = &mut self.evaluator {
                self.observation = evaluator.observe(row);
            }
        }
        Some(row)
    }

    pub fn activate(&mut self, fit: Result<Fit, FitFailure>, profile: &Draft) {
        self.clear_candidate();
        match fit {
            Ok(fit) if self.epoch().is_some() => {
                self.draft = Some(fit.model);
                self.tolerance = [5; 4];
                self.separated_pairs = fit.separated_pairs;
                self.rebuild(timing(profile));
            }
            Ok(_) => self.note = Some("Connect the same continuous radar preview before fitting these captures."),
            Err(error) => self.note = Some(match error {
                FitFailure::Support => "Each capture needs enough fresh radar reports across its whole interval. Retry the incomplete capture.",
                FitFailure::FrameOrder | FitFailure::WindowsOverlap =>
                    "Capture timing overlapped or was interrupted. Repeat the posture captures.",
                FitFailure::SourceChanged =>
                    "The radar stream changed during capture. Repeat all four captures on one connected preview.",
                FitFailure::InvalidEnergy =>
                    "The radar sent invalid gate energy. Check the connection before capturing again.",
                FitFailure::NoSignal =>
                    "The four captures do not separate on any measured gate. Change your setup or repeat the captures.",
                FitFailure::Internal => "The native posture fit could not be completed.",
            }),
        }
    }

    pub fn adjust(&mut self, pose: Pose, tolerance: u8, draft: &Draft) {
        let Some(model) = self.draft.as_ref().and_then(|model| model.with_tolerance(pose, tolerance)) else {
            return;
        };
        self.draft = Some(model);
        self.tolerance[pose.index()] = tolerance;
        self.rebuild(timing(draft));
    }

    pub fn freeze(&self, setup: &crate::calibration::Setup, draft: &Draft)
        -> Option<crate::posture_holdout::FrozenPosture>
    {
        if !self.connected() || self.offline() { return None; }
        crate::posture_holdout::FrozenPosture::new(self.draft.clone()?, timing(draft), self.epoch,
            setup.model_windows())
    }

    pub fn refresh_timing(&mut self, draft: &Draft) {
        let timing = timing(draft);
        if self.active() && self.timing != Some(timing) { self.rebuild(timing); }
    }

    pub fn view(&self, now: Instant, draft: &Draft) -> Option<Observation> {
        let elapsed = now.checked_duration_since(self.origin?)?;
        let ms = u64::try_from(elapsed.as_millis()).ok()?;
        let age = ms.saturating_sub(self.history.back()?.timestamp);
        let reading = self.observation?;
        if age >= draft.stale { return None; }
        // Repaints only project a countdown from the last actual frame. Never
        // advance the evaluator beyond potentially queued transport evidence.
        Some(Observation { remaining_ms: reading.remaining_ms.saturating_sub(age), ..reading })
    }

    fn rebuild(&mut self, timing: Timing) {
        self.timing = Some(timing);
        self.evaluator = self.draft.as_ref().and_then(|draft| Evaluator::new(draft, self.epoch, timing));
        self.observation = None;
        if let Some(evaluator) = &mut self.evaluator {
            for row in &self.history {
                self.observation = evaluator.observe(*row);
            }
        } else if self.active() {
            self.note = Some("Cannot preview this model with the selected timing.");
        }
    }
}

pub(super) fn timing(draft: &Draft) -> Timing {
    Timing { away_ms: draft.absence, return_ms: draft.return_delay, posture_ms: 250,
        stale_ms: draft.stale, return_indication_ms: 1500 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calibrated_model::{Phase, Transition};
    use std::time::Duration;

    fn energy(pose: usize) -> [u8; 18] {
        let mut gates = [0; 18];
        gates[1] = [31, 13, 3, 83][pose];
        gates[12] = [69, 38, 3, 31][pose];
        gates
    }

    #[test]
    fn posture_preview_fits_new_frames_and_never_approves_a_profile() {
        let mut view = PosturePreview::default();
        let mut draft = Draft::load("");
        draft.absence = 1000;
        draft.return_delay = 80;
        draft.stale = 500;
        let now = Instant::now();
        let capture: [Vec<ModelRow>; 4] = std::array::from_fn(|pose|
            (0..16).map(|n| view.push(now + Duration::from_millis((8000 * pose + 400 * n) as u64),
                energy(pose), &draft).unwrap()).collect());
        let fit = CalibratedModel::fit(capture.each_ref().map(|rows| rows.as_slice()));
        view.activate(fit, &draft);
        assert!(view.active() && view.separated_pairs == 63);
        // Old training frames end with a gap. Feed an independent live sequence.
        for (time, pose) in [(31_000, 0), (31_300, 0), (31_500, 2), (31_900, 2),
            (32_300, 2), (32_500, 2), (32_700, 3), (32_800, 3)] {
            view.push(now + Duration::from_millis(time), energy(pose), &draft).unwrap();
        }
        let last = view.observation.unwrap();
        assert_eq!(last.phase, Phase::ReturnConfirmed);
        assert_eq!(last.transition, Transition::ConfirmReturn);
        assert!(view.view(now + Duration::from_millis(33_301), &draft).is_none());
        view.interrupt();
        assert!(!view.active());
        assert_eq!(draft, {
            let mut expected = Draft::load("");
            expected.absence = 1000;
            expected.return_delay = 80;
            expected.stale = 500;
            expected
        });
    }
}

