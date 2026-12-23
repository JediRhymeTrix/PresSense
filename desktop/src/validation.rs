use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use crate::{native, tuning_model::Draft};

const PHASES: [&str; 4] = ["sit", "lean", "away", "return"];
const MAX_CAPTURE: u64 = 8_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State { Unknown, Pending, Present, Away }

#[derive(Debug, Default)]
pub struct PhaseScore {
    pub duration: u64,
    pub matching: u64,
    pub wrong: u64,
    pub pending: u64,
    pub unavailable: u64,
    pub confirmation: Option<u64>,
    pub passed: bool,
}

pub struct Review {
    pub draft: [PhaseScore; 4],
    pub saved: [PhaseScore; 4],
}

impl Review {
    pub fn passed(&self) -> bool { self.draft.iter().all(|phase| phase.passed) }
}

struct Capture {
    child: Child,
    recording: File,
    phase: usize,
    since: Instant,
    finishing: bool,
}

impl Drop for Capture {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[derive(Default)]
pub struct Validation {
    capture: Option<Capture>,
    checking: Option<Receiver<Result<Review, String>>>,
    pub frozen: Option<Draft>,
    pub review: Option<Review>,
    pub accepted: bool,
    practice: bool,
    pub message: String,
}

impl Validation {
    pub fn active(&self) -> bool { self.capture.is_some() || self.checking.is_some() }

    pub fn cancel(&mut self) {
        *self = Self::default();
    }

    pub fn practice_review(&mut self, agent: &Path, saved: &Draft, draft: &Draft) -> Result<(), String> {
        self.cancel();
        self.practice = true;
        self.frozen = Some(draft.clone());
        let directory = tempfile::tempdir().map_err(|e| e.to_string())?;
        let trace = directory.path().join("practice.replay");
        let times = [0, 4000, 8000, 73000, 77000];
        let mut file = File::create(&trace).map_err(|e| e.to_string())?;
        writeln!(file, "# SYNTHETIC guided practice").map_err(|e| e.to_string())?;
        // Different from fitting samples. Preserve the engineering frame envelope.
        for (phase, energy) in [68u8, 29, 2, 72].into_iter().enumerate() {
            let mut report = hex::decode("f4f3f2f1230001aa038c003f98002d9600080802043f0a071404070100012d0e050707080603015500f8f7f6f5")
                .map_err(|e| e.to_string())?;
            report[19..37].fill(0);
            report[21] = energy;
            report[30] = energy / 2;
            let bytes = hex::encode(report);
            for time in (times[phase]..times[phase + 1]).step_by(200) {
                writeln!(file, "{time} {bytes}").map_err(|e| e.to_string())?;
            }
        }
        writeln!(file, "{} tick", times[4]).map_err(|e| e.to_string())?;
        drop(file);
        self.review = Some(Review {
            saved: evaluate(saved, times, &replay(agent, directory.path(), &trace, saved)?)?,
            draft: evaluate(draft, times, &replay(agent, directory.path(), &trace, draft)?)?,
        });
        self.message = "Synthetic review only. Approval requires a new live verification session.".into();
        Ok(())
    }

    pub fn start(&mut self, agent: &Path, port: &str, draft: Draft) -> Result<(), String> {
        if native::simulation_active() { return Err("Live capture is unavailable in simulation.".into()); }
        self.cancel();
        // Keep the acquisition on an anonymous handle until the recorder finishes.
        let recording = tempfile::tempfile().map_err(|e| e.to_string())?;
        let output = recording.try_clone().map_err(|e| e.to_string())?;
        let child = native::command(agent).args(["record", port])
            .stdout(output).stdin(Stdio::piped()).stderr(Stdio::null())
            .spawn().map_err(|e| format!("Cannot start continuous radar capture. {e}"))?;
        self.capture = Some(Capture { child, recording, phase: 0, since: Instant::now(), finishing: false });
        self.frozen = Some(draft);
        self.message = "Recording a fresh session. Keep seated until the timer finishes.".into();
        Ok(())
    }

    pub fn phase(&self, now: Instant) -> Option<(usize, Duration, bool)> {
        let capture = self.capture.as_ref()?;
        let draft = self.frozen.as_ref()?;
        let total = grace(draft, capture.phase).saturating_add(2000);
        Some((capture.phase, Duration::from_millis(total)
            .saturating_sub(now.saturating_duration_since(capture.since)), capture.finishing))
    }

    pub fn advance(&mut self) -> Result<(), String> {
        let Some((phase, left, stopping)) = self.phase(Instant::now()) else { return Ok(()); };
        if !left.is_zero() || stopping { return Ok(()); }
        let capture = self.capture.as_mut().ok_or("Capture ended.")?;
        let input = capture.child.stdin.as_mut().ok_or("Recorder input closed.")?;
        let command = PHASES.get(phase + 1).copied().unwrap_or("stop");
        writeln!(input, "{command}").and_then(|()| input.flush())
            .map_err(|_| "Recorder ended. Check that monitoring is stopped and the radar port is available.")?;
        if phase == PHASES.len() - 1 {
            capture.finishing = true;
        } else {
            capture.phase += 1;
            capture.since = Instant::now();
        }
        Ok(())
    }

    pub fn poll(&mut self, agent: &Path, saved: Option<&Draft>) {
        if let Some(receiver) = &self.checking {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("The review worker ended before returning a result.".into()),
            };
            self.checking = None;
            match result {
                Ok(review) => {
                    self.message = if review.passed() {
                        "Verification passed. Review the evidence and explicitly accept this draft.".into()
                    } else {
                        "Verification did not pass. Check the phase results below, adjust the draft or repeat with fresh data.".into()
                    };
                    self.review = Some(review);
                }
                Err(error) => self.message = error,
            }
            return;
        }
        let status = match self.capture.as_mut().map(|capture| capture.child.try_wait()) {
            Some(Ok(Some(status))) => status,
            Some(Err(error)) => {
                self.cancel();
                self.message = format!("Cannot check recorder. {error}");
                return;
            }
            _ => return,
        };
        let Some(mut capture) = self.capture.take() else { return; };
        if !status.success() || !capture.finishing {
            self.message = "Capture ended early. Check USB data, release the port, and retry a fresh session.".into();
            return;
        }
        let (Some(draft), Some(saved)) = (self.frozen.clone(), saved.cloned()) else { return; };
        let agent = agent.to_owned();
        let (send, receiver) = mpsc::channel();
        match std::thread::Builder::new().name("pressense-validation".into()).spawn(move || {
            let _ = send.send(review(&agent, &mut capture.recording, &saved, &draft));
        }) {
            Ok(_) => {
                self.checking = Some(receiver);
                self.message = "Checking saved and draft profiles against the same recording.".into();
            }
            Err(error) => self.message = format!("Cannot start replay review. {error}"),
        }
    }

    pub fn approves(&self, draft: &Draft) -> bool {
        !self.practice && self.accepted && self.frozen.as_ref() == Some(draft)
            && self.review.as_ref().is_some_and(Review::passed)
    }
}

fn grace(profile: &Draft, phase: usize) -> u64 {
    // A label is an operator timestamp. The next qualifying report may arrive later.
    let boundary = profile.stale.min(500);
    match phase { 0 => profile.stale, 1 => 0, 2 => profile.absence + boundary, _ => profile.return_delay + boundary }
}

fn bounded(path: &Path, max: u64) -> Result<String, String> {
    let mut text = String::new();
    File::open(path).and_then(|file| file.take(max + 1).read_to_string(&mut text))
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > max { return Err("Verification recording exceeded its size limit.".into()); }
    Ok(text)
}

fn bounds(capture: &str) -> Result<[u64; 5], String> {
    if capture.lines().next() != Some("# PresSense continuous holdout 1") ||
        capture.lines().any(|line| line.starts_with("# SYNTHETIC"))
    {
        return Err("Verification requires a new continuous recording from the live bridge.".into());
    }
    let mut starts = Vec::new();
    for line in capture.lines().filter_map(|line| line.strip_prefix("# label ")) {
        let (time, phase) = line.split_once(' ').ok_or("Incomplete phase label.")?;
        if PHASES.get(starts.len()).copied() != Some(phase) {
            return Err("Verification labels are incomplete or out of order.".into());
        }
        starts.push(time.parse::<u64>().map_err(|_| "Invalid phase timestamp.")?);
    }
    let end = capture.lines().last().and_then(|line| line.strip_prefix("# end "))
        .ok_or("Verification recording did not finish.")?.parse::<u64>().map_err(|_| "Invalid end timestamp.")?;
    let mut rows = capture.lines().rev();
    rows.next();
    if rows.next() != Some(format!("{end} tick").as_str()) {
        return Err("Verification is missing its final timing sample.".into());
    }
    let mut links = capture.lines().filter_map(|line| {
        let (_, event) = line.split_once(' ')?;
        matches!(event, "connect" | "disconnect").then_some(event)
    });
    if capture.lines().nth(1) != Some("0 disconnect") ||
        links.next() != Some("disconnect") || links.next() != Some("connect") || links.next().is_some() {
        return Err("Verification needs one uninterrupted connection. Check the USB path and retry.".into());
    }
    starts.push(end);
    let result: [u64; 5] = starts.try_into().map_err(|_| "Verification needs all four posture labels.")?;
    if result[0] != 0 || !result.windows(2).all(|pair| pair[0] < pair[1]) {
        return Err("Verification phase timestamps are incomplete.".into());
    }
    Ok(result)
}

fn evaluate(profile: &Draft, times: [u64; 5], transitions: &str) -> Result<[PhaseScore; 4], String> {
    let mut sequence = vec![(0, State::Unknown)];
    for line in transitions.lines() {
        let mut fields = line.split_whitespace();
        let (Some(time), Some(state), Some(reason)) = (fields.next(), fields.next(), fields.next()) else { continue; };
        if reason == "reason=finished" || !state.starts_with("state=") { continue; }
        let stamp = time.parse::<u64>().map_err(|_| "Invalid replay timestamp.")?;
        let state = match state {
            "state=present" => State::Present, "state=away" => State::Away,
            "state=pending" => State::Pending, "state=unknown" => State::Unknown,
            _ => return Err("Unknown replay state.".into()),
        };
        if stamp > times[4] || sequence.last().is_some_and(|&(last, _)| stamp < last) {
            return Err("Replay state timestamps are out of order.".into());
        }
        sequence.push((stamp, state));
    }
    sequence.push((times[4], State::Unknown));
    Ok(std::array::from_fn(|index| {
        let start = times[index];
        let end = times[index + 1];
        let settle = start.saturating_add(grace(profile, index));
        let expected = if index == 2 { State::Away } else { State::Present };
        let mut result = PhaseScore { duration: end - start, ..Default::default() };
        let mut steady_wrong = 0;
        for window in sequence.windows(2) {
            let (at, state) = window[0];
            let low = start.max(at);
            let high = end.min(window[1].0);
            if low >= high { continue; }
            let elapsed = high - low;
            match state {
                State::Unknown => result.unavailable += elapsed,
                State::Pending => result.pending += elapsed,
                value if value == expected => {
                    result.matching += elapsed;
                    if at >= start && result.confirmation.is_none() { result.confirmation = Some(at - start); }
                }
                _ => result.wrong += elapsed,
            }
            if state != expected {
                // A blip during grace does not establish the final stable onset.
                result.confirmation = None;
                steady_wrong += high.saturating_sub(low.max(settle));
            }
        }
        let requires_transition = matches!(index, 2 | 3);
        result.passed = end.saturating_sub(settle) >= 1000 && steady_wrong == 0
            && (!requires_transition || result.confirmation.is_some())
            && (index == 0 || result.unavailable == 0);
        result
    }))
}

fn replay(agent: &Path, directory: &Path, trace: &Path, profile: &Draft) -> Result<String, String> {
    let profile_path: PathBuf = directory.join("replay.conf");
    let output_path = directory.join("states.txt");
    fs::write(&profile_path, profile.preview_profile()).map_err(|e| e.to_string())?;
    let output = File::create(&output_path).map_err(|e| e.to_string())?;
    let success = native::command(agent).arg("replay").arg(trace).arg(profile_path)
        .stdin(Stdio::null()).stdout(output).stderr(Stdio::null())
        .status().map_err(|e| e.to_string())?.success();
    if !success { return Err("Native replay rejected the captured session or frozen settings.".into()); }
    bounded(&output_path, MAX_CAPTURE)
}

fn review(agent: &Path, recording: &mut File, saved: &Draft, draft: &Draft) -> Result<Review, String> {
    recording.rewind().map_err(|e| e.to_string())?;
    let mut capture = String::new();
    recording.take(MAX_CAPTURE + 1).read_to_string(&mut capture).map_err(|e| e.to_string())?;
    if capture.len() as u64 > MAX_CAPTURE { return Err("Recording exceeds the verification limit.".into()); }
    let times = bounds(&capture)?;
    let directory = tempfile::tempdir().map_err(|e| e.to_string())?;
    let trace = directory.path().join("holdout.replay");
    fs::write(&trace, &capture).map_err(|e| e.to_string())?;
    let check = |profile: &Draft| {
        let states = replay(agent, directory.path(), &trace, profile)?;
        if bounded(&trace, MAX_CAPTURE)? != capture {
            return Err("Recording changed during verification. Start a fresh session.".into());
        }
        evaluate(profile, times, &states)
    };
    let draft_result = check(draft)?;
    let saved_result = check(saved)?;
    Ok(Review { draft: draft_result, saved: saved_result })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_review_requires_real_transitions_and_counts_unavailable_separately() {
        let mut draft = Draft::load("");
        draft.stale = 300;
        draft.absence = 1000;
        draft.return_delay = 80;
        let bounds = [0, 2000, 4000, 7000, 9000];
        let transitions = "100 state=present reason=motion\n4000 state=pending reason=no-evidence\n5000 state=away reason=absence\n7080 state=present reason=motion\n9000 state=unknown reason=finished";
        let scores = evaluate(&draft, bounds, transitions).unwrap();
        assert!(scores.iter().all(|phase| phase.passed));
        assert_eq!(scores[0].unavailable, 100);
        assert_eq!(scores[2].pending, 1000);
        assert_eq!(scores[3].wrong, 80);
        assert_eq!(scores[3].confirmation, Some(80));

        let stuck = evaluate(&draft, bounds, "100 state=present reason=motion").unwrap();
        assert!(!stuck[2].passed && !stuck[3].passed);
        assert_eq!(stuck[2].wrong, 3000);
        let dropout = evaluate(&draft, bounds,
            &transitions.replace("7080 state=present", "6000 state=unknown reason=stale\n7080 state=present")).unwrap();
        assert!(!dropout[2].passed);
        assert_eq!(dropout[2].unavailable, 1000);

        let validation = Validation { frozen: Some(draft.clone()), accepted: true,
            review: Some(Review { draft: scores, saved: stuck }), ..Validation::default() };
        assert!(validation.approves(&draft));
        draft.hysteresis += 1;
        assert!(!validation.approves(&draft));
    }

    #[test]
    fn recorder_review_rejects_missing_or_reordered_phase_labels() {
        let complete = "# PresSense continuous holdout 1\n0 disconnect\n# label 0 sit\n10 connect\n# label 2000 lean\n# label 4000 away\n# label 7000 return\n9000 tick\n# end 9000\n";
        assert_eq!(bounds(complete).unwrap(), [0, 2000, 4000, 7000, 9000]);
        assert!(bounds(&complete.replace("10 connect", "10 connect\n30 disconnect\n31 connect")).is_err());
        assert!(bounds(&complete.replace("9000 tick", "8999 tick")).is_err());
        assert!(bounds(&complete.replace("7000 return", "7000 away")).is_err());
        assert!(bounds(&complete.replace("# end 9000", "")).is_err());
        assert!(bounds(&complete.replace("# label 0 sit", "# SYNTHETIC QA fixture\n# label 0 sit")).is_err());
    }

    #[test]
    fn confirmation_tracks_the_final_unbroken_run_at_phase_boundaries() {
        let mut p = Draft::load("");
        p.stale = 300;
        p.absence = 1000;
        p.return_delay = 80;
        let times = [0, 2000, 4000, 7000, 9000];
        let trace = "100 state=present reason=motion\n4000 state=pending reason=empty\n5000 state=away reason=absence\n5050 state=present reason=motion\n5100 state=pending reason=empty\n5300 state=away reason=absence\n7000 state=present reason=motion";
        let score = evaluate(&p, times, trace).unwrap();
        assert!(score.iter().all(|s| s.passed));
        assert_eq!(score[2].confirmation, Some(1300));
        assert_eq!(score[3].confirmation, Some(0));
        assert!(!evaluate(&p, times, &trace.replace("5300", "5301")).unwrap()[2].passed);
        let blip = evaluate(&p, times, &trace.replace("5300 state=away", "5300 state=pending")).unwrap();
        assert!(!blip[2].passed && blip[2].confirmation.is_none());
        let gap = evaluate(&p, times, &trace.replace("5050 state=present", "5050 state=unknown")).unwrap();
        assert!(!gap[2].passed);
        assert_eq!(gap[2].unavailable, 50);
        assert!(!evaluate(&p, times, &format!("{trace}\n8500 state=unknown reason=stale")).unwrap()[3].passed);
    }

    #[test]
    fn duplicate_and_incomplete_evidence_cannot_stand_in_for_a_new_session() {
        let dir = tempfile::tempdir().unwrap();
        let mut fit = String::from("PresSense engineering-gates 1");
        for stage in 0..4 {
            for row in 0..24 {
                fit.push_str(&format!("\n{stage} {} {}", row * 220_000, ["5"; 18].join(" ")));
            }
        }
        let a = dir.path().join("a.gates");
        let b = dir.path().join("b.gates");
        fs::write(&a, &fit).unwrap();
        fs::write(&b, fit.replace("220000 ", "221000 ")).unwrap();
        assert!(crate::calibration::check_holdout(&a, &b).unwrap_err().contains("identical evidence"));
        let capture = "# PresSense continuous holdout 1\n0 disconnect\n# label 0 sit\n10 connect\n# label 2000 lean\n# label 4000 away\n# label 7000 return\n9000 tick\n# end 9000\n";
        for invalid in [capture.repeat(2), capture.replace("# label 2000 lean\n", ""),
            capture.replace("2000 lean", "2000 away"), capture.replace("# end 9000", ""),
            capture.replace("10 connect", "10 connect\n400 disconnect\n401 connect")] {
            assert!(bounds(&invalid).is_err());
        }
    }

    #[test]
    #[ignore = "requires PRESSENSE_TEST_AGENT pointing to the matching native executable"]
    fn frozen_profile_apply_reload_and_failure_paths() {
        use crate::tuning::Tuning;
        let dir = tempfile::tempdir().unwrap();
        let mut paths = native::Paths::new(std::env::var_os("PRESSENSE_TEST_AGENT").unwrap().into(), dir.path().into(), true);
        let source = native::DEFAULT_PROFILE.replace("opacity=65", "opacity=61");
        fs::write(&paths.profile, &source).unwrap();
        fs::write(&paths.prefs, b"{}").unwrap();
        let mut tune = Tuning::default();
        tune.load(&paths).unwrap();
        let mut draft = tune.draft.clone().unwrap();
        draft.hysteresis += 1;
        tune.setup.candidate_in_draft = true;
        // Inject only a test reviewer result. No synthetic recording can grant this in the UI.
        let passing = || std::array::from_fn(|_| PhaseScore { passed: true, ..Default::default() });
        tune.validation = Validation { frozen: Some(draft.clone()), accepted: true,
            review: Some(Review { saved: passing(), draft: passing() }), ..Default::default() };
        assert!(tune.apply(&paths).is_err());
        tune.draft = Some(draft.clone());
        tune.validation.practice = true;
        assert!(tune.apply(&paths).is_err());
        tune.validation.practice = false;
        let original = paths.profile.clone();
        paths.profile = dir.path().join("missing").join("profile");
        assert!(tune.apply(&paths).is_err());
        assert!(!paths.profile.exists());
        paths.profile = original;
        assert_eq!(fs::read_to_string(&paths.profile).unwrap(), source);
        assert!(tune.apply(&paths).unwrap().contains("opacity=61"));
        let mut restarted = Tuning::default();
        restarted.load(&paths).unwrap();
        assert!(restarted.baseline.as_ref() == Some(&draft));
        assert!(!restarted.validation.approves(&draft));
        assert_eq!(fs::read(&paths.prefs).unwrap(), b"{}");
    }
}
