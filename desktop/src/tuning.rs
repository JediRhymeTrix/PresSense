#[cfg(any(test, all(windows, any(debug_assertions, pressense_transient))))]
#[path = "view_tune_pipe.rs"]
pub(crate) mod view_tune_pipe;
#[cfg(any(test, all(windows, any(debug_assertions, pressense_transient))))]
#[path = "view_tune_holdout.rs"]
pub(crate) mod view_tune_holdout;

#[cfg(any(test, all(windows, any(debug_assertions, pressense_transient))))]
#[path = "view_tune.rs"]
pub(crate) mod view_tune;

#[cfg(any(test, all(windows, any(debug_assertions, pressense_transient))))]
#[path = "tune_owner.rs"]
pub(crate) mod tune_owner;

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::{
    native::{self, Live, Paths, Preferences},
    telemetry::{Event, Frame, Link},
    tuning_model::Draft,
};

#[derive(Default)]
pub struct Tuning {
    pub draft: Option<Draft>,
    pub baseline: Option<Draft>,
    original: Option<Vec<u8>>,
    pub setup: crate::calibration::Setup,
    pub frame: Option<Frame>,
    pub validation: crate::validation::Validation,
    pub fit_offsets: [i32; 2],
    preview_link: Option<Link>,
    seen_frame: bool,
    pub fixture_view: bool,
    pub comparison: crate::comparison::Comparison,
    pub posture_preview: crate::posture_preview::PosturePreview,
    saved_posture: crate::saved_posture_preview::SavedPreview,
    last_sample: Option<Instant>,
    practice_start: Option<Instant>,
    local_cursor: usize,
    local_attached: bool,
    generation: Option<u64>,
    verified_preview: Option<crate::validation::Source>,
    live: Option<(PreviewLive, Option<tempfile::TempDir>, Draft)>,
    preview_wake: Option<egui::Context>,
}

struct PreviewLive {
    inbox: std::sync::Arc<std::sync::Mutex<crate::telemetry::Inbox>>,
    finished: std::sync::Arc<std::sync::atomic::AtomicBool>,
    stale: Duration,
    route: Preferences,
    _backend: PreviewBackend,
}

#[allow(dead_code)] // Backend value retains the exact owned lifecycle.
enum PreviewBackend {
    Legacy(Live),
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    Exact(view_tune_pipe::paired::OwnerPreview),
}

impl PreviewLive {
    fn launch_route(&self) -> &Preferences { &self.route }

    fn revoke_before_retiring(self, retire: impl FnOnce(Self)) {
        #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
        if let PreviewBackend::Exact(exact) = &self._backend { exact.revoke(); }
        retire(self);
    }
}

impl From<Live> for PreviewLive {
    fn from(live: Live) -> Self {
        Self { inbox: live.inbox.clone(), finished: live.finished.clone(), stale: live.stale,
            route: live.launch_route().clone(), _backend: PreviewBackend::Legacy(live) }
    }
}

pub(crate) struct PreparedPreview {
    live: Option<(PreviewLive, Option<tempfile::TempDir>, Draft)>,
    verified: Option<crate::validation::Source>,
    wake: egui::Context,
}

impl PreparedPreview {
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn start_exact(
        source: crate::setup_health_peer::SavedTuneSource, draft: Draft, ctx: &egui::Context, until: Instant,
        stop: std::sync::Arc<view_tune_pipe::paired::StopPortal>, guard: crate::alerts::PreviewGuard,
        receipt: impl FnOnce() -> Option<crate::view_tune_connection::PinnedSourceFiles> + Send + 'static,
    ) -> Result<Self, String> {
        let stale = Duration::from_millis(draft.stale);
        let route = Preferences { port: source.port().to_owned(), ..Default::default() };
        let verified = Some(source.evidence());
        let wake = ctx.clone();
        let transport = view_tune_pipe::paired::OwnerPreview::start(source, stale, until, stop, guard, receipt, move || wake.request_repaint())
            .map_err(|_| "Could not start the private verified tuning preview.")?;
        let live = PreviewLive { inbox: transport.inbox.clone(), finished: transport.finished.clone(),
            stale, route, _backend: PreviewBackend::Exact(transport) };
        Ok(Self { live: Some((live, None, draft)), verified, wake: ctx.clone() })
    }

    pub(crate) fn start(paths: &Paths, port: &str, ctx: &egui::Context,
        verified: Option<crate::validation::Source>, draft: Draft, admit: impl FnOnce() -> bool,
    ) -> Result<Self, String> {
        let folder = tempfile::tempdir().map_err(|error| error.to_string())?;
        let scratch = Paths::new(paths.agent.clone(), folder.path().to_owned(), true);
        std::fs::write(&scratch.profile, draft.preview_profile()).map_err(|error| error.to_string())?;
        let prefs = Preferences { port: port.into(), ..Default::default() };
        let stale = Duration::from_millis(draft.stale);
        let mut live = if let Some((board, firmware)) = verified.as_ref().and_then(|source| source.verified.as_ref()) {
            Live::start_verified_preview_checked(&scratch, &prefs, stale, ctx, board, firmware, admit)?
        } else {
            if !admit() { return Err("Tuning preview canceled before launch.".into()); }
            Live::start(&scratch, &prefs, stale, "Legacy preview only", ctx)?
        };
        if let Err(error) = live.view(true) {
            let wake = ctx.clone();
            native::retire_then(move || drop((live, folder)), move || wake.request_repaint());
            return Err(error);
        }
        Ok(Self { live: Some((live.into(), Some(folder), draft)), verified, wake: ctx.clone() })
    }
}

impl Drop for PreparedPreview {
    fn drop(&mut self) {
        if let Some((live, folder, draft)) = self.live.take() {
            let wake = self.wake.clone();
            live.revoke_before_retiring(move |live| {
                native::retire_then(move || drop((live, folder, draft)), move || wake.request_repaint());
            });
        }
    }
}

impl Tuning {
    pub fn load(&mut self, paths: &Paths) -> Result<(), String> {
        self.load_from_bytes(native::read(&paths.profile, 8192)?)
    }

    fn load_from_bytes(&mut self, original: Option<Vec<u8>>) -> Result<(), String> {
        let source = original.as_deref().unwrap_or(native::DEFAULT_PROFILE.as_bytes());
        let source = std::str::from_utf8(source).map_err(|e| e.to_string())?;
        let draft = Draft::load(source);
        self.saved_posture.load(source);
        self.validation.cancel();
        self.posture_preview.interrupt();
        self.setup.candidate_in_draft = false;
        self.original = original;
        self.baseline = Some(draft.clone());
        self.draft = Some(draft);
        Ok(())
    }

    pub fn report_age(&self, now: Instant) -> Option<Duration> {
        self.last_sample.map(|time| now.saturating_duration_since(time))
    }

    pub fn learned_capture_bound(&self, source: &crate::validation::Source) -> bool {
        self.live.is_some() && self.verified_preview.as_ref() == Some(source) && source.verified.is_some()
    }

    pub fn preview_label(&self) -> &'static str {
        if self.verified_preview.is_some() && !self.seen_frame {
            return "Verifying the live bridge before recording.";
        }
        if self.fixture_view { return "Synthetic fixture"; }
        if self.validation.active() { return "Independent verification · preview paused"; }
        match self.preview_link {
            Some(Link::Tracking) => "Live · fresh radar",
            Some(Link::Stale) => "Stale · radar reports expired",
            Some(Link::Waiting) if self.seen_frame => "Disconnected · bridge lost",
            Some(_) => "Waiting · no fresh radar report",
            None => "Disconnected · connect preview",
        }
    }

    pub fn fresh_frame(&self, draft: &Draft, now: Instant) -> Option<Frame> {
        if self.fixture_view { return self.frame; }
        self.last_sample.filter(|stamp| now.saturating_duration_since(*stamp) < Duration::from_millis(draft.stale))?;
        self.frame
    }

    pub fn ready_to_freeze(&self) -> bool {
        let (Some((live, _, _)), Some(draft)) = (&self.live, &self.draft) else { return false; };
        if self.fixture_view || self.practice_start.is_some() || live.finished.load(Ordering::Acquire) {
            return false;
        }
        live.inbox.lock().is_ok_and(|inbox| {
            let now = Instant::now();
            self.fresh_frame(draft, now).is_some() &&
                inbox.sensor.ready_to_freeze(self.generation, now, Duration::from_millis(draft.stale))
        })
    }

    fn freeze_for_holdout(&self, source: &crate::validation::Source) ->
        Result<(Draft, crate::posture_holdout::FrozenPosture), String> {
        if !source.concrete() || source.verified.is_none() || self.validation.active() {
            return Err("A fresh learned verification requires a validated live bridge and an idle recorder.".into());
        }
        if !self.live.as_ref().is_some_and(|(live, _, _)| live.launch_route().port == source.port) {
            return Err("The selected bridge changed since this preview started. Connect it and capture all four postures again.".into());
        }
        // Recheck the reader's inbox, not the rendered button's frame. A Lost,
        // reattach or expired sample may have arrived during this UI frame.
        let changed = "Radar changed or expired before verification started. Reconnect and collect a fresh capture set.";
        if !self.ready_to_freeze() { return Err(changed.into()); }
        if !self.learned_capture_bound(source) {
            return Err("This preview did not verify the bridge board and firmware. Connect a verified preview and recapture.".into());
        }
        let draft = self.draft.as_ref().ok_or("Open tuning first.")?;
        if let Some(error) = crate::validation::freeze_budget_error(draft) { return Err(error); }
        let frozen = self.posture_preview.freeze(&self.setup, draft)
            .ok_or("Could not freeze this learned draft on the connected capture set.")?;
        let draft = draft.clone();
        if !self.ready_to_freeze() { return Err(changed.into()); }
        Ok((draft, frozen))
    }

    pub fn start_learned_holdout(&mut self, paths: &Paths, source: crate::validation::Source) -> Result<(), String> {
        let (draft, frozen) = self.freeze_for_holdout(&source)?;
        self.stop();
        self.validation.start_learned(&paths.agent, source, draft, frozen)
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn freeze_exact_holdout(&mut self, source: &crate::validation::Source) ->
        Result<(Draft, crate::posture_holdout::FrozenPosture), String> {
        if !self.live.as_ref().is_some_and(|(live, _, _)| matches!(&live._backend, PreviewBackend::Exact(_))) {
            return Err("Connect the verified Setup bridge before starting an independent holdout.".into());
        }
        let frozen = self.freeze_for_holdout(source)?;
        self.stop(); // Synchronously revoke; new worker must still observe positive retirement.
        Ok(frozen)
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn in_practice(&self) -> bool { self.practice_start.is_some() || self.fixture_view }

    pub fn practice_label(&self, now: Instant) -> String {
        let Some(start) = self.practice_start else { return "Starting synthetic practice".into(); };
        let (label, left, _) = crate::practice::signal(now.saturating_duration_since(start));
        format!("Synthetic room · {label} · {left}s left")
    }

    pub fn practice(&mut self, now: Instant) {
        let start = *self.practice_start.get_or_insert(now);
        let (_, _, sample) = crate::practice::signal(now.saturating_duration_since(start));
        let Some(frame) = sample else {
            self.frame = None;
            self.last_sample = None;
            self.comparison = Default::default();
            self.posture_preview.gap();
            self.setup.interrupt_at(now, "Practice signal interrupted. Retry during the next cycle.");
            return;
        };
        self.practice_frame(now, frame);
    }

    fn practice_frame(&mut self, now: Instant, frame: Frame) {
        let Frame { motion, still, .. } = frame;
        self.last_sample = Some(now);
        self.frame = Some(frame);
        let mut energy = [0; 18];
        energy[..9].copy_from_slice(&motion);
        energy[9..].copy_from_slice(&still);
        let _ = self.sample_fit(now, energy);
        self.setup.finish_continuous(now);
        if let (Some(saved), Some(draft)) = (&self.baseline, &self.draft) {
            self.comparison.saved.update(saved, Some((now, frame)), now);
            self.comparison.draft.update(draft, Some((now, frame)), now);
        }
    }

    fn sample_fit(&mut self, received: Instant, energy: [u8; 18]) -> Option<crate::calibrated_model::ModelRow> {
        let row = self.draft.as_ref()
            .and_then(|draft| self.posture_preview.push(received, energy, draft));
        self.setup.receive(received, crate::calibration::Energy(energy), row);
        row
    }

    fn interrupt_local(&mut self, now: Instant) {
        self.frame = None;
        self.posture_preview.interrupt();
        self.last_sample = None;
        self.comparison = Default::default();
        self.setup.interrupt_at(now, "Recording interrupted before this posture finished. Retry in a continuous interval.");
    }

    // Called only by the visible demo. Use arrival timestamps even when the UI
    // processes a batch late. Never turn a gap into a zero-energy sample.
    pub fn recorded_practice(&mut self, now: Instant, events: &[(u64, Event)], stale: Duration) -> Option<Duration> {
        if self.live.is_some() { return None; }
        let start = *self.practice_start.get_or_insert(now);
        let elapsed = now.saturating_duration_since(start);
        let mut next = None;
        while let Some(&(ms, event)) = events.get(self.local_cursor) {
            let offset = Duration::from_millis(ms);
            if offset > elapsed {
                next = Some(offset - elapsed);
                break;
            }
            let stamp = start + offset;
            if self.local_cursor + 1 == events.len() && event == Event::Lost {
                self.seal_recorded_preview(stamp);
                return None;
            }
            if self.last_sample.is_some_and(|at| stamp.saturating_duration_since(at) >= stale) {
                self.interrupt_local(stamp);
            }
            match event {
                Event::Attached | Event::Resumed => {
                    if self.local_cursor != 0 { self.interrupt_local(stamp); }
                    self.local_attached = true;
                }
                Event::Lost | Event::Held => {
                    self.local_attached = false;
                    self.interrupt_local(stamp);
                }
                Event::Sample(frame) if self.local_attached => self.practice_frame(stamp, frame),
                _ => {}
            }
            self.local_cursor += 1;
        }
        let Some(wait) = next else {
            let terminal = events.last().map_or(start, |event| start + Duration::from_millis(event.0));
            self.seal_recorded_preview(terminal);
            return None;
        };
        if self.last_sample.is_some_and(|at| now.saturating_duration_since(at) >= stale) {
            self.interrupt_local(now);
        }
        self.setup.finish_continuous(now);
        if let (Some(saved), Some(draft)) = (&self.baseline, &self.draft) {
            let reading = self.last_sample.zip(self.frame);
            self.comparison.saved.update(saved, reading, now);
            self.comparison.draft.update(draft, reading, now);
        }
        Some(wait.min(Duration::from_millis(200)))
    }

    fn seal_recorded_preview(&mut self, terminal: Instant) {
        self.setup.interrupt_at(terminal, "Replay ended before this posture finished. Replay it again and restart the capture earlier.");
        self.posture_preview.seal_offline();
        self.last_sample = None;
        self.frame = None;
        self.comparison = Default::default();
        self.practice_start = None;
        self.local_cursor = 0;
        self.local_attached = false;
    }

    pub fn start_capture(&mut self, stage: usize, now: Instant) {
        self.posture_preview.clear_candidate();
        let timeout = self.draft.as_ref().map_or(900, |draft| draft.stale);
        self.setup.start_live(stage, now, Duration::from_millis(timeout));
    }

    pub fn fit_in_draft(&mut self) {
        self.validation.cancel();
        self.fit_offsets = [0; 2];
        self.adjust_fit(0, 0);
        self.adjust_fit(1, 0);
    }

    pub fn adjust_fit(&mut self, bank: usize, points: i32) {
        self.validation.cancel();
        let Some(fit) = self.setup.fit.as_ref().filter(|fit| !fit.overlap) else { return; };
        let Some(draft) = self.draft.as_mut() else { return; };
        let thresholds = if bank == 0 { &mut draft.motion } else { &mut draft.still };
        for (limit, fitted) in thresholds.iter_mut().zip(&fit.thresholds[bank * 9..bank * 9 + 9]) {
            *limit = if *fitted == 0 { 0 } else { (i32::from(*fitted) - points).clamp(1, 100) as u8 };
        }
        self.fit_offsets[bank] = points;
        self.setup.candidate_in_draft = true;
    }

    pub fn poll_handoff(&mut self, paths: &Paths, source: &crate::validation::Source, available: bool) {
        if !self.validation.pending() { return; }
        let unchanged = available && native::read(&paths.profile, 8192).is_ok_and(|current| current == self.original);
        self.validation.handoff(&paths.agent, source, self.draft.as_ref(), unchanged);
    }

    pub fn based_on(&self, source: Option<&str>) -> bool {
        self.original.as_deref() == source.map(str::as_bytes)
    }

    pub fn apply(&mut self, paths: &Paths, current: &crate::validation::Source) -> Result<String, String> {
        if self.saved_learned() {
            return Err("Remove the saved learned model before applying a threshold draft.".into());
        }
        let draft = self.draft.as_ref().ok_or("Open tuning first.")?;
        if self.setup.candidate_in_draft && !self.validation.approves(draft, current) {
            return Err("Complete and accept fresh verification on this bridge for this fitted draft before Apply.".into());
        }
        let source = self.original.as_deref().unwrap_or(native::DEFAULT_PROFILE.as_bytes());
        let result = draft.write_into(std::str::from_utf8(source).map_err(|e| e.to_string())?, self.baseline.as_ref());
        if result.len() > 8192 {
            return Err("The edited profile exceeds its size limit.".into());
        }
        native::with_profile(&result, |file| {
            native::output(native::command(&paths.agent).arg("validate").arg(file))?;
            let _writer = native::profile_writer(paths)?;
            if native::read(&paths.profile, 8192)? != self.original {
                return Err("Another settings screen saved changes. Cancel the draft to reload before applying.".into());
            }
            native::save_file(&paths.profile, result.as_bytes())
        })?;
        self.original = Some(result.as_bytes().to_vec());
        self.baseline = self.draft.clone();
        self.setup.candidate_in_draft = false;
        self.validation.cancel();
        Ok(result)
    }

    pub fn check_learned_support(&mut self, paths: &Paths, current: &crate::validation::Source,
                                 route: &native::LearnedDisplayRoute) -> Result<(), String> {
        if self.has_live() || self.validation.active() || native::simulation_active() {
            return Err("Stop the preview and finish live verification before checking learned support.".into());
        }
        let draft = self.draft.as_ref().ok_or("Open tuning first.")?;
        let original = self.original.as_deref().unwrap_or(native::DEFAULT_PROFILE.as_bytes());
        let original = std::str::from_utf8(original).map_err(|e| e.to_string())?;
        self.validation.check_learned_support(&paths.agent, original, draft, self.baseline.as_ref(), current, route)
    }

    pub fn apply_learned(&mut self, paths: &Paths, current: &crate::validation::Source,
                         route: &native::LearnedDisplayRoute) -> Result<String, String> {
        let Some(selection) = self.validation.learned_selection(route) else {
            let _ = self.validation.consume_learned(self.draft.as_ref(), current);
            return Err("Check native learned support for this display route. Saved settings are unchanged.".into());
        };
        let mut lost_support = false;
        let result = self.apply_learned_with(paths, current, |file, port| {
            let capability = native::learned_capability(&paths.agent, file, port, &selection);
            lost_support = capability.is_err();
            capability
        });
        if lost_support { self.validation.mark_learned_unsupported(); }
        result
    }

    pub fn saved_learned(&self) -> bool {
        self.original.as_ref().and_then(|profile| std::str::from_utf8(profile).ok())
            .is_some_and(crate::posture_holdout::has_saved_fields)
    }

    pub fn revoke_learned(&mut self, paths: &Paths) -> Result<String, String> {
        if self.has_live() || self.validation.active() || native::simulation_active() {
            return Err("Pause radar use before removing the saved learned model.".into());
        }
        if !self.saved_learned() { return Err("No learned model is saved.".into()); }
        let original = self.original.as_deref().unwrap_or(native::DEFAULT_PROFILE.as_bytes());
        let original = std::str::from_utf8(original).map_err(|error| error.to_string())?;
        let replacement = crate::posture_holdout::without_saved_fields(original);
        native::with_profile(&replacement, |file| {
            native::output(native::command(&paths.agent).arg("validate").arg(file))?;
            let _writer = native::profile_writer(paths)?;
            if native::read(&paths.profile, 8192)? != self.original {
                return Err("Another settings screen saved changes. Cancel the draft to reload before removing the model.".into());
            }
            native::save_file(&paths.profile, replacement.as_bytes())
        })?;
        self.original = Some(replacement.as_bytes().to_vec());
        self.saved_posture.load(&replacement);
        self.validation.cancel();
        Ok(replacement)
    }

    pub(super) fn apply_learned_with(&mut self, paths: &Paths, current: &crate::validation::Source,
        validate: impl FnOnce(&std::path::Path, &str) -> Result<(), String>,
    ) -> Result<String, String> {
        let authorized = self.validation.consume_learned(self.draft.as_ref(), current)?;
        if self.has_live() || self.validation.active() || native::simulation_active() {
            return Err("Stop preview and finish live verification before applying learned settings.".into());
        }
        let draft = self.draft.as_ref().ok_or("Open tuning first.")?;
        let original = self.original.as_deref().unwrap_or(native::DEFAULT_PROFILE.as_bytes());
        let original = std::str::from_utf8(original).map_err(|e| e.to_string())?;
        let profile = authorized.write_profile(original, draft, self.baseline.as_ref(), current)?;
        if profile.len() > 8192 {
            return Err("The edited profile exceeds its size limit.".into());
        }
        native::with_profile(&profile, |file| {
            validate(file, &current.port)?;
            let _writer = native::profile_writer(paths)?;
            if native::read(&paths.profile, 8192)? != self.original {
                return Err("Another settings screen saved changes. Cancel the draft to reload before applying.".into());
            }
            native::save_file(&paths.profile, profile.as_bytes())
        })?;
        self.original = Some(profile.as_bytes().to_vec());
        self.saved_posture.load(&profile);
        self.baseline = Some(Draft::load(&profile));
        // Legacy-only edits were never approved by the learned holdout. Keep
        // them as a separate unsaved draft; do not call them applied.
        self.validation.cancel();
        Ok(profile)
    }

    pub fn dirty(&self) -> bool {
        self.draft != self.baseline
    }

    pub fn stop(&mut self) {
        if let Some((live, folder, draft)) = self.live.take() {
            let wake = self.preview_wake.take();
            live.revoke_before_retiring(move |live| {
                native::retire_then(move || drop((live, folder, draft)), move || {
                    if let Some(ctx) = wake { ctx.request_repaint(); }
                });
            });
        }
        if self.validation.active() { self.validation.cancel(); }
        self.setup.cancel();
        self.frame = None;
        self.preview_link = None;
        self.practice_start = None;
        self.local_cursor = 0;
        self.local_attached = false;
        self.seen_frame = false;
        self.last_sample = None;
        self.generation = None;
        self.verified_preview = None;
        self.posture_preview.interrupt();
        self.saved_posture.clear();
        self.comparison = Default::default();
    }

    pub fn has_live(&self) -> bool {
        self.live.is_some()
    }

    pub fn is_current(&self) -> bool {
        self.live.as_ref().is_some_and(|(_, _, snapshot)| Some(snapshot) == self.draft.as_ref())
    }

    pub fn start(&mut self, paths: &Paths, port: &str, ctx: &egui::Context) -> Result<(), String> {
        self.start_capture_preview(paths, port, ctx, None)
    }

    pub fn start_verified(&mut self, paths: &Paths, source: &crate::validation::Source,
                          ctx: &egui::Context) -> Result<(), String> {
        if !source.concrete() || source.verified.is_none() {
            return Err("Validate the selected bridge before starting a learned capture.".into());
        }
        self.start_capture_preview(paths, &source.port, ctx, Some(source))
    }

    fn start_capture_preview(&mut self, paths: &Paths, port: &str, ctx: &egui::Context,
                             source: Option<&crate::validation::Source>) -> Result<(), String> {
        if self.validation.learned_mode() { self.validation.cancel(); }
        self.stop();
        let draft = self.draft.as_ref().ok_or("Open tuning first.")?.clone();
        let staged = PreparedPreview::start(paths, port, ctx, source.cloned(), draft, || true)?;
        self.adopt_preview(staged)
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient), test))]
    pub(crate) fn scoped_preview_seed_fixture(saved: &str) -> bool {
        let mut tuning = Self::default();
        tuning.baseline.is_none() && tuning.draft.is_none()
            && crate::view_tune_connection::Phase::idle(true, true, tuning.configured_preview_ready(Some(saved)))
                == crate::view_tune_connection::Phase::Ready
            && tuning.seed_scoped_preview(Some(saved))
            && tuning.configured_preview_draft(Some(saved)).is_some()
            && !tuning.has_live() && !tuning.configured_preview_ready(None)
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn configured_preview_ready(&self, saved: Option<&str>) -> bool {
        self.baseline.is_none() && self.draft.is_none()
            || self.baseline.as_ref().is_some_and(|draft| self.based_on(saved) && self.draft.as_ref() == Some(draft))
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn seed_scoped_preview(&mut self, saved: Option<&str>) -> bool {
        if self.baseline.is_none() && self.draft.is_none() {
            self.load_from_bytes(saved.map(|saved| saved.as_bytes().to_vec())).is_ok()
        } else {
            self.configured_preview_ready(saved)
        }
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn configured_preview_draft(&self, saved: Option<&str>) -> Option<Draft> {
        self.baseline.as_ref().filter(|_| self.configured_preview_ready(saved)).cloned()
    }

    #[cfg(any(test, all(windows, any(debug_assertions, pressense_transient))))]
    pub(crate) fn fit_verified_captures(&mut self) -> bool {
        let Some(draft) = self.draft.as_ref() else { return false; };
        let preview = &mut self.posture_preview;
        let Some(epoch) = preview.epoch().filter(|&epoch| !preview.offline()
            && self.setup.captures_match(epoch)) else { return false; };
        preview.activate(self.setup.fit_calibrated(epoch), draft);
        preview.active()
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn scoped_capture_summary(&self, now: Instant) -> crate::view_tune_connection::Captures {
        let epoch = self.posture_preview.epoch().filter(|_| !self.posture_preview.offline());
        let complete = self.setup.model_windows().map(|rows| epoch.is_some_and(|epoch|
            !rows.is_empty() && rows.iter().all(|row| row.epoch == epoch)));
        let busy = self.setup.countdown(now).is_some();
        crate::view_tune_connection::Captures {
            complete, busy, comparison: self.posture_preview.active(),
            accepting: !busy && self.ready_to_freeze(),
        }
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn verified_preview_tracking(&self, source: &crate::validation::Source) -> bool {
        self.preview_link == Some(Link::Tracking) && self.learned_capture_bound(source)
    }

    pub(crate) fn adopt_preview(&mut self, mut staged: PreparedPreview) -> Result<(), String> {
        if self.live.is_some() { return Err("A tuning preview is already connected.".into()); }
        self.verified_preview = staged.verified.take();
        self.live = staged.live.take();
        self.preview_wake = Some(staged.wake.clone());
        self.preview_link = Some(Link::Waiting);
        Ok(())
    }

    pub fn saved_posture_readout(&self, now: Instant, source: &crate::validation::Source,
        practice: bool, same_snapshot: bool) -> crate::saved_posture_preview::SavedReadout
    {
        let live = self.live.as_ref().map(|(live, _, _)| live);
        let fresh = live.zip(self.saved_posture.timeout()).is_some_and(|(live, timeout)|
            !live.finished.load(Ordering::Acquire) && live.inbox.lock().is_ok_and(|inbox|
                inbox.sensor.ready_to_freeze(self.generation, now, timeout)));
        self.saved_posture.view(now, source,
            live.filter(|_| self.learned_capture_bound(source)).map(|live| live.launch_route().port.as_str()),
            fresh && self.learned_capture_bound(source), practice || self.fixture_view || self.practice_start.is_some() || self.posture_preview.offline(), same_snapshot)
    }

    pub fn poll(&mut self, ctx: &egui::Context, now: Instant, source: &crate::validation::Source) -> Result<(), &'static str> {
        let Some((live, _, _)) = &self.live else { return Ok(()); };
        if live.finished.load(Ordering::Acquire) {
            let verified = self.verified_preview.is_some();
            let waiting = verified && !self.seen_frame;
            self.stop();
            return Err(if waiting {
                "Bridge verification failed or no fresh radar report reached preview. Check the selected bridge in Devices, run Validate, then reconnect preview."
            } else if verified {
                "Verified preview ended. Revalidate the bridge and reconnect before collecting a learned draft."
            } else { "Radar preview ended. Check the data port or close other readers." });
        }
        let live_stale = live.stale;
        let verified = self.learned_capture_bound(source);
        let launch_matches = verified && self.saved_posture.accepts_route(source, &live.launch_route().port);
        let transport_stale = self.baseline.iter().chain(self.draft.iter())
            .map(|profile| Duration::from_millis(profile.stale)).max().unwrap_or(live.stale);
        let update = live.inbox.lock().ok().map(|box_| {
            (box_.sensor.generation, box_.sensor.last_link_receipt(), box_.sensor.view(now, transport_stale))
        });
        let Some((generation, link_receipt, (link, frame, expiry))) = update else { return Ok(()); };
        if let Some(previous) = self.generation.filter(|previous| *previous != generation) {
            self.last_sample = None;
            self.posture_preview.interrupt();
            self.comparison = Default::default();
            self.saved_posture.clear();
            settle_link_change(&mut self.setup, previous, generation, link_receipt);
        }
        self.generation = Some(generation);
        self.preview_link = Some(link);
        self.seen_frame |= link == Link::Tracking;
        self.frame = if link == Link::Tracking { frame } else { None };
        if verified && link == Link::Stale {
            self.stop();
            return Err("Verified preview went stale. Reconnect before collecting new learned captures.");
        }
        if link != Link::Tracking || !launch_matches { self.saved_posture.clear(); }
        if link == Link::Stale {
            self.posture_preview.gap();
            self.setup.interrupt_stale("Radar reports went stale during this posture. Retry with a continuous signal.");
        } else if link != Link::Tracking {
            self.posture_preview.interrupt();
            // No new source event was observed by this poll. Do not treat
            // an egui repaint as evidence of a terminal time.
            self.setup.retry_interrupted_capture("The radar preview is not connected. Reconnect and retry this posture.");
        }
        if let Some(expires) = expiry {
            ctx.request_repaint_after(expires.saturating_duration_since(now));
            let stamp = expires - transport_stale;
            if self.last_sample != Some(stamp) {
                self.last_sample = Some(stamp);
                if let Some(frame) = self.frame.filter(|_| now.saturating_duration_since(stamp) < live_stale) {
                    let mut energy = [0; 18];
                    energy[..9].copy_from_slice(&frame.motion);
                    energy[9..].copy_from_slice(&frame.still);
                    // Both learners see the identical row. Practice paths use
                    // sample_fit, but never send a row into the saved lane.
                    if verified {
                        if let Some(row) = self.sample_fit(stamp, energy).filter(|_| launch_matches) {
                            self.saved_posture.observe(row, stamp, source, &source.port);
                        } else {
                            self.saved_posture.clear();
                        }
                    } else {
                        self.posture_preview.interrupt();
                        self.setup.receive(stamp, crate::calibration::Energy(energy), None);
                    }
                }
            }
        }
        let reading = self.last_sample.zip(self.frame);
        for (lane, profile) in [
            (&mut self.comparison.saved, self.baseline.as_ref()),
            (&mut self.comparison.draft, self.draft.as_ref()),
        ] {
            if let Some(profile) = profile {
                if let Some(deadline) = lane.update(profile, reading, now) {
                    if deadline > now {
                        ctx.request_repaint_after(deadline.duration_since(now));
                    }
                }
            }
        }
        self.setup.finish_continuous(now);
        if let Some((_, remaining)) = self.setup.countdown(now) {
            ctx.request_repaint_after(remaining.min(Duration::from_millis(250)));
        }
        Ok(())
    }
}

fn settle_link_change(setup: &mut crate::calibration::Setup, previous: u64,
                      received: u64, receipt: Option<Instant>) {
    const RETRY: &str = "The radar connection changed before this posture completed. Retry the capture.";
    if let Some(at) = receipt.filter(|_| received.wrapping_sub(previous) == 1) {
        setup.interrupt_at(at, RETRY);
    } else {
        // More than one event means we no longer know the first interruption
        // timestamp. Only a previously finalized capture can be retained.
        setup.retry_interrupted_capture(RETRY);
    }
}

#[cfg(test)]
mod practice_tests {
    use super::*;

    #[test]
    fn away_label_and_draft_edits_do_not_drive_synthetic_reports() {
        let mut tune = Tuning::default();
        let start = Instant::now();
        tune.practice(start);
        tune.setup.start(2, start + Duration::from_secs(28));
        let at = start + Duration::from_secs(33);
        tune.practice(at);
        let original = tune.frame.unwrap();
        assert!(original.motion[2] > 50);
        let mut draft = Draft::load(native::DEFAULT_PROFILE);
        draft.motion[2] = 99;
        tune.draft = Some(draft);
        tune.practice(at);
        assert_eq!(tune.frame, Some(original));
        tune.practice(start + Duration::from_secs(35));
        assert!(tune.frame.unwrap().motion[2] < 10);
        tune.practice(start + Duration::from_secs(66));
        assert!(tune.frame.is_none() && !tune.ready_to_freeze());
    }
}

#[test]
fn local_practice_preserves_reports_gaps_and_reconnect_without_approval() {
    let mut tune = Tuning::default();
    let now = Instant::now() + Duration::from_secs(4);
    let sample = crate::practice::signal(Duration::ZERO).2.unwrap();
    let events = [
        (0, Event::Attached), (10, Event::Sample(sample)), (210, Event::Sample(sample)),
        (410, Event::Sample(sample)), (1800, Event::Lost), (1900, Event::Sample(sample)),
        (2000, Event::Attached), (2050, Event::Sample(sample)), (2200, Event::Lost),
    ];
    let at = |tune: &mut Tuning, ms| tune.recorded_practice(
        now + Duration::from_millis(ms), &events, Duration::from_millis(500));
    at(&mut tune, 0);
    tune.setup.start(2, now - Duration::from_secs(4));
    at(&mut tune, 450);
    assert_eq!(tune.setup.count(2), 3);
    assert_eq!(tune.report_age(now + Duration::from_millis(450)), Some(Duration::from_millis(40)));
    assert_eq!(tune.frame, Some(sample));
    at(&mut tune, 910);
    assert!(tune.frame.is_none() && tune.setup.count(2) == 0);
    at(&mut tune, 1900);
    assert!(tune.frame.is_none());
    at(&mut tune, 2050);
    assert_eq!(tune.frame, Some(sample));
    assert!(!tune.ready_to_freeze());
    assert!(at(&mut tune, 2200).is_none() && tune.frame.is_none());
}

#[cfg(test)]
mod ordered_preview_capture {
    use super::*;

    fn frame(stage: usize) -> Frame {
        let mut motion = [0; 9];
        let mut still = [0; 9];
        motion[1] = [31, 13, 3, 83][stage];
        still[3] = [69, 38, 3, 31][stage];
        Frame { presence: crate::telemetry::Presence::Unknown, gate: None,
            display_ok: false, motion, still }
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    #[test]
    fn exact_tune_is_canceled_before_backend_is_enqueued_for_drop() {
        let (transport, stop) = view_tune_pipe::paired::OwnerPreview::fixture_stop();
        let live = PreviewLive { inbox: transport.inbox.clone(), finished: transport.finished.clone(),
            stale: Duration::from_secs(1), route: Preferences::default(), _backend: PreviewBackend::Exact(transport) };
        assert!(!stop.canceled());
        live.revoke_before_retiring(|still_owned| {
            assert!(stop.canceled(), "owner must signal while the live backend is still owned");
            assert!(matches!(&still_owned._backend, PreviewBackend::Exact(_)));
        });
    }

    #[cfg(unix)]
    #[test]
    fn verified_eof_before_first_report_stops_and_offers_manual_retry() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new(root.path().join("unused"), root.path().to_owned(), true);
        let source = crate::validation::Source { port: "verified".into(),
            verified: Some(("esp32s3".into(), "0.2.0-alpha.13".into())) };
        std::fs::write(&paths.profile, "absence_ms=1200\n").unwrap();
        let mut tune = Tuning::default();
        tune.load(&paths).unwrap();
        let live = Live::control_fixture(&Preferences::default(), "Preview only", &root.path().join("log"));
        live.finished.store(true, Ordering::Release);
        tune.live = Some((live.into(), Some(tempfile::tempdir().unwrap()), tune.draft.clone().unwrap()));
        tune.verified_preview = Some(source.clone());
        let ctx = egui::Context::default();
        let error = tune.poll(&ctx, Instant::now(), &source).unwrap_err();
        assert!(error.contains("verification failed or no fresh radar report") && error.contains("Validate"));
        tune.poll(&ctx, Instant::now(), &source).unwrap();
        assert!(!tune.has_live() && tune.verified_preview.is_none());
        assert_eq!(std::fs::read_to_string(paths.profile).unwrap(), "absence_ms=1200\n");
    }

    #[cfg(unix)]
    #[test]
    fn exact_saved_learner_disagrees_with_draft_and_legacy_on_same_preview_rows() {
        use crate::calibrated_model::{CalibratedModel, ModelRow, Pose};
        use crate::saved_posture_preview::SavedReadout;
        use crate::validation::Source;
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new(root.path().join("unused"), root.path().to_owned(), true);
        let (saved, _, shared) = crate::posture_holdout::tests::learned_profile_fixture();
        let source = Source { port: "verified".into(), verified: Some(("esp32s3".into(), "0.2.0-alpha.13".into())) };
        let baseline = "motion=100,100,100,100,100,100,100,100,100\nstill=100,100,100,100,100,100,100,100,100\n";
        let profile = saved.write_profile(baseline, &shared, None, &source).unwrap();
        std::fs::write(&paths.profile, profile).unwrap();
        let mut tune = Tuning::default();
        tune.load(&paths).unwrap();
        let draft = tune.draft.clone().unwrap();
        let prefs = Preferences { port: source.port.clone(), ..Default::default() };
        let live = Live::control_fixture(&prefs, "Preview only", &root.path().join("log"));
        let now = Instant::now();
        let epoch = {
            let mut inbox = live.inbox.lock().unwrap();
            let epoch = inbox.set_view(true).unwrap();
            assert!(inbox.accept(epoch, now, Event::Attached));
            epoch
        };
        tune.live = Some((live.into(), Some(tempfile::tempdir().unwrap()), draft.clone()));
        tune.verified_preview = Some(source.clone()); // controlled test-only launch seam
        let ctx = egui::Context::default();
        let relay = |tune: &mut Tuning, at| {
            assert!(tune.live.as_ref().unwrap().0.inbox.lock().unwrap().accept(epoch, at, Event::Sample(frame(0))));
            tune.poll(&ctx, at, &source).unwrap();
        };
        relay(&mut tune, now);
        // Swap the first two fitted pose labels for a deliberately different
        // draft. The legacy profile uses high thresholds and will say Away.
        let rows: [Vec<ModelRow>; 4] = std::array::from_fn(|pose| (0..16).map(|n| {
            let reading = frame([1, 0, 2, 3][pose]);
            let mut energies = [0; 18];
            energies[..9].copy_from_slice(&reading.motion);
            energies[9..].copy_from_slice(&reading.still);
            ModelRow { timestamp: 8000 * pose as u64 + 400 * n, sequence: 16 * pose as u64 + n,
                epoch: 2, energies }
        }).collect());
        tune.posture_preview.activate(CalibratedModel::fit(rows.each_ref().map(Vec::as_slice)), &draft);
        let until = now + Duration::from_millis(1400);
        for i in 1..=7 {
            relay(&mut tune, now + Duration::from_millis(200 * i));
        }
        let SavedReadout::Preview(reading) = tune.saved_posture_readout(until, &source, false, true) else {
            panic!("no eligible saved preview");
        };
        assert_eq!(reading.stable, Some(Pose::Sit));
        assert_eq!(tune.posture_preview.view(until, &draft).unwrap().stable, Some(Pose::Lean));
        assert_eq!(tune.comparison.saved.state, crate::telemetry::Presence::Away);
        let wrong = Source { verified: Some(("esp32c3".into(), "0.2.0-alpha.13".into())), ..source.clone() };
        assert!(matches!(tune.saved_posture_readout(until, &wrong, false, true),
            SavedReadout::Unavailable(_)));
        assert!(matches!(tune.saved_posture_readout(until, &source, false, false),
            SavedReadout::Unavailable(reason) if reason.contains("changed")));
        assert!(matches!(tune.saved_posture_readout(until, &source, true, true),
            SavedReadout::Unavailable(reason) if reason.contains("replay")));
        // Losing route validation without receiving a new frame also clears
        // the old result; regaining the same metadata cannot resurrect it.
        tune.poll(&ctx, until, &wrong).unwrap();
        tune.poll(&ctx, until, &source).unwrap();
        assert!(matches!(tune.saved_posture_readout(until, &source, false, true), SavedReadout::Unavailable(_)));
        let inbox = &tune.live.as_ref().unwrap().0.inbox;
        assert!(inbox.lock().unwrap().accept(epoch, until, Event::Lost));
        assert!(matches!(tune.saved_posture_readout(until, &source, false, true), SavedReadout::Unavailable(_)));
        tune.stop();
        let replay = [(0, Event::Attached), (200, Event::Sample(frame(0))), (400, Event::Lost)];
        tune.recorded_practice(until, &replay, Duration::from_millis(350));
        tune.recorded_practice(until + Duration::from_millis(400), &replay, Duration::from_millis(350));
        assert!(matches!(tune.saved_posture_readout(until, &source, true, true),
            SavedReadout::Unavailable(reason) if reason.contains("replay")));
        assert!(!tune.validation.accepted);
    }

    #[cfg(unix)]
    #[test]
    fn a_queued_loss_or_reconnect_between_draw_and_click_refuses_the_handoff() {
        use crate::validation::Source;
        for reconnect in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let native = folder.path().join("must-not-spawn");
            let paths = Paths::new(native, folder.path().join("unused"), true);
            let mut tune = Tuning::default();
            let mut draft = Draft::load("");
            draft.stale = 2000;
            tune.draft = Some(draft.clone());
            let prefs = Preferences { port: "verified-bridge".into(), ..Default::default() };
            let live = Live::control_fixture(&prefs, "Preview only", &folder.path().join("sink"));
            let now = Instant::now();
            let epoch;
            {
                let mut inbox = live.inbox.lock().unwrap();
                epoch = inbox.set_view(true).unwrap();
                assert!(inbox.accept(epoch, now, Event::Attached));
                assert!(inbox.accept(epoch, now, Event::Sample(frame(0))));
                tune.generation = Some(inbox.sensor.generation);
            }
            tune.frame = Some(frame(0));
            tune.last_sample = Some(now);
            tune.live = Some((live.into(), Some(folder), draft));
            assert!(tune.ready_to_freeze(), "would be enabled when initially drawn");
            let source = Source { port: "verified-bridge".into(), verified: Some(("esp32s3".into(), "1".into())) };
            tune.verified_preview = Some(Source {
                verified: Some(("esp32c3".into(), "2".into())), ..source.clone()
            });
            assert!(tune.start_learned_holdout(&paths, source.clone()).unwrap_err().contains("did not verify"));
            assert!(tune.has_live() && !tune.validation.active() && !paths.root.exists());
            tune.verified_preview = Some(source.clone());
            let mismatched = Source { port: "other-verified-bridge".into(), ..source.clone() };
            assert!(tune.start_learned_holdout(&paths, mismatched).unwrap_err().contains("selected bridge changed"));
            assert!(tune.has_live() && !tune.validation.active() && !tune.validation.learned_mode());
            {
                let mut inbox = tune.live.as_ref().unwrap().0.inbox.lock().unwrap();
                let changed = Instant::now();
                assert!(inbox.accept(epoch, changed, Event::Lost));
                if reconnect {
                    assert!(inbox.accept(epoch, changed, Event::Attached));
                    assert!(inbox.accept(epoch, changed, Event::Sample(frame(0))));
                }
            }
            let result = tune.start_learned_holdout(&paths, source);
            assert!(result.unwrap_err().contains("changed or expired"));
            assert!(tune.has_live() && !tune.validation.active() && !tune.validation.learned_mode());
            assert!(!paths.root.exists());
        }
    }

    #[test]
    fn capture_timeout_is_inclusive_even_without_a_repaint_observing_staleness() {
        let now = Instant::now();
        for gap in [899, 900, 1000] {
            let mut tune = Tuning::default();
            let mut draft = Draft::load("");
            draft.stale = 900;
            tune.draft = Some(draft);
            tune.start_capture(0, now);
            let begin = now + crate::calibration::PREPARE;
            tune.practice_frame(begin, frame(0));
            assert_eq!(tune.setup.count(0), 1);
            // A subsequent edit cannot widen an already running capture.
            tune.draft.as_mut().unwrap().stale = 1500;
            tune.practice_frame(begin + Duration::from_millis(gap), frame(0));
            if gap == 899 {
                assert_eq!(tune.setup.count(0), 2);
            } else {
                assert_eq!(tune.setup.count(0), 0);
                assert!(tune.setup.countdown(begin).is_none());
                assert!(tune.setup.warning.unwrap().contains("stale"));
            }
            assert!(!tune.ready_to_freeze() && !tune.validation.accepted);
        }
    }

    #[test]
    fn late_repaint_cannot_seal_a_live_capture_interrupted_before_cutoff() {
        let early = Instant::now();
        let tested = [(9600, false, false), (10_000, false, true),
            (10_001, false, true), (10_001, true, false)];
        for (terminal, missed_change, kept) in tested {
            let mut tune = Tuning::default();
            let mut draft = Draft::load("");
            draft.stale = 600;
            tune.draft = Some(draft);
            let mut sensor = crate::telemetry::Sensor::default();
            sensor.accept(early, Event::Attached);
            let previous = sensor.generation;
            tune.start_capture(0, early);
            for ms in (4000..=9550).step_by(185) {
                tune.practice_frame(early + Duration::from_millis(ms), frame(0));
            }
            if missed_change {
                sensor.accept(early + Duration::from_millis(9600), Event::Lost);
                sensor.accept(early + Duration::from_millis(terminal), Event::Attached);
            } else {
                sensor.accept(early + Duration::from_millis(terminal), Event::Lost);
            }
            // The first eligible egui repaint would be 10,020 ms, after the cutoff.
            settle_link_change(&mut tune.setup, previous, sensor.generation, sensor.last_link_receipt());
            tune.setup.finish_continuous(early + Duration::from_millis(10_020));
            assert_eq!(tune.setup.count(0) > 0, kept, "terminal={terminal}, missed_change={missed_change}");
            assert!(!tune.ready_to_freeze() && !tune.validation.accepted);
        }
    }

    #[test]
    fn replay_eof_seals_only_complete_half_open_capture_and_can_fit_offline() {
        let now = Instant::now();
        for cutoff in [39_999, 40_000, 40_001] {
            let mut tune = Tuning::default();
            let mut draft = Draft::load("");
            draft.stale = 500;
            tune.baseline = Some(draft.clone());
            tune.draft = Some(draft.clone());
            let mut events = vec![(0, Event::Attached)];
            events.extend((0..cutoff).step_by(200).map(|at| {
                (at, Event::Sample(frame((at / 10_000).min(3) as usize)))
            }));
            events.push((cutoff, Event::Lost));
            tune.recorded_practice(now, &events, Duration::from_millis(500));
            for stage in 0..4 {
                let begins = now + Duration::from_millis(10_000 * stage as u64);
                tune.start_capture(stage, begins);
                let until = (10_000 * (stage as u64 + 1)).min(cutoff);
                tune.recorded_practice(now + Duration::from_millis(until), &events, Duration::from_millis(500));
            }
            // If EOF is a millisecond after the cutoff, let the final input
            // event reach the view instead of projecting the wall clock.
            if cutoff == 40_001 {
                tune.recorded_practice(now + Duration::from_millis(cutoff), &events, Duration::from_millis(500));
            }
            assert!(tune.posture_preview.offline() && tune.frame.is_none());
            assert!(tune.posture_preview.view(now + Duration::from_secs(60), &draft).is_none());
            let result = tune.setup.fit_calibrated(tune.posture_preview.epoch().unwrap());
            if cutoff < 40_000 {
                assert_eq!(tune.setup.count(3), 0);
                assert!(result.is_err());
            } else {
                assert!(tune.setup.count(3) >= 12);
                tune.posture_preview.activate(result, &draft);
                assert!(tune.posture_preview.active());
            }
            assert!(!tune.dirty() && !tune.ready_to_freeze() && !tune.validation.accepted);
        }
    }
}
