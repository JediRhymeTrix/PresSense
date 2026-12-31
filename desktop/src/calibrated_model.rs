//! Safe wrapper around the shared deterministic C++ model, no OS or device access.
use std::{ffi::c_void, fmt, ptr::NonNull};

const POSES: usize = 4;
const GATES: usize = 18;
const MODEL_HEADER: usize = 4;
const MODEL_POSE: usize = 1 + 4 * GATES;
const MODEL_BYTES: usize = MODEL_HEADER + POSES * MODEL_POSE;
const OBSERVATION_FIELDS: usize = 8 + POSES * 3;
const MIN_ROWS: usize = 12;
const MAX_ROWS: usize = 512;
const PROFILE_KEYS: [&str; 5] = [
    "calibration_v1_header", "calibration_v1_sit", "calibration_v1_lean",
    "calibration_v1_away", "calibration_v1_return",
];

unsafe extern "C" {
    fn pressense_calibration_fit(
        ids: *const u64, id_count: usize, energies: *const u8, energy_count: usize,
        counts: *const usize, count_size: usize, model: *mut u8, model_size: usize,
        pair_mask: *mut u8,
    ) -> i32;
    fn pressense_calibration_validate(model: *const u8, size: usize) -> bool;
    fn pressense_calibration_decode_report(wire: *const u8, size: usize, energies: *mut u8, energy_count: usize) -> bool;
    fn pressense_calibration_new(
        model: *const u8, size: usize, epoch: u64, timing: *const u64, timing_size: usize,
    ) -> *mut c_void;
    fn pressense_calibration_drop(evaluator: *mut c_void);
    fn pressense_calibration_reset(evaluator: *mut c_void, epoch: u64) -> bool;
    fn pressense_calibration_observe(
        evaluator: *mut c_void, energies: *const u8, energy_count: usize,
        timestamp: u64, sequence: u64, epoch: u64, result: *mut u64, result_count: usize,
    ) -> bool;
    #[cfg(test)]
    fn pressense_calibration_tick(evaluator: *mut c_void, now: u64, result: *mut u64,
                                  result_count: usize) -> bool;
}

/// Decode exactly one complete engineering report with the same radar parser
/// used by the native recorder and sensor session; never accept a partial frame.
pub fn decode_report(wire: &[u8]) -> Option<[u8; GATES]> {
    let mut energies = [0; GATES];
    let valid = unsafe { pressense_calibration_decode_report(wire.as_ptr(), wire.len(),
        energies.as_mut_ptr(), energies.len()) };
    valid.then_some(energies)
}

#[derive(Clone, Copy)]
pub struct ModelRow {
    pub timestamp: u64,
    pub sequence: u64,
    pub epoch: u64,
    pub energies: [u8; GATES],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pose { Sit, Lean, Away, Return }

impl Pose {
    fn tag(tag: u64) -> Option<Self> {
        match tag {
            1 => Some(Self::Sit),
            2 => Some(Self::Lean),
            3 => Some(Self::Away),
            4 => Some(Self::Return),
            _ => None,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Sit => 0,
            Self::Lean => 1,
            Self::Away => 2,
            Self::Return => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FitFailure { Support, FrameOrder, SourceChanged, WindowsOverlap, InvalidEnergy, NoSignal, Internal }

#[derive(Clone, PartialEq, Eq)]
pub struct CalibratedModel([u8; MODEL_BYTES]);

impl fmt::Debug for CalibratedModel {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.debug_struct("CalibratedModel").field("version", &1).finish_non_exhaustive()
    }
}

pub struct Fit {
    pub model: CalibratedModel,
    pub separated_pairs: u8,
}

impl CalibratedModel {
    pub fn fit(windows: [&[ModelRow]; POSES]) -> Result<Fit, FitFailure> {
        let counts = windows.each_ref().map(|rows| rows.len());
        if counts.iter().any(|n| !(MIN_ROWS..=MAX_ROWS).contains(n)) {
            return Err(FitFailure::Support);
        }
        let total: usize = counts.iter().sum();
        let mut ids = Vec::with_capacity(total * 3);
        let mut energies = Vec::with_capacity(total * GATES);
        for row in windows.into_iter().flatten() {
            ids.extend([row.timestamp, row.sequence, row.epoch]);
            energies.extend(row.energies);
        }
        let mut bytes = [0; MODEL_BYTES];
        let mut mask = 0;
        // The native function checks every supplied length and only operates
        // on its own copy of the input arrays. It cannot retain a Rust pointer.
        let result = unsafe {
            pressense_calibration_fit(ids.as_ptr(), ids.len(), energies.as_ptr(), energies.len(),
                counts.as_ptr(), counts.len(), bytes.as_mut_ptr(), bytes.len(), &mut mask)
        };
        let error = match result {
            0 => return Ok(Fit { model: Self(bytes), separated_pairs: mask }),
            1 => FitFailure::Support,
            2 => FitFailure::FrameOrder,
            3 => FitFailure::SourceChanged,
            4 => FitFailure::WindowsOverlap,
            5 => FitFailure::InvalidEnergy,
            6 => FitFailure::NoSignal,
            _ => FitFailure::Internal,
        };
        Err(error)
    }

    fn validate(bytes: [u8; MODEL_BYTES]) -> Option<Self> {
        unsafe { pressense_calibration_validate(bytes.as_ptr(), bytes.len()) }.then_some(Self(bytes))
    }

    pub fn with_tolerance(&self, pose: Pose, tolerance: u8) -> Option<Self> {
        let mut bytes = self.0;
        bytes[MODEL_HEADER + pose.index() * MODEL_POSE] = tolerance;
        Self::validate(bytes)
    }

    #[cfg(test)]
    pub fn with_weight(&self, pose: Pose, gate: usize, weight: u8) -> Option<Self> {
        if gate >= GATES { return None; }
        let mut bytes = self.0;
        bytes[MODEL_HEADER + pose.index() * MODEL_POSE + 1 + 4 * gate + 3] = weight;
        Self::validate(bytes)
    }

    pub fn profile_fields(&self) -> [(&'static str, String); 5] {
        std::array::from_fn(|i| {
            let part = if i == 0 { &self.0[..MODEL_HEADER] } else {
                let start = MODEL_HEADER + (i - 1) * MODEL_POSE;
                &self.0[start..start + MODEL_POSE]
            };
            (PROFILE_KEYS[i], hex::encode(part))
        })
    }

    // The profile parser supplies all five fields in canonical order. A
    // partial/invalid model must be rejected, never read as zero bands.
    pub fn from_profile_fields(fields: [&str; 5]) -> Option<Self> {
        let mut bytes = [0u8; MODEL_BYTES];
        let (header, body) = bytes.split_at_mut(MODEL_HEADER);
        hex::decode_to_slice(fields[0], header).ok()?;
        for (segment, text) in body.chunks_exact_mut(MODEL_POSE).zip(&fields[1..]) {
            hex::decode_to_slice(text, segment).ok()?;
        }
        Self::validate(bytes)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub away_ms: u64,
    pub return_ms: u64,
    pub posture_ms: u64,
    pub stale_ms: u64,
    pub return_indication_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase { Unobserved, Occupied, Away, ReturnConfirmed }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition { None, EnterAway, ConfirmReturn }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rank {
    pub pose: Pose,
    pub score: u32,
    pub within_band: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Observation {
    pub phase: Phase,
    pub stable: Option<Pose>,
    pub matched: Option<Pose>,
    pub pending: Option<Pose>,
    pub remaining_ms: u64,
    pub transition: Transition,
    pub overlap: bool,
    pub ranked: [Option<Rank>; POSES],
}

impl Observation {
    fn decode(raw: [u64; OBSERVATION_FIELDS]) -> Option<Self> {
        let phase = match raw[0] {
            0 => Phase::Unobserved,
            1 => Phase::Occupied,
            2 => Phase::Away,
            3 => Phase::ReturnConfirmed,
            _ => return None,
        };
        let transition = match raw[5] {
            0 => Transition::None,
            1 => Transition::EnterAway,
            2 => Transition::ConfirmReturn,
            _ => return None,
        };
        let count = usize::try_from(raw[7]).ok().filter(|n| *n <= POSES)?;
        let mut ranked = [None; POSES];
        for (i, candidate) in ranked.iter_mut().enumerate().take(count) {
            *candidate = Some(Rank { pose: Pose::tag(raw[8 + 3 * i])?,
                score: u32::try_from(raw[9 + 3 * i]).ok()?, within_band: raw[10 + 3 * i] == 1 });
        }
        Some(Self { phase, stable: Pose::tag(raw[1]), matched: Pose::tag(raw[2]),
            pending: Pose::tag(raw[3]), remaining_ms: raw[4], transition,
            overlap: raw[6] == 1, ranked })
    }
}

// One instance per source/profile/view lane; no Send/Sync and no clone. The
// native type takes copies of model/timing and never retains a Rust address.
pub struct Evaluator(NonNull<c_void>);

impl Evaluator {
    pub fn new(model: &CalibratedModel, epoch: u64, timing: Timing) -> Option<Self> {
        let timings = [timing.away_ms, timing.return_ms, timing.posture_ms, timing.stale_ms,
            timing.return_indication_ms];
        let pointer = unsafe { pressense_calibration_new(model.0.as_ptr(), model.0.len(),
            epoch, timings.as_ptr(), timings.len()) };
        NonNull::new(pointer).map(Self)
    }

    pub fn reset(&mut self, epoch: u64) {
        // A non-null instance remains uniquely owned until Drop.
        unsafe { pressense_calibration_reset(self.0.as_ptr(), epoch); }
    }

    pub fn observe(&mut self, row: ModelRow) -> Option<Observation> {
        let mut result = [0; OBSERVATION_FIELDS];
        let ok = unsafe { pressense_calibration_observe(self.0.as_ptr(), row.energies.as_ptr(),
            row.energies.len(), row.timestamp, row.sequence, row.epoch,
            result.as_mut_ptr(), result.len()) };
        if ok { Observation::decode(result) } else { None }
    }

    #[cfg(test)]
    pub fn tick(&mut self, now: u64) -> Option<Observation> {
        let mut result = [0; OBSERVATION_FIELDS];
        let ok = unsafe { pressense_calibration_tick(self.0.as_ptr(), now, result.as_mut_ptr(), result.len()) };
        if ok { Observation::decode(result) } else { None }
    }
}

impl Drop for Evaluator {
    fn drop(&mut self) {
        unsafe { pressense_calibration_drop(self.0.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(timestamp: u64, sequence: u64, pose: usize) -> ModelRow {
        let mut energies = [0; GATES];
        energies[1] = [31, 13, 3, 83][pose];
        energies[12] = [69, 38, 3, 31][pose];
        ModelRow { timestamp, sequence, epoch: 7, energies }
    }

    #[test]
    fn native_fit_profile_round_trip_and_safe_evaluation() {
        let windows: [Vec<ModelRow>; POSES] = std::array::from_fn(|pose|
            (0..16).map(|frame| row(8000 * pose as u64 + 400 * frame,
                16 * pose as u64 + frame, pose)).collect());
        let slices = windows.each_ref().map(|v| v.as_slice());
        let fit = CalibratedModel::fit(slices).unwrap();
        assert_eq!(fit.separated_pairs, 0b11_1111);
        let fields = fit.model.profile_fields();
        assert!(fields.iter().all(|(key, value)| key.len() + 1 + value.len() <= 256));
        let string_fields = fields.each_ref().map(|v| v.1.as_str());
        assert_eq!(CalibratedModel::from_profile_fields(string_fields), Some(fit.model.clone()));
        let mut invalid = string_fields;
        invalid[2] = "00";
        assert!(CalibratedModel::from_profile_fields(invalid).is_none());
        let mut invalid = string_fields;
        invalid[0] = "ffff0000";
        assert!(CalibratedModel::from_profile_fields(invalid).is_none());
        assert!(fit.model.with_tolerance(Pose::Lean, 8).is_some());
        assert!(fit.model.with_tolerance(Pose::Lean, 0).is_none());
        assert!(fit.model.with_weight(Pose::Lean, 1, 12).is_some());
        assert!(fit.model.with_weight(Pose::Lean, GATES, 12).is_none());
        assert!(matches!(CalibratedModel::fit([&[], &[], &[], &[]]), Err(FitFailure::Support)));

        let timing = Timing { away_ms: 10, return_ms: 10, posture_ms: 10, stale_ms: 100,
            return_indication_ms: 15 };
        let mut saved = Evaluator::new(&fit.model, 7, timing).unwrap();
        let mut draft = Evaluator::new(&fit.model, 7, timing).unwrap();
        for (expected, sample) in [(Transition::None, row(0, 1, 0)),
            (Transition::None, row(10, 2, 0)), (Transition::None, row(20, 3, 2)),
            (Transition::EnterAway, row(30, 4, 2)), (Transition::None, row(40, 5, 3)),
            (Transition::ConfirmReturn, row(50, 6, 3))] {
            let reading = saved.observe(sample).unwrap();
            assert_eq!(reading, draft.observe(sample).unwrap());
            assert_eq!(reading.transition, expected);
        }
        assert_eq!(saved.tick(65).unwrap().phase, Phase::Occupied);
        saved.reset(8);
        assert_eq!(saved.observe(row(66, 7, 0)).unwrap().phase, Phase::Unobserved);
    }
}
