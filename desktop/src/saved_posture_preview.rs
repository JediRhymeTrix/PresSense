//! Compare an approved snapshot without dispatching anything. The last wizard
//! validation and a fresh, matching live preview are evidence of the route in
//! use, not hardware identity attestation or monitoring activation.
use std::time::{Duration, Instant};

use crate::{
    calibrated_model::{CalibratedModel, Evaluator, ModelRow, Observation, Timing},
    tuning_model::Draft,
    validation::Source,
};

const KEYS: [&str; 10] = [
    "calibration_v1_header", "calibration_v1_sit", "calibration_v1_lean",
    "calibration_v1_away", "calibration_v1_return", "calibration_v1_approval",
    "calibration_v1_port", "calibration_v1_board", "calibration_v1_firmware", "calibration_v1_timing",
];
const INVALID: &str = "The saved learned settings are incomplete or invalid. Remove the model in Tune, or verify a new draft.";
const TIMING: &str = "The saved timing no longer matches the learned model. Remove the model in Tune, or verify a new draft.";

struct SavedModel {
    model: CalibratedModel,
    source: Source,
    timing: Timing,
}

fn assignments(profile: &str) -> impl Iterator<Item = (&str, &str)> {
    profile.lines().filter_map(|line| {
        let active = line.split_once('#').map_or(line, |(active, _)| active);
        let (name, value) = active.split_once('=')?;
        Some((name.trim(), value.trim()))
    })
}

impl SavedModel {
    fn decode(profile: &str) -> Result<Self, &'static str> {
        let mut fields = [None; KEYS.len()];
        for (name, value) in assignments(profile) {
            if let Some(index) = KEYS.iter().position(|key| *key == name) {
                if fields[index].replace(value).is_some() { return Err(INVALID); }
            }
        }
        let [Some(header), Some(sit), Some(lean), Some(away), Some(returning), Some("guided-holdout-v1"),
            Some(port), Some(board), Some(firmware), Some(pin)] = fields else { return Err(INVALID); };
        let metadata = |text: &str| !text.is_empty() && text.len() <= 64 &&
            text.bytes().all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c));
        if port.is_empty() || port == "auto" || port.len() > 128 ||
            !port.bytes().all(|c| c.is_ascii_graphic() && c != b'#' && c != b'=') ||
            !metadata(board) || !metadata(firmware)
        {
            return Err(INVALID);
        }
        let parts = [header, sit, lean, away, returning];
        if parts.iter().any(|segment| !segment.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))) {
            return Err(INVALID);
        }
        let model = CalibratedModel::from_profile_fields(parts).ok_or(INVALID)?;
        let draft = Draft::load(profile);
        let timing = crate::posture_preview::timing(&draft);
        for (key, value) in [("absence_ms", timing.away_ms), ("return_ms", timing.return_ms), ("stale_ms", timing.stale_ms)] {
            let mut values = assignments(profile).filter(|(name, _)| *name == key).map(|(_, value)| value);
            if let Some(explicit) = values.next() {
                if explicit.is_empty() || !explicit.bytes().all(|c| c.is_ascii_digit())
                    || explicit.parse::<u64>().ok() != Some(value) || values.next().is_some()
                {
                    return Err(TIMING);
                }
            }
        }
        if pin != format!("{},{},{}", timing.away_ms, timing.return_ms, timing.stale_ms) {
            return Err(TIMING);
        }
        Ok(Self { model, source: Source { port: port.into(), verified: Some((board.into(), firmware.into())) }, timing })
    }

    fn route(&self, current: &Source, launch: Option<&str>) -> Result<(), &'static str> {
        let Some(launch) = launch else { return Err("Connect the real radar preview to compare this saved model."); };
        if current.port != self.source.port || launch != self.source.port {
            return Err("This learned model belongs to a different selected radar bridge.");
        }
        if current.verified.is_none() {
            return Err("Validate the selected bridge in Devices before comparing the saved model.");
        }
        if &self.source != current {
            return Err("The board or firmware differs from the saved validation. Capture and verify a new learned draft.");
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct SavedPreview {
    approved: Option<Result<SavedModel, &'static str>>,
    epoch: Option<u64>,
    evaluator: Option<Evaluator>,
    latest: Option<(Instant, Observation)>,
}

#[derive(Clone, Copy)]
pub enum SavedReadout {
    Absent,
    Unavailable(&'static str),
    Preview(Observation),
}

impl SavedPreview {
    pub fn load(&mut self, profile: &str) {
        self.clear();
        self.approved = crate::posture_holdout::has_saved_fields(profile).then(|| SavedModel::decode(profile));
    }

    pub fn clear(&mut self) {
        self.epoch = None;
        self.evaluator = None;
        self.latest = None;
    }

    pub fn accepts_route(&self, current: &Source, launch: &str) -> bool {
        self.approved.as_ref().is_some_and(|saved| saved.as_ref().is_ok_and(|model|
            model.route(current, Some(launch)).is_ok()))
    }

    pub fn observe(&mut self, row: ModelRow, at: Instant, current: &Source, launch: &str) {
        let Some(Ok(model)) = &self.approved else { return; };
        if model.route(current, Some(launch)).is_err() {
            self.clear();
            return;
        }
        if self.epoch != Some(row.epoch) {
            self.epoch = Some(row.epoch);
            self.latest = None;
            self.evaluator = Evaluator::new(&model.model, row.epoch, model.timing);
        }
        if let Some(engine) = &mut self.evaluator {
            self.latest = engine.observe(row).map(|reading| (at, reading));
        }
    }

    pub fn timeout(&self) -> Option<Duration> {
        self.approved.as_ref()?.as_ref().ok().map(|model| Duration::from_millis(model.timing.stale_ms))
    }

    pub fn view(&self, now: Instant, current: &Source, launch: Option<&str>,
                tracking_fresh: bool, practice: bool, same_snapshot: bool) -> SavedReadout
    {
        let Some(saved) = &self.approved else { return SavedReadout::Absent; };
        if practice { return SavedReadout::Unavailable("Practice and recorded replay cannot verify the source of a saved learned model."); }
        if !same_snapshot { return SavedReadout::Unavailable("Saved settings changed. Reload Tune to read the current learned model."); }
        let model = match saved {
            Ok(model) => model,
            Err(reason) => return SavedReadout::Unavailable(reason),
        };
        if let Err(reason) = model.route(current, launch) { return SavedReadout::Unavailable(reason); }
        if !tracking_fresh { return SavedReadout::Unavailable("Waiting for a fresh report from the matching live radar preview."); }
        let Some((at, reading)) = self.latest else {
            return SavedReadout::Unavailable("Waiting for a fresh report from the matching live radar preview.");
        };
        let Some(age) = now.checked_duration_since(at).and_then(|age| u64::try_from(age.as_millis()).ok()) else {
            return SavedReadout::Unavailable("Waiting for a fresh report from the matching live radar preview.");
        };
        if age >= model.timing.stale_ms { return SavedReadout::Unavailable("The saved learned preview expired. Wait for a new radar report."); }
        SavedReadout::Preview(Observation { remaining_ms: reading.remaining_ms.saturating_sub(age), ..reading })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_decoder_requires_all_segments_approval_identity_and_timing() {
        let (frozen, _, draft) = crate::posture_holdout::tests::learned_profile_fixture();
        let source = Source { port: "COM9".into(), verified: Some(("esp32s3".into(), "0.2.0-alpha.13".into())) };
        let profile = frozen.write_profile("", &draft, None, &source).unwrap();
        assert!(SavedModel::decode(&profile).is_ok());
        assert!(matches!(SavedModel::decode(&profile.replace("absence_ms=1000", "absence_ms=1001")), Err(TIMING)));
        assert!(matches!(SavedModel::decode(&profile.replace("calibration_v1_port=COM9", "calibration_v1_port=auto")), Err(INVALID)));
        assert!(matches!(SavedModel::decode(&format!("{profile}calibration_v1_port=COM9\n")), Err(INVALID)));
        assert!(matches!(SavedModel::decode(&profile.replace("calibration_v1_away", "ignored")), Err(INVALID)));
        assert!(matches!(SavedModel::decode(&profile.replace("guided-holdout-v1", "practice")), Err(INVALID)));
    }
}
