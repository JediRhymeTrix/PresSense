//! Non-actuating evaluation of an independently acquired and already decoded
//! holdout. This scorer does not accept files, certify provenance, or apply settings.
use crate::calibrated_model::{decode_report, CalibratedModel, Evaluator, ModelRow, Observation, Phase, Pose, Timing, Transition};

const MAX_ROWS: usize = 50_000;
const MAX_CAPTURE_BYTES: usize = 8_000_000;
const PROFILE_KEYS: [&str; 10] = [
    "calibration_v1_header", "calibration_v1_sit", "calibration_v1_lean",
    "calibration_v1_away", "calibration_v1_return", "calibration_v1_approval",
    "calibration_v1_port", "calibration_v1_board", "calibration_v1_firmware", "calibration_v1_timing",
];

fn assignment(line: &str) -> Option<(&str, &str)> {
    let active = line.split_once('#').map_or(line, |(assignment, _)| assignment);
    let (key, value) = active.split_once('=')?;
    Some((key.trim(), value.trim()))
}

fn managed_setting(line: &str) -> bool {
    assignment(line).is_some_and(|(key, _)| PROFILE_KEYS.contains(&key))
}

pub fn has_saved_fields(profile: &str) -> bool { profile.lines().any(managed_setting) }

const RADAR_FIELDS: [(&str, &str); 6] = [
    ("absence_ms", "Absence delay"), ("return_ms", "Return debounce"),
    ("stale_ms", "Report timeout"), ("hysteresis", "Hold sensitivity"),
    ("motion", "Motion gate thresholds"), ("still", "Still gate thresholds"),
];

fn semantic_values<'a>(profile: &'a str, key: &str) -> Vec<Result<Vec<u64>, &'a str>> {
    fn canonical(value: &str) -> Result<Vec<u64>, &str> {
        value.split(',').map(|part| {
            let part = part.trim();
            if part.is_empty() || !part.bytes().all(|c| c.is_ascii_digit()) {
                return Err(value);
            }
            part.parse::<u64>().map_err(|_| value)
        }).collect()
    }
    let mut values: Vec<_> = profile.lines().filter_map(assignment)
        .filter(|(name, _)| *name == key)
        .map(|(_, value)| canonical(value)).collect();
    if values.is_empty() {
        if let Some((_, default)) = crate::native::DEFAULT_PROFILE.lines().filter_map(assignment)
            .find(|(name, _)| *name == key) {
            values.push(canonical(default));
        }
    }
    values
}


pub fn has_pending_radar_changes(saved: &str, pending: &str) -> bool {
    RADAR_FIELDS.iter().any(|(key, _)| semantic_values(saved, key) != semantic_values(pending, key))
}

/// Rebase only the fields protected by a learned profile. Do not advance any
/// unrelated unsaved Settings value along with this deliberately scoped save.
pub fn rebase_bound_radar(committed: &str, pending: &str) -> String {
    let change = |key: &str| RADAR_FIELDS.iter().any(|(bound, _)| *bound == key)
        && semantic_values(committed, key) != semantic_values(pending, key);
    let newline = if pending.contains("\r\n") { "\r\n" } else { "\n" };
    let mut rebased = String::with_capacity(pending.len() + 200);
    for line in pending.split_inclusive('\n') {
        if !assignment(line).is_some_and(|(key, _)| change(key)) { rebased.push_str(line); }
    }
    for line in committed.lines().filter(|line| assignment(line).is_some_and(|(key, _)| change(key))) {
        if !rebased.is_empty() && !rebased.ends_with('\n') { rebased.push_str(newline); }
        rebased.push_str(line);
        rebased.push_str(newline);
    }
    rebased
}

// The normal Settings/tray/first-save lanes may preserve existing calibration
// but never create, update or remove its authorization. Those are only the
// independently verified Apply and explicit Remove actions.
pub fn protect_ordinary_save(saved: Option<&str>, proposed: &str) -> Result<(), String> {
    fn calibration_fields(profile: &str) -> Vec<(&str, &str)> {
        let mut fields: Vec<_> = profile.lines().filter_map(assignment)
            .filter(|(key, _)| PROFILE_KEYS.contains(key)).collect();
        fields.sort_unstable();
        fields
    }

    let saved = saved.unwrap_or_default();
    let prior = calibration_fields(saved);
    let next = calibration_fields(proposed);
    if prior != next {
        return Err("Learned model settings cannot be changed in Settings or from the tray. Use Apply learned draft or Remove saved learned model in Tune. Nothing was saved.".into());
    }
    if prior.is_empty() { return Ok(()); }
    let changed: Vec<_> = RADAR_FIELDS.iter().filter_map(|(key, label)|
        (semantic_values(saved, key) != semantic_values(proposed, key)).then_some(*label)
    ).collect();
    if changed.is_empty() { return Ok(()); }
    Err(format!("A learned model is saved. Remove it in Tune before changing: {}. To keep the model, restore those values so other changes can save automatically. Nothing was saved.", changed.join(", ")))
}

// Learned approval is not approval of the legacy threshold-bank draft.
pub fn write_shared_timing(draft: &crate::tuning_model::Draft, profile: &str,
                           baseline: Option<&crate::tuning_model::Draft>) -> String {
    use crate::tuning_model::Draft;
    let prior = baseline.cloned().unwrap_or_else(|| Draft::load(profile));
    let shared = Draft { absence: draft.absence, return_delay: draft.return_delay,
                         stale: draft.stale, ..prior.clone() };
    shared.write_into(profile, Some(&prior))
}

pub fn without_saved_fields(profile: &str) -> String {
    let mut result = String::with_capacity(profile.len());
    for line in profile.split_inclusive('\n') {
        if !managed_setting(line) {
            result.push_str(line);
        } else if let Some((_, comment)) = line.split_once('#') {
            result.push('#');
            result.push_str(comment);
        }
    }
    result
}

const MARKS: [&str; 6] = ["sit", "lean", "depart", "away", "approach", "return"];
const MAX_DURATION: u64 = 30 * 60 * 1000;
const MIN_SCORABLE_MS: u64 = 1000;
const MIN_SCORABLE_REPORTS: u32 = 3;
const MIN_FINAL_MATCH_MS: u64 = 1000;
const MIN_TAIL_SPAN_MS: u64 = 500;
const REQUIRED_COVERAGE_PERCENT: u64 = 80;

/// Immutable in-memory review input; it never stores a file path or last-frame
/// snapshot. The recorder/Validation owner separately holds the live source,
/// exact legacy timing draft and successful terminal status.
pub struct FrozenPosture {
    model: CalibratedModel,
    timing: Timing,
    fit_epoch: u64,
    training: [Vec<ModelRow>; 4],
}

impl FrozenPosture {
    pub fn new(model: CalibratedModel, timing: Timing, fit_epoch: u64,
               training: [&[ModelRow]; 4]) -> Option<Self> {
        // Fit establishes source consistency and support. The returned model
        // may be deliberately adjusted; preserve the exact bytes with the
        // original training evidence rather than silently refit them here.
        CalibratedModel::fit(training).ok()?;
        if training.iter().flat_map(|stage| stage.iter()).any(|row| row.epoch != fit_epoch) { return None; }
        Some(Self { model, timing, fit_epoch, training: training.map(<[ModelRow]>::to_vec) })
    }

    pub(super) fn write_profile(&self, profile: &str, draft: &crate::tuning_model::Draft,
        baseline: Option<&crate::tuning_model::Draft>, source: &crate::validation::Source) -> Result<String, String>
    {
        if self.timing != crate::posture_preview::timing(draft) {
            return Err("The timing changed since the learned draft was frozen. Verify it again.".into());
        }
        let metadata = |text: &str| !text.is_empty() && text.len() <= 64 &&
            text.bytes().all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c));
        let (board, version) = source.verified.as_ref().ok_or("Verify the selected bridge first.")?;
        if !source.concrete() || source.port.len() > 128 ||
            !source.port.bytes().all(|c| c.is_ascii_graphic() && c != b'#' && c != b'=') ||
            !metadata(board) || !metadata(version)
        {
            return Err("The validated bridge identity cannot be stored in this profile.".into());
        }
        let mut fields = self.model.profile_fields().to_vec();
        fields.extend([
            ("calibration_v1_approval", "guided-holdout-v1".into()),
            ("calibration_v1_port", source.port.clone()),
            ("calibration_v1_board", board.clone()),
            ("calibration_v1_firmware", version.clone()),
            ("calibration_v1_timing", format!("{},{},{}", draft.absence, draft.return_delay, draft.stale)),
        ]);
        let original = write_shared_timing(draft, profile, baseline);
        let newline = if original.contains("\r\n") { "\r\n" } else { "\n" };
        let mut result = without_saved_fields(&original);
        if !result.is_empty() && !result.ends_with('\n') { result.push_str(newline); }
        for (key, value) in fields {
            result.push_str(key);
            result.push('=');
            result.push_str(&value);
            result.push_str(newline);
        }
        Ok(result)
    }

    pub fn review(&self, recording: &str) -> Result<Score, Failure> {
        // Distinct acquisition identity supplied by the owned native recorder.
        // This counter alone is not a physical-device attestation.
        let capture_epoch = self.fit_epoch.checked_add(1).ok_or(Failure::WrongEpoch)?;
        let (bounds, rows) = decode_native_capture(recording, capture_epoch)?;
        score(&self.model, self.timing, capture_epoch, self.training.each_ref().map(Vec::as_slice),
              bounds, &rows)
    }
}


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
    pub final_matching_ms: u64,
    pub tail_matching_reports: u32,
    pub tail_evidence_span_ms: u64,
    pub final_report_age_ms: Option<u64>,
}

impl PhaseScore {
    fn adequate(self, freshness_ms: u64) -> bool {
        self.duration_ms >= MIN_SCORABLE_MS && self.matching_reports >= MIN_SCORABLE_REPORTS &&
            self.different_ms == 0 && self.final_matching_ms >= MIN_FINAL_MATCH_MS &&
            self.tail_matching_reports >= MIN_SCORABLE_REPORTS && self.tail_evidence_span_ms >= MIN_TAIL_SPAN_MS &&
            self.final_report_age_ms.is_some_and(|age| age <= freshness_ms) &&
            self.matching_ms.saturating_mul(100) >= REQUIRED_COVERAGE_PERCENT.saturating_mul(self.duration_ms)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Timing, Labels, MovementWindow, NotEnoughData, WrongEpoch, FrameOrder, InvalidEnergy, Model, NotIndependent,
    RecorderEnvelope, BrokenLink, InvalidWireFrame,
}

impl Failure {
    pub fn description(&self) -> &'static str {
        match self {
            Self::Timing => "The scored steady phases are too short for the frozen timing.",
            Self::Labels => "The recording is missing an ordered posture label.",
            Self::MovementWindow => "An approach or departure cue did not complete in its six-second window.",
            Self::NotEnoughData => "The new recording has too few valid reports or exceeded its report limit.",
            Self::WrongEpoch | Self::BrokenLink => "The radar connection changed. Repeat one uninterrupted holdout.",
            Self::FrameOrder => "The new recording has duplicate or inconsistent report timing.",
            Self::InvalidEnergy | Self::InvalidWireFrame => "The recorder returned invalid engineering report data.",
            Self::Model => "The frozen learned model or its timing is invalid.",
            Self::NotIndependent => "The phase data matches a training capture. Use a genuinely separate recording.",
            Self::RecorderEnvelope => "The native recorder did not finish with a valid holdout marker.",
        }
    }
}

fn milliseconds(decimal: &str) -> Result<u64, Failure> {
    if decimal.is_empty() || !decimal.bytes().all(|b| b.is_ascii_digit()) { return Err(Failure::FrameOrder); }
    decimal.parse::<u64>().ok().filter(|t| *t <= MAX_DURATION).ok_or(Failure::FrameOrder)
}

/// Decode native `record` bytes, without touching files or trusting file
/// provenance. The recording owner must supply genuine local capture metadata
/// separately; formatting invariants alone cannot authorize Apply.
pub fn decode_native_capture(recording: &str, epoch: u64) -> Result<(Boundaries, Vec<ModelRow>), Failure> {
    if recording.len() > MAX_CAPTURE_BYTES { return Err(Failure::RecorderEnvelope); }
    let mut lines = recording.lines().peekable();
    if lines.next() != Some("# PresSense continuous holdout 1") ||
        lines.next() != Some("0 disconnect") { return Err(Failure::RecorderEnvelope); }
    let mut labels = [0u64; 7];
    let mut label_count = 0;
    let mut rows = Vec::new();
    let mut connected = false;
    let mut ticker = None;
    let mut last_time = 0;
    while let Some(line) = lines.next() {
        if let Some(value) = line.strip_prefix("# end ") {
            let end = milliseconds(value)?;
            if lines.peek().is_some() || label_count != MARKS.len() || ticker != Some(end) ||
                !connected || labels[0] != 0 || end <= labels[5] {
                return Err(Failure::RecorderEnvelope);
            }
            labels[6] = end;
            // A complete frame at exactly the terminal tick is legal in a
            // serial batch. The gate scores half-open windows, never the end.
            while rows.last().is_some_and(|row: &ModelRow| row.timestamp == end) { rows.pop(); }
            return Ok((Boundaries { marks_ms: labels }, rows));
        }
        if ticker.is_some() { return Err(Failure::RecorderEnvelope); }
        if let Some(label) = line.strip_prefix("# label ") {
            let (time, name) = label.split_once(' ').ok_or(Failure::Labels)?;
            let at = milliseconds(time)?;
            if MARKS.get(label_count).copied() != Some(name) ||
                (label_count > 0 && at <= labels[label_count - 1]) {
                return Err(Failure::Labels);
            }
            labels[label_count] = at;
            label_count += 1;
            continue;
        }
        if line.starts_with('#') { return Err(Failure::RecorderEnvelope); }
        let (timestamp, event) = line.split_once(' ').ok_or(Failure::RecorderEnvelope)?;
        let at = milliseconds(timestamp)?;
        if at < last_time { return Err(Failure::FrameOrder); }
        last_time = at;
        match event {
            "connect" if !connected => connected = true,
            "connect" | "disconnect" => return Err(Failure::BrokenLink),
            "tick" if connected => ticker = Some(at),
            encoded if connected => {
                let mut bytes = [0u8; 45];
                if rows.len() == MAX_ROWS || !matches!(encoded.len(), 86 | 90) {
                    return Err(Failure::InvalidWireFrame);
                }
                let wire = &mut bytes[..encoded.len() / 2];
                hex::decode_to_slice(encoded, &mut *wire).map_err(|_| Failure::InvalidWireFrame)?;
                let energies = decode_report(wire).ok_or(Failure::InvalidWireFrame)?;
                rows.push(ModelRow { timestamp: at, sequence: rows.len() as u64, epoch, energies });
            }
            _ => return Err(Failure::BrokenLink),
        }
    }
    Err(Failure::RecorderEnvelope)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReturnBasis { LearnedBand, OccupiedFallback }

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Score {
    pub sit: PhaseScore,
    pub lean: PhaseScore,
    pub away: PhaseScore,
    pub returned: PhaseScore,
    pub away_delay_ms: Option<u64>,
    pub return_delay_ms: Option<u64>,
    pub return_band_reports: u32,
    pub return_basis: Option<ReturnBasis>,
    pub away_during_departure: bool,
    pub return_during_approach: bool,
    pub late_away: bool,
    pub late_return: bool,
    pub unexpected_transitions: u32,
    pub expired_gaps: u32,
    terminal_freshness_ms: u64,
}

impl Score {
    /// Numerical gate only. Approval still requires independently captured live
    /// data from the exact same selected bridge, at a later capture, explicitly
    /// accepted by the operator for the exact frozen draft and timing.
    pub fn continuous_match(&self) -> bool {
        self.sit.adequate(self.terminal_freshness_ms) && self.lean.adequate(self.terminal_freshness_ms) &&
            self.away.adequate(self.terminal_freshness_ms) && self.returned.adequate(self.terminal_freshness_ms) && self.return_basis == Some(ReturnBasis::LearnedBand) &&
            self.away_delay_ms.is_some() && self.return_delay_ms.is_some() &&
            !self.late_away && !self.late_return &&
            self.unexpected_transitions == 0 && self.expired_gaps == 0
    }
}

/// Labels and rows come from the same independent live recording, with its
/// genuine completion marker, link continuity and source binding established
/// by the acquisition owner. Recordings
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
    if !(5500..=7500).contains(&(away - depart)) || !(5500..=7500).contains(&(returned - approach)) {
        return Err(Failure::MovementWindow);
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
    let mut result = Score { terminal_freshness_ms: boundary, ..Score::default() };
    let mut previous: Option<(&ModelRow, Observation)> = None;
    let mut matching_timestamp = [None; 4];
    let mut first_tail = [None; 4];
    let mut return_band_start = None;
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
                return_band_start = None;
            }
        } else {
            account(&mut scores, starts, ends, sit, row.timestamp, None, timing.stale_ms);
        }

        let reading = classifier.observe(*row).ok_or(Failure::Model)?;
        let during_return = (approach..end).contains(&row.timestamp);
        if during_return && reading.matched == Some(Pose::Return) {
            if return_band_start.is_none() { return_band_start = Some(row.timestamp); }
            result.return_band_reports = result.return_band_reports.saturating_add(1);
        } else {
            return_band_start = None;
        }
        match reading.transition {
            // Departure and approach are operator-labelled but not scored
            // as posture truth. An action may begin in their own move window;
            // it must reach the corresponding steady phase and remain stable.
            Transition::EnterAway if (depart..approach).contains(&row.timestamp) && result.away_delay_ms.is_none() => {
                let delay = row.timestamp.saturating_sub(away);
                result.away_delay_ms = Some(delay);
                result.away_during_departure = row.timestamp < away;
                result.late_away = delay > timing.away_ms + boundary;
            }
            Transition::ConfirmReturn if during_return &&
                result.away_delay_ms.is_some() && result.return_delay_ms.is_none() => {
                result.return_delay_ms = Some(row.timestamp - approach);
                result.return_during_approach = row.timestamp < returned;
                // Measure the acceptability of a late wake from the operator's
                // settled Return mark, not the start of their walk from Away.
                result.late_return = row.timestamp.saturating_sub(returned) > timing.return_ms + boundary;
                result.return_basis = Some(if return_band_start.is_some_and(|start|
                    start < row.timestamp && row.timestamp - start >= timing.return_ms)
                { ReturnBasis::LearnedBand } else { ReturnBasis::OccupiedFallback });
            }
            Transition::None => (),
            _ => result.unexpected_transitions = result.unexpected_transitions.saturating_add(1),
        }
        for i in 0..scores.len() {
            if (starts[i]..ends[i]).contains(&row.timestamp) && verdict(i, reading) == Verdict::Matching &&
                matching_timestamp[i] != Some(row.timestamp) {
                matching_timestamp[i] = Some(row.timestamp);
                scores[i].matching_reports = scores[i].matching_reports.saturating_add(1);
                if ends[i].saturating_sub(MIN_FINAL_MATCH_MS) <= row.timestamp {
                    scores[i].tail_matching_reports = scores[i].tail_matching_reports.saturating_add(1);
                    let earliest = *first_tail[i].get_or_insert(row.timestamp);
                    scores[i].tail_evidence_span_ms = row.timestamp - earliest;
                    scores[i].final_report_age_ms = Some(ends[i] - row.timestamp);
                }
            }
        }
        previous = Some((row, reading));
    }
    let (last, observation) = previous.ok_or(Failure::NotEnoughData)?;
    account(&mut scores, starts, ends, last.timestamp, end, Some(observation), timing.stale_ms);
    // A half-open interval can end exactly at expiry. This does not
    // certify terminal hardware health; that belongs to the recorder.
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
                Verdict::Matching => {
                    stat.matching_ms += covered;
                    stat.final_matching_ms += covered;
                }
                Verdict::Different => stat.different_ms += covered,
                Verdict::Pending => stat.pending_ms += covered,
                Verdict::Uncertain => stat.uncertain_ms += covered,
                Verdict::Unavailable => stat.unavailable_ms += covered,
            }
        }
        if covered < end - start || reading.is_none_or(|v| verdict(i, v) != Verdict::Matching) {
            stat.final_matching_ms = 0;
        }
        stat.unavailable_ms += end - start - covered;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn ordinary_calibration_guard_compares_meaningful_changes_and_all_owned_fields() {
        let saved = "calibration_v1_approval=guided-holdout-v1 # comment\nmotion=0,45,40,45,0,0,0,0,0\n";
        let equivalent = " calibration_v1_approval = guided-holdout-v1 # updated comment\n motion = 0, 045,40,45,0,0,0,0,0\nabsence_ms=60000\ncamera_master=true\n";
        assert!(protect_ordinary_save(Some(saved), equivalent).is_ok());
        assert!(protect_ordinary_save(Some(saved), &equivalent.replace("60000", "60010"))
            .unwrap_err().contains("Absence delay"));
        assert!(protect_ordinary_save(Some(saved), &equivalent.replace("045", "44"))
            .unwrap_err().contains("Motion gate thresholds"));
        assert!(protect_ordinary_save(None, saved).is_err(), "generic save may not add learned metadata");
        assert!(protect_ordinary_save(Some(saved), "camera_master=true").is_err(), "generic save may not remove it");
        assert!(protect_ordinary_save(Some(saved), &format!("{saved}calibration_v1_return=duplicate\n")).is_err());
        assert!(protect_ordinary_save(Some(saved), &saved.replace("guided-holdout-v1", "not-approved")).is_err());
        assert!(protect_ordinary_save(Some("motion=0,45,40,45,0,0,0,0,0"), "absence_ms=1700").is_ok());
    }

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
        let bounds = Boundaries { marks_ms: [0, 3000, 6000, 12_000, 15_800, 21_800, 25_300] };
        let rows = (0..25_300).step_by(200).enumerate().map(|(seq, at)| {
            let pose = match at { 0..=2999 => 0, 3000..=11999 => 1, 12_000..=15_799 => 2,
                15_800..=21_799 => 3, _ => 0 };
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
        loses_link.retain(|r| !(13_000..14_000).contains(&r.timestamp));
        let result = score(&model, timing, 3, stages, bounds, &loses_link).unwrap();
        assert!(!result.continuous_match() && result.expired_gaps != 0);
        let mut batched = rows.clone();
        batched.insert(7, rows[7]);
        for (position, sample) in batched.iter_mut().enumerate() { sample.sequence = position as u64; }
        let original = score(&model, timing, 3, stages, bounds, &rows).unwrap();
        let repeated_time = score(&model, timing, 3, stages, bounds, &batched).unwrap();
        assert_eq!(repeated_time.sit.matching_reports, original.sit.matching_reports);
        assert_eq!(repeated_time.sit.matching_ms, original.sit.matching_ms);
        let mut duplicate = rows.clone();
        duplicate.insert(12, rows[12]);
        assert_eq!(score(&model, timing, 3, stages, bounds, &duplicate), Err(Failure::FrameOrder));
        duplicate[12].epoch = 2;
        assert_eq!(score(&model, timing, 3, stages, bounds, &duplicate), Err(Failure::WrongEpoch));
    }

    #[test]
    fn plausible_but_delayed_or_unstable_variants_do_not_pass() {
        let original = training();
        let stages = original.each_ref().map(|v| v.as_slice());
        let model = CalibratedModel::fit(stages).unwrap().model;
        let (timing, bounds, rows) = fixture();
        let mut late = rows.clone();
        for r in late.iter_mut().filter(|r| (12_000..12_400).contains(&r.timestamp)) {
            r.energies = row(0, 0, 0, 1, 1).energies;
        }
        let delayed = score(&model, timing, 3, stages, bounds, &late).unwrap();
        assert!(delayed.late_away && !delayed.continuous_match());

        let mut late = rows.clone();
        for r in late.iter_mut().filter(|r| (15_800..22_300).contains(&r.timestamp)) {
            r.energies = row(0, 0, 0, 2, 1).energies;
        }
        for r in late.iter_mut().filter(|r| (22_300..22_900).contains(&r.timestamp)) {
            r.energies = row(0, 0, 0, 3, 1).energies;
        }
        let delayed = score(&model, timing, 3, stages, bounds, &late).unwrap();
        assert!(delayed.late_return && !delayed.continuous_match());

        let mut late = rows.clone();
        late.iter_mut().find(|r| r.timestamp == 5800).unwrap().energies[1] = 100;
        let tail = score(&model, timing, 3, stages, bounds, &late).unwrap();
        assert!(tail.lean.matching_ms * 100 >= 80 * tail.lean.duration_ms);
        assert_eq!(tail.lean.final_matching_ms, 0);
        assert!(!tail.continuous_match());

        let mut token = rows.clone();
        for r in token.iter_mut().filter(|r| (15_800..21_800).contains(&r.timestamp) && r.timestamp != 16_200) {
            r.energies = row(0, 0, 0, 0, 1).energies;
        }
        let fallback = score(&model, timing, 3, stages, bounds, &token).unwrap();
        assert_eq!(fallback.return_basis, Some(ReturnBasis::OccupiedFallback));
        assert!(fallback.return_band_reports > 0 && !fallback.continuous_match());
    }

    #[test]
    fn earlier_away_is_accepted_only_during_the_operator_labelled_departure() {
        let original = training();
        let stages = original.each_ref().map(|v| v.as_slice());
        let model = CalibratedModel::fit(stages).unwrap().model;
        let (timing, bounds, rows) = fixture();
        let use_away_after = |at| rows.iter().copied().map(|mut r| {
            if (at..12_000).contains(&r.timestamp) { r.energies = row(0, 0, 0, 2, 1).energies; }
            r
        }).collect::<Vec<_>>();
        let departure = score(&model, timing, 3, stages, bounds, &use_away_after(6000)).unwrap();
        assert!(departure.away_during_departure && departure.continuous_match());
        let early = score(&model, timing, 3, stages, bounds, &use_away_after(4800)).unwrap();
        assert!(early.unexpected_transitions > 0 && !early.continuous_match());
    }

    #[test]
    fn matching_tail_needs_fresh_spaced_reports_and_bounded_movement() {
        let original = training();
        let stages = original.each_ref().map(|v| v.as_slice());
        let model = CalibratedModel::fit(stages).unwrap().model;
        let (mut timing, bounds, mut rows) = fixture();
        timing.stale_ms = 1500;
        assert!(score(&model, timing, 3, stages, bounds, &rows).unwrap().continuous_match());
        rows.retain(|r| r.timestamp < 24_300 || r.timestamp == 25_200);
        // One held sample could carry nearly all the last second, but actual
        // observations no longer sustain the apparently matching verdict.
        let sparse = score(&model, timing, 3, stages, bounds, &rows).unwrap();
        assert!(sparse.returned.final_matching_ms >= MIN_FINAL_MATCH_MS);
        assert_eq!(sparse.returned.tail_matching_reports, 1);
        assert!(!sparse.continuous_match());
        let mut long_move = bounds;
        long_move.marks_ms[3] = 14_000;
        assert_eq!(score(&model, timing, 3, stages, long_move, &rows), Err(Failure::MovementWindow));
        let mut short_move = bounds;
        short_move.marks_ms[5] = 20_000;
        assert_eq!(score(&model, timing, 3, stages, short_move, &rows), Err(Failure::MovementWindow));
    }

    // Only compiled in tests. Useful to exercise the statically separate
    // approval and disk transaction after forcing a passing score in memory.
    // This does not dispatch a recorder or attest a real sensor.
    pub(crate) fn learned_profile_fixture() -> (FrozenPosture, Score, crate::tuning_model::Draft) {
        let original = training();
        let stages = original.each_ref().map(Vec::as_slice);
        let model = CalibratedModel::fit(stages).unwrap().model;
        let (_, bounds, rows) = fixture();
        let mut draft = crate::tuning_model::Draft::load("");
        draft.absence = 1000;
        draft.return_delay = 100;
        draft.stale = 350;
        let timing = crate::posture_preview::timing(&draft);
        let review = score(&model, timing, 3, stages, bounds, &rows).unwrap();
        assert!(review.continuous_match(), "{review:?}");
        (FrozenPosture::new(model, timing, 2, stages).unwrap(), review, draft)
    }

    #[test]
    fn frozen_model_scores_a_fresh_native_recorder_shape_without_granting_authority() {
        use std::fmt::Write;
        let original = training();
        let stages = original.each_ref().map(|v| v.as_slice());
        let initial = CalibratedModel::fit(stages).unwrap().model;
        let (timing, bounds, rows) = fixture();
        let frozen = FrozenPosture::new(initial.clone(), timing, 2, stages).unwrap();
        let changed = initial.with_tolerance(Pose::Lean, 1).unwrap();
        assert_ne!(changed, initial);
        let mut wire = hex::decode("f4f3f2f1230001aa038c003f98002d9600080802043f0a071404070100012d0e050707080603015500f8f7f6f5").unwrap();
        let mut recording = String::from("# PresSense continuous holdout 1\n0 disconnect\n0 connect\n");
        for (step, name) in MARKS.into_iter().enumerate() {
            writeln!(recording, "# label {} {name}", bounds.marks_ms[step]).unwrap();
        }
        for row in rows {
            wire[19..37].copy_from_slice(&row.energies);
            writeln!(recording, "{} {}", row.timestamp, hex::encode(&wire)).unwrap();
        }
        writeln!(recording, "{} tick\n# end {}", bounds.marks_ms[6], bounds.marks_ms[6]).unwrap();
        let reviewed = frozen.review(&recording).unwrap();
        assert!(reviewed.continuous_match(), "{reviewed:?}");
        assert_eq!(reviewed.return_basis, Some(ReturnBasis::LearnedBand));
        assert!(frozen.review(&recording.replace("0 connect", "0 disconnect")).is_err());
    }

    #[test]
    fn native_recording_envelope_reuses_complete_frame_parser_and_terminal_half_open_rules() {
        let packet = "f4f3f2f1230001aa038c003f98002d9600080802043f0a071404070100012d0e050707080603015500f8f7f6f5";
        let recorder = |body: &str| format!("# PresSense continuous holdout 1\r\n0 disconnect\n# label 0 sit\n10 connect\n# label 2000 lean\n# label 4000 depart\n# label 10000 away\n# label 13000 approach\n# label 19000 return\n{body}\n21000 tick\n# end 21000\n");
        let finished = recorder(&format!("20100 {packet}\n20100 {packet}\n21000 {packet}"));
        let (bounds, rows) = decode_native_capture(&finished, 9).unwrap();
        assert_eq!(bounds.marks_ms, [0, 2000, 4000, 10_000, 13_000, 19_000, 21_000]);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].epoch, rows[0].timestamp, rows[0].sequence), (9, 20_100, 0));
        assert_eq!(rows[1].sequence, 1);
        assert_eq!(rows[0].energies[2], 0x3f);
        assert!(matches!(decode_native_capture(&finished.replace("# end 21000", ""), 9), Err(Failure::RecorderEnvelope)));
        assert!(matches!(decode_native_capture(&recorder(&format!("22000 {packet}")), 9), Err(Failure::FrameOrder)));
        assert!(matches!(decode_native_capture(&recorder(&format!("20100 {}00", &packet[..84])), 9), Err(Failure::InvalidWireFrame)));
        assert!(matches!(decode_native_capture(&recorder(&format!("20000 disconnect\n20100 {packet}")), 9), Err(Failure::BrokenLink)));
        assert!(matches!(decode_native_capture(&finished.replace("# label 0 sit", "# SYNTHETIC sample\n# label 0 sit"), 9), Err(Failure::RecorderEnvelope)));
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
