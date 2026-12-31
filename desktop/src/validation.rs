#[cfg(any(test, unix))]
use std::fs;
use std::{
    fs::File,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use crate::{native, tuning_model::Draft};

const PHASES: [&str; 6] = ["sit", "lean", "depart", "away", "approach", "return"];
const MOVE_MS: u64 = 6000;

fn hold_ms(draft: &Draft, phase: usize) -> u64 {
    match phase {
        2 | 4 => MOVE_MS,
        _ => grace(draft, [0, 1, 1, 2, 2, 3][phase]).saturating_add(2000),
    }
}
#[cfg(any(test, all(windows, any(debug_assertions, pressense_transient))))]
pub(crate) fn holdout_minimums(draft: &Draft) -> [u64; 6] {
    std::array::from_fn(|phase| hold_ms(draft, phase))
}

const MAX_CAPTURE: u64 = 8_000_000;
// Match RecordingRun's 30-minute hard stop. Leave time to label phases,
// finish explicitly, and absorb ordinary UI/serial scheduling delay.
const RECORDER_LIMIT_MS: u64 = 30 * 60 * 1000;
const OPERATOR_MARGIN_MS: u64 = 30_000;

pub fn freeze_budget_error(draft: &Draft) -> Option<String> {
    let minimum = (0..PHASES.len()).map(|phase| hold_ms(draft, phase))
        .fold(0u64, u64::saturating_add);
    let planned_limit = RECORDER_LIMIT_MS - OPERATOR_MARGIN_MS;
    if minimum < planned_limit { return None; }
    let maximum_away = planned_limit.saturating_sub(1)
        .saturating_sub(minimum.saturating_sub(draft.absence));
    Some(format!("This draft needs at least {:.1} s of guided recording. The recorder has a 30-minute limit with a 30-second margin for marking steps. Set Absence delay to at most {} ms with these other timings, or keep your saved profile unchanged.",
        minimum as f64 / 1000., maximum_away))
}

fn review_directory_in(parent: Option<&Path>) -> Result<tempfile::TempDir, String> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("pressense-review-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    match parent {
        Some(path) => builder.tempdir_in(path),
        None => builder.tempdir(),
    }.map_err(|e| e.to_string())
}

fn private_output(path: &Path) -> Result<File, String> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(|e| e.to_string())
}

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
    pub during_move: bool,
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
    since: Option<Instant>,
    started: Instant,
    finishing: bool,
}

impl Drop for Capture {
    fn drop(&mut self) {
        native::finish_child(&mut self.child);
    }
}

// In-memory only. PS2 reports do not attest a physical device serial.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Source {
    pub port: String,
    pub verified: Option<(String, String)>,
}

impl Source {
    pub fn concrete(&self) -> bool { !self.port.is_empty() && self.port != "auto" }
}

enum ReviewOutcome { Legacy(Review), Learned(crate::posture_holdout::Score) }

struct ReviewWorker {
    results: Receiver<Result<ReviewOutcome, String>>,
    stop: mpsc::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for ReviewWorker {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.thread.take() {
            if !worker.is_finished() {
                native::retire(move || { let _ = worker.join(); });
            }
        }
    }
}

#[derive(Default)]
pub struct Validation {
    pending: Option<(PathBuf, Instant)>,
    source: Option<Source>,
    capture: Option<Capture>,
    checking: Option<ReviewWorker>,
    pub frozen: Option<Draft>,
    pub review: Option<Review>,
    frozen_learned: Option<std::sync::Arc<crate::posture_holdout::FrozenPosture>>,
    pub learned_review: Option<crate::posture_holdout::Score>,
    learned_live_pass: bool,
    learned_confirmed: bool,
    learned_supported: Option<bool>,
    learned_display: Option<native::LearnedDisplaySelection>,
    pub accepted: bool,
    practice: bool,
    pub message: String,
}

#[cfg(all(windows, test))]
#[test]
fn slow_recording_sink() {
    if std::env::var_os("PRESSENSE_TEST_RECORDER_SINK").is_some() {
        std::thread::sleep(Duration::from_secs(12));
    }
}

impl Validation {
    #[cfg(all(windows, test))]
    pub fn slow_test_capture(&mut self) -> std::os::windows::io::OwnedHandle {
        use std::os::windows::io::AsHandle;
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .env("PRESSENSE_TEST_RECORDER_SINK", "1")
            .args(["--exact", "validation::slow_recording_sink"])
            .stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let handle = child.as_handle().try_clone_to_owned().unwrap();
        self.capture = Some(Capture { child, recording: tempfile::tempfile().unwrap(),
            phase: 0, since: None, started: Instant::now(), finishing: false });
        handle
    }

    #[cfg(test)]
    pub fn queue_test_review(&mut self, passed: bool) {
        let (send, results) = mpsc::channel();
        let (stop, _) = mpsc::channel();
        let mut review = Review { draft: Default::default(), saved: Default::default() };
        for phase in &mut review.draft {
            phase.passed = passed;
            phase.matching = 3500;
        }
        assert!(send.send(Ok(ReviewOutcome::Legacy(review))).is_ok());
        self.checking = Some(ReviewWorker { results, stop, thread: None });
    }

    pub fn active(&self) -> bool { self.pending.is_some() || self.capture.is_some() || self.checking.is_some() }
    pub fn learned_mode(&self) -> bool { self.frozen_learned.is_some() }

    pub fn cancel(&mut self) {
        if let Some(capture) = self.capture.take() {
            native::retire(move || drop(capture));
        }
        *self = Self::default();
    }

    pub fn practice_review(&mut self, agent: &Path, saved: &Draft, draft: &Draft) -> Result<(), String> {
        self.cancel();
        self.practice = true;
        self.frozen = Some(draft.clone());
        let directory = review_directory_in(None)?;
        let trace = directory.path().join("practice.replay");
        let times = [0, 4000, 8000, 73000, 77000];
        let mut file = private_output(&trace)?;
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
            saved: evaluate(saved, times, &replay(agent, directory.path(), &trace, saved, None)?)?,
            draft: evaluate(draft, times, &replay(agent, directory.path(), &trace, draft, None)?)?,
        });
        self.message = "Synthetic review only. Approval requires a new live verification session.".into();
        Ok(())
    }

    pub fn start(&mut self, agent: &Path, source: Source, draft: Draft) -> Result<(), String> {
        self.start_capture(agent, source, draft, None)
    }

    pub fn start_learned(&mut self, agent: &Path, source: Source, draft: Draft,
                         learned: crate::posture_holdout::FrozenPosture) -> Result<(), String> {
        if source.verified.is_none() {
            return Err("Validate the bridge and choose Use this bridge before a learned holdout.".into());
        }
        self.start_capture(agent, source, draft, Some(std::sync::Arc::new(learned)))
    }

    fn start_capture(&mut self, agent: &Path, source: Source, draft: Draft,
                     learned: Option<std::sync::Arc<crate::posture_holdout::FrozenPosture>>) -> Result<(), String> {
        if native::simulation_active() { return Err("Live capture is unavailable in simulation.".into()); }
        self.cancel();
        if !source.concrete() { return Err("Select a specific bridge in Devices before verification.".into()); }
        if let Some(error) = freeze_budget_error(&draft) { return Err(error); }
        self.source = Some(source);
        self.frozen = Some(draft);
        self.frozen_learned = learned;
        self.pending = Some((agent.to_owned(), Instant::now() + Duration::from_secs(3)));
        self.message = "Closing preview before recording. Stay seated.".into();
        Ok(())
    }

    pub fn pending(&self) -> bool { self.pending.is_some() }

    pub fn handoff(&mut self, agent: &Path, source: &Source, draft: Option<&Draft>, unchanged: bool) {
        let Some((expected, deadline)) = &self.pending else { return };
        let result = if expected != agent || self.source.as_ref() != Some(source)
            || self.frozen.as_ref() != draft || !unchanged || native::simulation_active()
        {
            Err("The draft or bridge changed. Reconnect preview and verify again.".into())
        } else if Instant::now() >= *deadline {
            Err("Preview could not close in time. Check the connection and retry.".into())
        } else if native::retiring() {
            return;
        } else {
            self.pending = None;
            self.launch_recorder(agent, source)
        };
        if let Err(error) = result {
            self.cancel();
            self.message = error;
        }
    }

    fn launch_recorder(&mut self, agent: &Path, source: &Source) -> Result<(), String> {
        native::serial_ready()?;
        // Keep the acquisition on an anonymous handle until the recorder finishes.
        let recording = tempfile::tempfile().map_err(|e| e.to_string())?;
        let output = recording.try_clone().map_err(|e| e.to_string())?;
        let mut command = native::command(agent);
        let needs_proof = self.learned_mode();
        if needs_proof {
            if !cfg!(windows) { return Err("Bridge-verified learned capture is unavailable on this platform build.".into()); }
            let (board, firmware) = source.verified.as_ref().ok_or("Validate the bridge first.")?;
            command.arg("record-verified").arg(&source.port).arg(board).arg(firmware);
        } else {
            command.arg("record").arg(&source.port);
        }
        #[cfg(test)]
        if std::env::current_exe().as_deref().ok() == Some(agent) {
            assert_eq!(command.get_args().next().unwrap(), if needs_proof { "record-verified" } else { "record" });
            command = native::command(agent);
            command.args(["--exact", "fake_recorder_no_devices"]);
        }
        let child = command.stdout(output).stdin(Stdio::piped()).stderr(Stdio::null())
            .spawn().map_err(|e| format!("Cannot start continuous radar capture. {e}"))?;
        let started = Instant::now();
        self.capture = Some(Capture { child, recording, phase: 0, since: (!needs_proof).then_some(started), started, finishing: false });
        self.message = if needs_proof {
            "Checking the opened bridge and fresh radar reports. Stay seated; the timer will start after verification."
        } else { "Recording a fresh session." }.into();
        Ok(())
    }

    pub fn phase(&self, now: Instant) -> Option<(usize, Duration, bool)> {
        let capture = self.capture.as_ref()?;
        let draft = self.frozen.as_ref()?;
        let total = hold_ms(draft, capture.phase);
        Some((capture.phase, Duration::from_millis(total)
            .saturating_sub(now.saturating_duration_since(capture.since?)), capture.finishing))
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
            capture.since = Some(Instant::now());
        }
        Ok(())
    }

    pub fn poll(&mut self, agent: &Path, saved: Option<&Draft>) {
        if let Some(capture) = self.capture.as_mut().filter(|capture| capture.since.is_none()) {
            let now = Instant::now();
            // Do not seek or read the native writer's shared file offset.
            let admitted = capture.recording.metadata().ok().is_some_and(|m| m.len() > 0);
            if now.saturating_duration_since(capture.started) >= Duration::from_secs(3) {
                self.cancel();
                self.message = "Could not verify the selected bridge and fresh radar reports. Revalidate the board and retry.".into();
                return;
            }
            if admitted {
                capture.since = Some(now);
                self.message = "Verified live recording in progress.".into();
            }
        }
        // The operator cannot press a desk button while away.
        if matches!(self.phase(Instant::now()), Some((2..=4, left, false)) if left.is_zero()) {
            if let Err(error) = self.advance() {
                self.cancel();
                self.message = error;
                return;
            }
        }
        if let Some(receiver) = &self.checking {
            let result = match receiver.results.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("The review worker ended before returning a result.".into()),
            };
            self.checking = None;
            match result {
                Ok(ReviewOutcome::Legacy(review)) => {
                    self.message = if review.passed() {
                        "Verification passed. Review the evidence and explicitly accept this draft.".into()
                    } else {
                        "Verification did not pass. Check the phase results below, adjust the draft or repeat with fresh data.".into()
                    };
                    self.review = Some(review);
                }
                Ok(ReviewOutcome::Learned(review)) => {
                    self.message = if review.continuous_match() {
                        "This holdout matched the frozen learned draft. Check native support to see whether it can be applied."
                    } else {
                        "The learned draft did not pass this independent recording. Review the evidence and repeat."
                    }.into();
                    // This branch is reachable only from the owned native recorder
                    // after successful termination with operator completion. Replay,
                    // imports and fixture paths never construct this worker result.
                    self.learned_live_pass = review.continuous_match() && !self.practice
                        && self.frozen_learned.is_some()
                        && self.source.as_ref().is_some_and(|s| s.concrete() && s.verified.is_some());
                    self.learned_confirmed = false;
                    self.learned_review = Some(review);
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
            self.message = if capture.since.is_none() {
                "The recorder could not confirm the opened bridge and a fresh radar report. Validate the bridge and retry."
            } else {
                "Capture ended early. Check USB data, release the port, and retry a fresh session."
            }.into();
            return;
        }
        let (Some(draft), Some(saved)) = (self.frozen.clone(), saved.cloned()) else { return; };
        let learned = self.frozen_learned.clone();
        let agent = agent.to_owned();
        let (send, receiver) = mpsc::channel();
        let (stop, cancelled) = mpsc::channel();
        match std::thread::Builder::new().name("pressense-validation".into()).spawn(move || {
            let result = if let Some(learned) = learned {
                review_learned(&mut capture.recording, &learned, &cancelled).map(ReviewOutcome::Learned)
            } else {
                review(&agent, &mut capture.recording, &saved, &draft, Some(&cancelled)).map(ReviewOutcome::Legacy)
            };
            let _ = send.send(result);
        }) {
            Ok(thread) => {
                self.checking = Some(ReviewWorker { results: receiver, stop, thread: Some(thread) });
                self.message = if self.learned_mode() {
                    "Checking each posture and timing against the new recording."
                } else {
                    "Checking saved and draft profiles against the same recording."
                }.into();
            }
            Err(error) => self.message = format!("Cannot start replay review. {error}"),
        }
    }

    pub fn check_source(&mut self, current: &Source) {
        if self.source.as_ref().is_some_and(|previous| previous != current) {
            self.cancel();
            self.message = "Bridge or firmware changed. Verify the draft again on the selected bridge.".into();
        }
    }

    pub fn can_confirm_learned(&self, draft: &Draft, current: &Source) -> bool {
        !self.active() && !self.practice && !native::simulation_active()
            && current.concrete() && current.verified.is_some() && self.source.as_ref() == Some(current)
            && self.frozen.as_ref() == Some(draft) && self.learned_live_pass
            && self.frozen_learned.is_some()
            && self.learned_review.as_ref().is_some_and(crate::posture_holdout::Score::continuous_match)
    }

    pub fn learned_support(&self, route: &native::LearnedDisplayRoute) -> Option<bool> {
        self.learned_display.as_ref().filter(|selection| &selection.route == route)
            .and(self.learned_supported)
    }

    pub fn learned_selection(&self, route: &native::LearnedDisplayRoute) -> Option<native::LearnedDisplaySelection> {
        (self.learned_support(route) == Some(true)).then(|| self.learned_display.clone()).flatten()
    }
    pub fn mark_learned_unsupported(&mut self) {
        self.learned_supported = Some(false);
        self.learned_confirmed = false;
    }


    pub fn clear_learned_confirmation(&mut self) { self.learned_confirmed = false; }

    pub fn learned_confirmed(&self) -> bool { self.learned_confirmed }

    pub fn check_learned_support(&mut self, agent: &Path, profile: &str, draft: &Draft,
                                 baseline: Option<&Draft>, source: &Source,
                                 route: &native::LearnedDisplayRoute) -> Result<(), String> {
        self.learned_confirmed = false;
        self.learned_supported = None;
        self.learned_display = None;
        if !self.can_confirm_learned(draft, source) {
            return Err("A fresh passing learned holdout on this exact bridge is required before checking native support.".into());
        }
        let frozen = self.frozen_learned.as_ref().ok_or("Missing frozen learned draft.")?;
        let profile = frozen.write_profile(profile, draft, baseline, source)?;
        if profile.len() > 8192 { return Err("The edited profile exceeds its size limit.".into()); }
        let selection = route.capture()?;
        let outcome = native::with_profile(&profile, |file| native::learned_capability(agent, file, &source.port, &selection));
        self.learned_supported = Some(outcome.is_ok());
        self.learned_display = Some(selection);
        outcome
    }

    #[cfg(test)]
    pub(crate) fn fixture_learned_review(frozen: crate::posture_holdout::FrozenPosture,
        review: crate::posture_holdout::Score, draft: Draft, source: Source, inject_origin: bool,
    ) -> Self {
        Self { frozen: Some(draft), frozen_learned: Some(std::sync::Arc::new(frozen)),
               learned_review: Some(review), source: Some(source), learned_live_pass: inject_origin, ..Default::default() }
    }

    // Separate explicit consent; accepting legacy evidence must never authorize
    // a different classifier. The resulting approval is in-memory and one-shot.
    pub fn confirm_learned(&mut self, draft: &Draft, current: &Source) -> bool {
        self.learned_confirmed = self.can_confirm_learned(draft, current);
        self.learned_confirmed
    }

    pub fn consume_learned(&mut self, draft: Option<&Draft>, current: &Source)
        -> Result<std::sync::Arc<crate::posture_holdout::FrozenPosture>, String>
    {
        // An attempt spends consent even when preflight, validation, or save
        // fails. Never silently reuse consent after a route change or failed I/O.
        let confirmed = std::mem::take(&mut self.learned_confirmed);
        if self.source.as_ref().is_some_and(|source| source != current)
            || self.frozen.as_ref().is_some_and(|frozen| Some(frozen) != draft)
        {
            self.cancel();
            return Err("The bridge or draft changed. Verify the learned draft again.".into());
        }
        if !confirmed || !draft.is_some_and(|draft| self.can_confirm_learned(draft, current)) {
            return Err("Complete and explicitly accept fresh verification of this exact learned draft and bridge.".into());
        }
        self.frozen_learned.clone().ok_or("Missing frozen learned draft.".into())
    }

    pub fn approves(&self, draft: &Draft, current: &Source) -> bool {
        !self.learned_mode() && current.concrete() && self.source.as_ref() == Some(current) && !self.practice && self.accepted && self.frozen.as_ref() == Some(draft)
            && self.review.as_ref().is_some_and(Review::passed)
    }
}

fn grace(profile: &Draft, phase: usize) -> u64 {
    // A label is an operator timestamp. The next qualifying report may arrive later.
    let boundary = profile.stale.min(500);
    match phase {
        0 => profile.stale,
        1 => 0,
        2 => profile.absence.saturating_add(boundary),
        _ => profile.return_delay.saturating_add(boundary),
    }
}

fn bounded(path: &Path, max: u64) -> Result<String, String> {
    let mut text = String::new();
    File::open(path).and_then(|file| file.take(max + 1).read_to_string(&mut text))
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > max { return Err("Verification recording exceeded its size limit.".into()); }
    Ok(text)
}

fn bounds(capture: &str) -> Result<[u64; 7], String> {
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
    let result: [u64; 7] = starts.try_into().map_err(|_| "Verification needs all four posture labels.")?;
    if result[0] != 0 || !result.windows(2).all(|pair| pair[0] < pair[1]) {
        return Err("Verification phase timestamps are incomplete.".into());
    }
    for index in [2, 4] {
        if !(MOVE_MS - 500..=MOVE_MS + 1500).contains(&(result[index + 1] - result[index])) {
            return Err("Movement countdown interrupted. Retry with Tune open.".into());
        }
    }
    Ok(result)
}

fn evaluate(profile: &Draft, times: [u64; 5], transitions: &str) -> Result<[PhaseScore; 4], String> {
    score(profile, times, [times[2], times[3]], transitions)
}

fn score(profile: &Draft, times: [u64; 5], moves: [u64; 2], transitions: &str) -> Result<[PhaseScore; 4], String> {
    let mut sequence = vec![(0, State::Unknown)];
    let mut last_row = None;
    let mut previous = None;
    let mut finished = false;
    for line in transitions.lines() {
        let invalid = || "Malformed or incomplete native replay. Retry verification.".to_string();
        let (time, row) = line.split_once(' ').ok_or_else(invalid)?;
        let stamp = time.parse::<u64>().map_err(|_| invalid())?;
        if finished || time != stamp.to_string() || stamp > times[4] ||
            last_row.is_some_and(|at| stamp < at) { return Err(invalid()); }
        last_row = Some(stamp);
        // MockDisplay can report a shade at the same instant as a state change.
        if let Some(shade) = row.strip_prefix("shade=") {
            let valid = |s: &str, max| s.parse::<u16>().is_ok_and(|v| v <= max && v.to_string() == s);
            let (opacity, coverage) = shade.split_once(" coverage=").unwrap_or((shade, "1000"));
            if !valid(opacity, 100) || !valid(coverage, 1000) { return Err(invalid()); }
            continue;
        }
        let state = match row {
            "state=present reason=motion" | "state=present reason=still" |
            "state=present reason=source present" => State::Present,
            "state=pending reason=no-evidence" => State::Pending,
            "state=away reason=absence" => State::Away,
            "state=unknown reason=stale" | "state=unknown reason=disconnected" |
            "state=unknown reason=connected" | "state=unknown reason=paused" |
            "state=unknown reason=resumed" | "state=unknown reason=reloaded" |
            "state=unknown reason=display-changed" => State::Unknown,
            "state=unknown reason=finished" if stamp == times[4] => {
                finished = true;
                continue;
            }
            _ => return Err(invalid()),
        };
        // One serial read can produce several ordered transitions at the
        // same ms. The last owns the following interval. No invented ticks.
        if let Some((at, prior)) = previous {
            if prior == state || (at == stamp && prior == State::Unknown) {
                return Err(invalid());
            }
            if at == stamp && sequence.last().is_some_and(|&(t, _)| t == stamp) {
                sequence.pop();
            }
        }
        previous = Some((stamp, state));
        if sequence.last().is_none_or(|&(_, prior)| prior != state) {
            sequence.push((stamp, state));
        }
    }
    if !finished && sequence.last().is_some_and(|&(_, state)| state != State::Unknown) {
        return Err("Missing final replay state. Retry verification.".into());
    }
    sequence.push((times[4], State::Unknown));
    Ok(std::array::from_fn(|index| {
        let start = times[index];
        let end = match index { 1 => moves[0], 2 => moves[1], _ => times[index + 1] };
        let earliest = match index { 2 => moves[0], 3 => moves[1], _ => start };
        let settle = start.saturating_add(grace(profile, index));
        let expected = if index == 2 { State::Away } else { State::Present };
        let mut result = PhaseScore { duration: end - start, ..Default::default() };
        let mut steady_wrong = 0;
        for window in sequence.windows(2) {
            let (at, state) = window[0];
            // Count missing transport evidence even during unscored movement.
            if state == State::Unknown && earliest < start && at < start && window[1].0 > earliest {
                result.unavailable += start.min(window[1].0) - earliest.max(at);
            }
            let low = start.max(at);
            let high = end.min(window[1].0);
            if low >= high { continue; }
            let elapsed = high - low;
            match state {
                State::Unknown => result.unavailable += elapsed,
                State::Pending => result.pending += elapsed,
                value if value == expected => {
                    result.matching += elapsed;
                    if at >= earliest && result.confirmation.is_none() {
                        result.during_move = at < start;
                        result.confirmation = Some(at.saturating_sub(start));
                    }
                }
                _ => result.wrong += elapsed,
            }
            if state != expected {
                // A blip during grace does not establish the final stable onset.
                result.confirmation = None;
                result.during_move = false;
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

fn await_replay(child: &mut Child, stop: Option<&Receiver<()>>, limit: Duration) -> Result<bool, String> {
    let started = Instant::now();
    let error = loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) => (),
            Err(e) => break format!("Could not check native replay. {e}"),
        }
        let remaining = limit.saturating_sub(started.elapsed());
        if remaining.is_zero() { break "Verification replay timed out. Retry verification.".into(); }
        let delay = remaining.min(Duration::from_millis(20));
        if let Some(stop) = stop {
            if !matches!(stop.recv_timeout(delay), Err(mpsc::RecvTimeoutError::Timeout)) {
                break "Verification cancelled.".into();
            }
        } else {
            std::thread::sleep(delay);
        }
    };
    let _ = child.kill();
    child.wait().map_err(|e| format!("Could not reap verification helper. {e}"))?;
    Err(error)
}

fn replay(agent: &Path, directory: &Path, trace: &Path, profile: &Draft, stop: Option<&Receiver<()>>) -> Result<String, String> {
    // Each side of the comparison writes new files, never reopened paths.
    let run = review_directory_in(Some(directory))?;
    let directory = run.path();
    let profile_path: PathBuf = directory.join("replay.conf");
    let output_path = directory.join("states.txt");
    private_output(&profile_path)?.write_all(profile.preview_profile().as_bytes()).map_err(|e| e.to_string())?;
    let output = private_output(&output_path)?;
    if stop.is_some_and(|rx| !matches!(rx.try_recv(), Err(TryRecvError::Empty))) {
        return Err("Verification cancelled.".into());
    }
    let mut child = native::command(agent).arg("replay").arg(trace).arg(profile_path)
        .stdin(Stdio::null()).stdout(output).stderr(Stdio::null())
        .spawn().map_err(|e| e.to_string())?;
    let success = await_replay(&mut child, stop, Duration::from_secs(15))?;
    if !success { return Err("Native replay rejected the captured session or frozen settings.".into()); }
    bounded(&output_path, MAX_CAPTURE)
}

pub(crate) fn review_learned(recording: &mut File, learned: &crate::posture_holdout::FrozenPosture,
                  stop: &Receiver<()>) -> Result<crate::posture_holdout::Score, String> {
    if !matches!(stop.try_recv(), Err(TryRecvError::Empty)) { return Err("Verification cancelled.".into()); }
    recording.rewind().map_err(|e| e.to_string())?;
    let mut capture = String::new();
    recording.take(MAX_CAPTURE + 1).read_to_string(&mut capture).map_err(|e| e.to_string())?;
    if capture.len() as u64 > MAX_CAPTURE { return Err("Recording exceeds the verification limit.".into()); }
    bounds(&capture)?; // Same production movement, startup and terminal checks as legacy.
    // Work stays within the owned review worker and bounded raw memory. This
    // learned route writes no trace/profile files and starts no replay child.
    let result = learned.review(&capture).map_err(|error| error.description().to_string());
    if !matches!(stop.try_recv(), Err(TryRecvError::Empty)) { return Err("Verification cancelled.".into()); }
    result
}

fn review(agent: &Path, recording: &mut File, saved: &Draft, draft: &Draft, stop: Option<&Receiver<()>>) -> Result<Review, String> {
    recording.rewind().map_err(|e| e.to_string())?;
    let mut capture = String::new();
    recording.take(MAX_CAPTURE + 1).read_to_string(&mut capture).map_err(|e| e.to_string())?;
    if capture.len() as u64 > MAX_CAPTURE { return Err("Recording exceeds the verification limit.".into()); }
    let times = bounds(&capture)?;
    let directory = review_directory_in(None)?;
    let trace = directory.path().join("holdout.replay");
    private_output(&trace)?.write_all(capture.as_bytes()).map_err(|e| e.to_string())?;
    let check = |profile: &Draft| {
        let states = replay(agent, directory.path(), &trace, profile, stop)?;
        if bounded(&trace, MAX_CAPTURE)? != capture {
            return Err("Recording changed during verification. Start a fresh session.".into());
        }
        score(profile, [times[0], times[1], times[3], times[5], times[6]], [times[2], times[4]], &states)
    };
    let draft_result = check(draft)?;
    let saved_result = check(saved)?;
    Ok(Review { draft: draft_result, saved: saved_result })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn recorder_handoff_waits_for_exclusive_release() {
        let agent = std::env::current_exe().unwrap();
        if std::env::var_os("PRESSENSE_TEST_RECORDER_HANDOFF").is_none() {
            let output = std::process::Command::new(&agent)
                .env("PRESSENSE_TEST_RECORDER_HANDOFF", "1")
                .args(["--exact", "validation::tests::recorder_handoff_waits_for_exclusive_release"])
                .output().unwrap();
            let log = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success() && log.contains("1 passed"), "{log}");
            return;
        }
        let source = Source { port: "fixture".into(), verified: Some(("board".into(), "test".into())) };
        let mut v = Validation::default();
        let wait = || {
            let limit = Instant::now() + Duration::from_secs(3);
            while native::retiring() {
                assert!(Instant::now() < limit);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        for verified in [false, true] {
            let (model, _, draft) = crate::posture_holdout::tests::learned_profile_fixture();
            let (release, old) = mpsc::channel::<()>();
            native::retire(move || { let _ = old.recv_timeout(Duration::from_secs(3)); });
            if verified {
                v.start_learned(&agent, source.clone(), draft.clone(), model).unwrap();
            } else {
                v.start(&agent, source.clone(), draft.clone()).unwrap();
            }
            v.handoff(&agent, &source, Some(&draft), true);
            assert!(v.pending() && v.phase(Instant::now()).is_none() && v.capture.is_none());
            drop(release);
            wait();
            let earliest = Instant::now();
            v.handoff(&agent, &source, Some(&draft), true);
            let c = v.capture.as_ref().unwrap();
            assert!(c.started >= earliest && c.since.is_some() != verified);
            v.cancel();
            wait();
            for case in 0..5 {
                v.start(&agent, source.clone(), draft.clone()).unwrap();
                match case {
                    0 => v.cancel(),
                    1 => v.pending.as_mut().unwrap().1 = Instant::now(),
                    2 => v.check_source(&Source::default()),
                    3 => v.frozen.as_mut().unwrap().stale += 1,
                    _ => (),
                }
                v.handoff(&agent, &source, Some(&draft), case != 4);
                assert!(!v.active() && v.capture.is_none());
            }
        }
    }
    #[test]
    fn read_only_learned_review_cannot_authorize_legacy_apply_even_with_a_passing_score() {
        use crate::calibrated_model::{CalibratedModel, ModelRow, Timing};
        let rows: [Vec<ModelRow>; 4] = std::array::from_fn(|pose|
            (0..16).map(|n| {
                let mut energies = [0; 18];
                energies[1] = [10, 30, 1, 70][pose];
                energies[12] = [68, 38, 2, 80][pose];
                ModelRow { timestamp: 8000 * pose as u64 + 400 * n,
                    sequence: 16 * pose as u64 + n, epoch: 42, energies }
            }).collect());
        let stages = rows.each_ref().map(Vec::as_slice);
        let model = CalibratedModel::fit(stages).unwrap().model;
        let timing = Timing { away_ms: 500, return_ms: 80, posture_ms: 250,
            stale_ms: 900, return_indication_ms: 1500 };
        let learned = crate::posture_holdout::FrozenPosture::new(model, timing, 42, stages).unwrap();
        let draft = Draft::load("");
        let source = Source { port: "verified-port".into(), verified: Some(("esp32s3".into(), "1".into())) };
        let passing = || std::array::from_fn(|_| PhaseScore { passed: true, ..Default::default() });
        let mut review = Validation { source: Some(source.clone()), frozen: Some(draft.clone()), accepted: true,
            review: Some(Review { saved: passing(), draft: passing() }),
            frozen_learned: Some(std::sync::Arc::new(learned)), ..Default::default() };
        assert!(!review.approves(&draft, &source));
        review.check_source(&Source { port: "changed".into(), ..source.clone() });
        assert!(!review.learned_mode() && !review.approves(&draft, &source));
    }



    #[test]
    fn learned_approval_pins_live_origin_draft_and_route_before_atomic_profile_save() {
        let (learned, score, draft) = crate::posture_holdout::tests::learned_profile_fixture();
        let source = Source { port: "COM9".into(), verified: Some(("esp32s3".into(), "0.2.0-alpha.13".into())) };
        let other = Source { port: "COM11".into(), ..source.clone() };
        let other_version = Source { verified: Some(("esp32s3".into(), "0.2.0-alpha.14".into())), ..source.clone() };
        let changed = Draft { stale: draft.stale + 1, ..draft.clone() };
        let dir = tempfile::tempdir().unwrap();
        let paths = native::Paths::new(dir.path().join("unused"), dir.path().join("profile"), true);
        std::fs::create_dir(&paths.root).unwrap();
        let original = "# preserved\r\naway_action=os_idle\r\ncalibration_v1_sit=old # retain note\r\n";
        std::fs::write(&paths.profile, original).unwrap();
        let mut tune = crate::tuning::Tuning::default();
        tune.load(&paths).unwrap();
        tune.draft = Some(draft.clone());
        tune.validation = Validation {
            source: Some(source.clone()), frozen: Some(draft.clone()), accepted: true,
            frozen_learned: Some(std::sync::Arc::new(learned)), learned_review: Some(score), ..Default::default()
        };
        // A passing score loaded from a replay is not a live origin or consent.
        assert!(!tune.validation.confirm_learned(&draft, &source));
        assert!(tune.apply_learned_with(&paths, &source, |_, _| panic!("would validate unapproved profile")).is_err());
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), original);
        // Inject only the proven-origin bit for this pure transaction fixture.
        tune.validation.learned_live_pass = true;
        assert!(!tune.validation.confirm_learned(&draft, &other));
        assert!(!tune.validation.confirm_learned(&draft, &other_version));
        assert!(!tune.validation.confirm_learned(&changed, &source));
        assert!(!tune.validation.approves(&draft, &source));
        assert!(tune.validation.confirm_learned(&draft, &source));
        assert!(tune.apply_learned_with(&paths, &other, |_, _| panic!("would validate a wrong port")).is_err());
        assert!(!tune.validation.confirm_learned(&draft, &source), "a changed route requires a new capture");
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), original);

        let (next, next_score, _) = crate::posture_holdout::tests::learned_profile_fixture();
        tune.validation = Validation {
            source: Some(source.clone()), frozen: Some(draft.clone()), learned_live_pass: true,
            frozen_learned: Some(std::sync::Arc::new(next)), learned_review: Some(next_score), ..Default::default()
        };
        let no_retry = |tune: &mut crate::tuning::Tuning, expected: &str| {
            assert!(tune.apply_learned_with(&paths, &source, |_, _| panic!("retry must not validate without renewed consent")).is_err());
            assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), expected);
        };
        assert!(tune.validation.confirm_learned(&draft, &source));
        assert!(tune.apply_learned(&paths, &source, &native::LearnedDisplayRoute::Display("display".into())).is_err(), "an absent capability returns no authorization");
        no_retry(&mut tune, original);

        let concurrent = format!("{original}# another settings screen\r\n");
        std::fs::write(&paths.profile, &concurrent).unwrap();
        assert!(tune.validation.confirm_learned(&draft, &source));
        assert!(tune.apply_learned_with(&paths, &source, |_, _| Ok(())).unwrap_err().contains("Another settings screen"));
        no_retry(&mut tune, &concurrent);
        std::fs::write(&paths.profile, original).unwrap();

        let held = native::profile_writer(&paths).unwrap();
        assert!(tune.validation.confirm_learned(&draft, &source));
        assert!(tune.apply_learned_with(&paths, &source, |_, _| Ok(())).is_err());
        drop(held);
        no_retry(&mut tune, original);

        std::fs::remove_file(&paths.profile).unwrap();
        std::fs::create_dir(&paths.profile).unwrap();
        assert!(tune.validation.confirm_learned(&draft, &source));
        assert!(tune.apply_learned_with(&paths, &source, |_, _| Ok(())).is_err());
        assert!(paths.profile.is_dir());
        std::fs::remove_dir(&paths.profile).unwrap();
        std::fs::write(&paths.profile, original).unwrap();
        no_retry(&mut tune, original);

        assert!(tune.validation.confirm_learned(&draft, &source));
        let committed = tune.apply_learned_with(&paths, &source, |staged, port| {
            assert_eq!(port, source.port);
            let written = std::fs::read_to_string(staged).unwrap();
            assert!(written.contains("# preserved\r\naway_action=os_idle\r\n# retain note\r\n"));
            for setting in ["calibration_v1_approval=guided-holdout-v1", "calibration_v1_port=COM9",
                "calibration_v1_board=esp32s3", "calibration_v1_firmware=0.2.0-alpha.13",
                "calibration_v1_timing=1000,100,350"] {
                assert!(written.lines().any(|line| line == setting), "{setting}");
            }
            assert_eq!(written.lines().filter(|line| line.starts_with("calibration_v1_")).count(), 10);
            assert_eq!(written.lines().filter(|line| line.starts_with("calibration_v1_sit=")).count(), 1);
            assert!(written.lines().all(|line| line.len() <= 256));
            assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), original);
            Ok(())
        }).unwrap();
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), committed);
        assert!(tune.apply_learned_with(&paths, &source, |_, _| panic!("consent must be consumed")).is_err());

        // A populated but valid input profile can leave too little headroom
        // for the learned fields. Even this preflight refusal consumes consent.
        let almost_full = format!("{original}# {}\r\n", "x".repeat(7600));
        std::fs::write(&paths.profile, &almost_full).unwrap();
        tune.load(&paths).unwrap();
        tune.draft = Some(draft.clone());
        let (frozen, score, _) = crate::posture_holdout::tests::learned_profile_fixture();
        tune.validation = Validation {
            source: Some(source.clone()), frozen: Some(draft.clone()), learned_live_pass: true,
            frozen_learned: Some(std::sync::Arc::new(frozen)), learned_review: Some(score), ..Default::default()
        };
        assert!(tune.validation.confirm_learned(&draft, &source));
        let error = tune.apply_learned_with(&paths, &source, |_, _| panic!("over-budget serialization was passed to native")).unwrap_err();
        assert!(error.contains("size limit"));
        no_retry(&mut tune, &almost_full);
    }

    #[test]
    fn guided_freeze_checks_the_full_timing_budget_before_opening_recorder() {
        let mut draft = Draft::load("");
        draft.stale = 900;
        draft.return_delay = 80;
        let non_away = 20_000 + 900 + 80 + 2 * 500;
        let limit = RECORDER_LIMIT_MS - OPERATOR_MARGIN_MS - non_away;
        draft.absence = limit - 1;
        assert!(freeze_budget_error(&draft).is_none());
        for requested in [limit, limit + 1, 3_600_000] {
            draft.absence = requested;
            let error = freeze_budget_error(&draft).unwrap();
            assert!(error.contains("30-minute") && error.contains(&(limit - 1).to_string()));
            assert_eq!(draft.absence, requested);
        }
    }

    #[test]
    #[cfg(unix)]
    fn review_workspace_is_private_from_creation_and_never_clobbers() {
        use std::os::unix::fs::PermissionsExt;
        let directory = review_directory_in(None).unwrap();
        assert_eq!(directory.path().metadata().unwrap().permissions().mode() & 0o777, 0o700);
        let path = directory.path().join("practice.replay");
        private_output(&path).unwrap().write_all(b"fixture").unwrap();
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert!(private_output(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"fixture");
        drop(directory);
        assert!(!path.exists());
    }

    #[test]
    #[cfg(unix)]
    fn validation_cancel_deactivates_immediately_and_reaps_replay_in_background() {
        let mut child = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let (stop, rx) = mpsc::channel();
        let (_tx, results) = mpsc::channel();
        let (done, receipt) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let result = await_replay(&mut child, Some(&rx), Duration::from_secs(5));
            done.send((result, child.try_wait().unwrap().is_some())).unwrap();
        });
        let mut validation = Validation {
            checking: Some(ReviewWorker { results, stop, thread: Some(thread) }),
            ..Default::default()
        };
        validation.cancel();
        assert!(!validation.active());
        let (result, exited) = receipt.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(exited && result.unwrap_err().contains("cancelled"));
    }

    #[test]
    fn validation_cancel_acknowledges_before_replay_retirement_finishes() {
        let (stop, cancelled) = mpsc::channel();
        let (_result, results) = mpsc::channel();
        let (ready, worker_ready) = mpsc::channel();
        let (gate, may_finish) = mpsc::channel::<()>();
        let (retired, worker_retired) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _ = ready.send(());
            let stopped = cancelled.recv_timeout(Duration::from_secs(2)).is_ok();
            let _ = may_finish.recv();
            let _ = retired.send(stopped);
        });
        let mut validation = Validation {
            checking: Some(ReviewWorker { results, stop, thread: Some(worker) }),
            ..Default::default()
        };
        let started = worker_ready.recv_timeout(Duration::from_secs(2));
        let (acknowledge, acknowledged) = mpsc::channel();
        let cancellation = std::thread::spawn(move || {
            validation.cancel();
            let _ = acknowledge.send(!validation.active());
        });
        let immediate = acknowledged.recv_timeout(Duration::from_secs(2));
        let still_retiring = matches!(worker_retired.try_recv(), Err(mpsc::TryRecvError::Empty));
        // Always release the worker before assertions, including if cancel
        // incorrectly waits on its join handle.
        drop(gate);
        let delivered = worker_retired.recv_timeout(Duration::from_secs(2));
        cancellation.join().unwrap();
        assert!(started.is_ok());
        assert_eq!(immediate, Ok(true), "Cancel waited for the replay worker to exit");
        assert!(still_retiring);
        assert_eq!(delivered, Ok(true), "Replay worker did not receive cancellation");
    }

    #[test]
    #[cfg(unix)]
    fn cancelled_and_expired_replays_reap_the_owned_child() {
        for cancel in [false, true] {
            let mut child = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
            let (stop, rx) = mpsc::channel();
            let (send, results) = mpsc::channel();
            let thread = std::thread::spawn(move || {
                let limit = Duration::from_millis(if cancel { 5000 } else { 30 });
                let error = await_replay(&mut child, Some(&rx), limit).unwrap_err();
                assert!(child.try_wait().unwrap().is_some());
                let _ = send.send(Err(error));
                true
            });
            if cancel { stop.send(()).unwrap(); }
            let result: Result<Review, String> = results.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(result.err().unwrap().contains(if cancel { "cancelled" } else { "timed out" }));
            assert!(thread.join().unwrap());
        }
    }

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

        let stuck = evaluate(&draft, bounds, "100 state=present reason=motion\n9000 state=unknown reason=finished").unwrap();
        assert!(!stuck[2].passed && !stuck[3].passed);
        assert_eq!(stuck[2].wrong, 3000);
        let dropout = evaluate(&draft, bounds,
            &transitions.replace("7080 state=present", "6000 state=unknown reason=stale\n7080 state=present")).unwrap();
        assert!(!dropout[2].passed);
        assert_eq!(dropout[2].unavailable, 1000);

        let source = Source { port: "A".into(), verified: None };
        let validation = Validation { source: Some(source.clone()), frozen: Some(draft.clone()), accepted: true,
            review: Some(Review { draft: scores, saved: stuck }), ..Validation::default() };
        assert!(validation.approves(&draft, &source));
        draft.hysteresis += 1;
        assert!(!validation.approves(&draft, &source));
    }

    #[test]
    fn recorder_review_rejects_missing_or_reordered_phase_labels() {
        let complete = "# PresSense continuous holdout 1\n0 disconnect\n# label 0 sit\n10 connect\n# label 2000 lean\n# label 4000 depart\n# label 10000 away\n# label 13000 approach\n# label 19000 return\n21000 tick\n# end 21000\n";
        assert_eq!(bounds(complete).unwrap(), [0, 2000, 4000, 10000, 13000, 19000, 21000]);
        assert!(bounds(&complete.replace("10 connect", "10 connect\n30 disconnect\n31 connect")).is_err());
        assert!(bounds(&complete.replace("21000 tick", "8999 tick")).is_err());
        assert!(bounds(&complete.replace("19000 return", "7000 away")).is_err());
        assert!(bounds(&complete.replace("# end 21000", "")).is_err());
        assert!(bounds(&complete.replace("# label 0 sit", "# SYNTHETIC QA fixture\n# label 0 sit")).is_err());
    }

    #[test]
    fn confirmation_tracks_the_final_unbroken_run_at_phase_boundaries() {
        let mut p = Draft::load("");
        p.stale = 300;
        p.absence = 1000;
        p.return_delay = 80;
        let times = [0, 2000, 4000, 7000, 9000];
        let trace = "100 state=present reason=motion\n4000 state=pending reason=no-evidence\n5000 state=away reason=absence\n5050 state=present reason=motion\n5100 state=pending reason=no-evidence\n5300 state=away reason=absence\n7000 state=present reason=motion\n9000 state=unknown reason=finished";
        let score = evaluate(&p, times, trace).unwrap();
        assert!(score.iter().all(|s| s.passed));
        assert_eq!(score[2].confirmation, Some(1300));
        assert_eq!(score[3].confirmation, Some(0));
        assert!(!evaluate(&p, times, &trace.replace("5300", "5301")).unwrap()[2].passed);
        let blip = evaluate(&p, times, &trace.replace("5300 state=away reason=absence\n", "")).unwrap();
        assert!(!blip[2].passed && blip[2].confirmation.is_none());
        let gap = evaluate(&p, times, &trace.replace("5050 state=present reason=motion", "5050 state=unknown reason=stale")).unwrap();
        assert!(!gap[2].passed);
        assert_eq!(gap[2].unavailable, 50);
        assert!(!evaluate(&p, times, &trace.replace("9000 state=unknown reason=finished", "8500 state=unknown reason=stale")).unwrap()[3].passed);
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
        let capture = "# PresSense continuous holdout 1\n0 disconnect\n# label 0 sit\n10 connect\n# label 2000 lean\n# label 4000 depart\n# label 10000 away\n# label 13000 approach\n# label 19000 return\n21000 tick\n# end 21000\n";
        for invalid in [capture.repeat(2), capture.replace("# label 2000 lean\n", ""),
            capture.replace("2000 lean", "2000 away"), capture.replace("# end 21000", ""),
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
        let bridge = Source { port: "A".into(), verified: Some(("esp32s3".into(), "1.0.0".into())) };
        let other = Source { port: "B".into(), ..bridge.clone() };
        let reviewed = |identity: Source| Validation { source: Some(identity), frozen: Some(draft.clone()), accepted: true,
            review: Some(Review { saved: passing(), draft: passing() }), ..Default::default() };
        tune.validation = reviewed(bridge.clone());
        assert!(tune.apply(&paths, &bridge).is_err());
        tune.draft = Some(draft.clone());
        for changed in [other.clone(),
            Source { verified: Some(("esp32c3".into(), "1.0.0".into())), ..bridge.clone() },
            Source { verified: Some(("esp32s3".into(), "1.0.1".into())), ..bridge.clone() },
            Source { verified: None, ..bridge.clone() }] {
            tune.validation = reviewed(bridge.clone());
            assert!(tune.apply(&paths, &changed).is_err());
            assert_eq!(fs::read_to_string(&paths.profile).unwrap(), source);
            tune.validation.check_source(&changed);
            assert!(!tune.validation.approves(&draft, &bridge));
        }
        tune.validation = reviewed(other.clone());
        tune.validation.practice = true;
        assert!(tune.apply(&paths, &other).is_err());
        tune.validation.practice = false;
        let competing = native::profile_writer(&paths).unwrap();
        assert!(native::save_profile(&paths, &source).unwrap_err().contains("busy"));
        assert!(tune.apply(&paths, &other).unwrap_err().contains("busy"));
        fs::write(&paths.profile, "# concurrent settings").unwrap();
        drop(competing);
        assert!(tune.apply(&paths, &other).unwrap_err().contains("Another settings"));
        assert_eq!(fs::read_to_string(&paths.profile).unwrap(), "# concurrent settings");
        fs::write(&paths.profile, &source).unwrap();
        let original = paths.profile.clone();
        paths.profile = dir.path().join("missing").join("profile");
        assert!(tune.apply(&paths, &other).is_err());
        assert!(!paths.profile.exists());
        paths.profile = original;
        assert_eq!(fs::read_to_string(&paths.profile).unwrap(), source);
        assert!(tune.apply(&paths, &other).unwrap().contains("opacity=61"));
        let mut restarted = Tuning::default();
        restarted.load(&paths).unwrap();
        assert!(restarted.baseline.as_ref() == Some(&draft));
        assert!(!restarted.validation.approves(&draft, &other));
        assert_eq!(fs::read(&paths.prefs).unwrap(), b"{}");
    }

    #[test]
    fn serial_batches_obey_wire_order_and_half_open_intervals() {
        let p = Draft::load(include_str!("../../tests/fixtures/fast.conf"));
        let times = [0, 2000, 4000, 7000, 9000];
        let prefix = "100 state=present reason=motion\n";
        let end = "4000 state=pending reason=no-evidence\n5000 state=away reason=absence\n7100 state=present reason=motion\n9000 state=unknown reason=finished\n";
        let batch = "2600 state=pending reason=no-evidence\n2600 state=present reason=motion\n";
        let check = |rows: &str| evaluate(&p, times, &format!("{prefix}{rows}{end}"));
        let ok = check(batch).unwrap();
        assert!(ok.iter().all(|s| s.passed));
        assert_eq!((ok[1].matching, ok[1].pending, ok[1].confirmation), (2000, 0, None));
        let delayed = check(&batch.replace("2600 state=present", "2800 state=present")).unwrap();
        assert!(!delayed[1].passed);
        assert_eq!((delayed[1].matching, delayed[1].pending), (1800, 200));
        let wrong = check(&format!("{batch}2600 state=pending reason=no-evidence\n2800 state=present reason=motion\n")).unwrap();
        assert!(!wrong[1].passed && wrong[1].pending == 200);
        assert!(check(&batch.replace("2600 state=present", "2599 state=present")).is_err());
        assert!(check(&batch.replace("reason=no-evidence", "reason=")).is_err());
        assert!(check(&batch.replace("pending reason=no-evidence", "unknown reason=stale")).is_err());
        let gap = check("2600 state=unknown reason=stale\n2800 state=present reason=motion\n").unwrap();
        assert!(!gap[1].passed && gap[1].unavailable == 200);
    }

    #[test]
    fn moving_is_unscored_but_transport_must_remain_fresh() {
        let mut draft = Draft::load("");
        draft.absence = 1000;
        draft.stale = 400;
        let times = [0, 2000, 10000, 20000, 23000];
        let moves = [4000, 14000];
        let good = "100 state=present reason=motion\n8000 state=pending reason=no-evidence\n9000 shade=65 coverage=1000\n9000 state=away reason=absence\n17600 state=present reason=motion\n23000 state=unknown reason=finished\n";
        let result = score(&draft, times, moves, good).unwrap();
        assert!(result.iter().all(|s| s.passed));
        assert_eq!(result[1].duration, 2000);
        assert_eq!(result[2].duration, 4000);
        assert!(result[2].during_move && result[3].during_move);
        let late = good.replace("8000 state", "10000 state").replace("9000 ", "11000 ");
        assert_eq!(score(&draft, times, moves, &late).unwrap()[2].confirmation, Some(1000));
        for stamp in [6000, 16000] {
            let needle = if stamp == 6000 { "8000 state" } else { "17600 state" };
            let gap = good.replace(needle, &format!("{stamp} state=unknown reason=stale\n{needle}"));
            assert!(!score(&draft, times, moves, &gap).unwrap().iter().all(|s| s.passed));
        }
        for row in ["12000 state=present", "12000 state=present reason=", "12000 state=away reason=motion",
                    "12000 state=present reason=motion extra", "12000 shade=0 extra", "12000 unknown",
                    "8999 state=present reason=motion", "12000 state=unknown reason=finished", ""] {
            let bad = good.replace("17600 state", &format!("{row}\n17600 state"));
            assert!(score(&draft, times, moves, &bad).is_err(), "{row}");
        }
        assert!(score(&draft, times, moves, good.split("23000 ").next().unwrap()).is_err());
    }

    #[test]
    #[ignore = "requires PRESSENSE_TEST_AGENT pointing to the matching native executable"]
    fn synthetic_native_replay_with_two_movement_windows() {
        use std::io::Write;
        let agent = std::env::var_os("PRESSENSE_TEST_AGENT").unwrap();
        let mut draft = Draft::load(include_str!("../../tests/fixtures/fast.conf"));
        draft.absence = 1000;
        let sample = |offset: &str| include_str!("../../tests/fixtures/room.replay")
            .lines().find_map(|l| l.strip_prefix(offset)).unwrap();
        let (full, empty) = (sample("1510 "), sample("1800 "));
        let mut text = String::from("# PresSense continuous holdout 1\n0 disconnect\n# label 0 sit\n1 connect\n");
        for ms in (200..23000).step_by(200) {
            let label = match ms {
                2000 => "lean", 4000 => "depart", 10000 => "away",
                14000 => "approach", 20000 => "return", _ => "",
            };
            if !label.is_empty() { text.push_str(&format!("# label {ms} {label}\n")); }
            if ms == 2600 { text.push_str(&format!("{ms} {empty}\n")); }
            let frame = if (8000..17600).contains(&ms) { empty } else { full };
            text.push_str(&format!("{ms} {frame}\n"));
        }
        text.push_str("23000 tick\n# end 23000\n");
        // Test-only file descriptor. No UI import, persisted profile or acceptance.
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(text.as_bytes()).unwrap();
        let result = review(Path::new(&agent), &mut file, &draft, &draft, None).unwrap();
        assert!(result.passed(), "{:?}", result.draft);
        assert_eq!(result.draft[1].pending, 0);
        assert!(result.draft[2].during_move && result.draft[3].during_move);
        assert!(!Validation { review: Some(result), ..Default::default() }.approves(&draft, &Source::default()));
    }
}
