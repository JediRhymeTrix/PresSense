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
    last_sample: Option<Instant>,
    practice_start: Option<Instant>,
    local_cursor: usize,
    local_attached: bool,
    generation: Option<u64>,
    live: Option<(Live, tempfile::TempDir, Draft)>,
}

impl Tuning {
    pub fn load(&mut self, paths: &Paths) -> Result<(), String> {
        let original = native::read(&paths.profile, 8192)?;
        let source = original.as_deref().unwrap_or(native::DEFAULT_PROFILE.as_bytes());
        let draft = Draft::load(std::str::from_utf8(source).map_err(|e| e.to_string())?);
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

    pub fn preview_label(&self) -> &'static str {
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
            if self.setup.countdown(now).is_some() {
                self.setup.cancel();
                self.setup.warning = Some("Practice signal interrupted. Retry during the next cycle.");
            }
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
        self.sample_fit(now, energy);
        self.setup.finish(now);
        if let (Some(saved), Some(draft)) = (&self.baseline, &self.draft) {
            self.comparison.saved.update(saved, Some((now, frame)), now);
            self.comparison.draft.update(draft, Some((now, frame)), now);
        }
    }

    fn sample_fit(&mut self, received: Instant, energy: [u8; 18]) {
        self.setup.sample(received, crate::calibration::Energy(energy));
        if let Some(draft) = self.draft.as_ref() {
            if let Some(row) = self.posture_preview.push(received, energy, draft) {
                self.setup.sample_calibrated(received, row);
            }
        }
    }

    fn interrupt_local(&mut self, now: Instant) {
        self.frame = None;
        self.posture_preview.interrupt();
        self.last_sample = None;
        self.comparison = Default::default();
        if self.setup.countdown(now).is_some() {
            self.setup.cancel();
            self.setup.warning = Some("Recording interrupted. Retry in a continuous interval.");
        }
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
            self.interrupt_local(now);
            self.stop();
            return None;
        };
        if self.last_sample.is_some_and(|at| now.saturating_duration_since(at) >= stale) {
            self.interrupt_local(now);
        }
        self.setup.finish(now);
        if let (Some(saved), Some(draft)) = (&self.baseline, &self.draft) {
            let reading = self.last_sample.zip(self.frame);
            self.comparison.saved.update(saved, reading, now);
            self.comparison.draft.update(draft, reading, now);
        }
        Some(wait.min(Duration::from_millis(200)))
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

    pub fn based_on(&self, source: Option<&str>) -> bool {
        self.original.as_deref() == source.map(str::as_bytes)
    }

    pub fn apply(&mut self, paths: &Paths, current: &crate::validation::Source) -> Result<String, String> {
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

    pub fn dirty(&self) -> bool {
        self.draft != self.baseline
    }

    pub fn stop(&mut self) {
        self.live = None;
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
        self.posture_preview.interrupt();
        self.comparison = Default::default();
    }

    pub fn has_live(&self) -> bool {
        self.live.is_some()
    }

    pub fn is_current(&self) -> bool {
        self.live.as_ref().is_some_and(|(_, _, snapshot)| Some(snapshot) == self.draft.as_ref())
    }

    pub fn start(&mut self, paths: &Paths, port: &str, ctx: &egui::Context) -> Result<(), String> {
        self.stop();
        let draft = self.draft.as_ref().ok_or("Open tuning first.")?.clone();
        let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
        let scratch = Paths::new(paths.agent.clone(), folder.path().to_owned(), true);
        std::fs::write(&scratch.profile, draft.preview_profile()).map_err(|e| e.to_string())?;
        let prefs = Preferences { port: port.into(), ..Default::default() };
        let mut live = Live::start(&scratch, &prefs, Duration::from_millis(draft.stale), false, ctx)?;
        live.view(true)?;
        self.live = Some((live, folder, draft));
        self.preview_link = Some(Link::Waiting);
        Ok(())
    }

    pub fn poll(&mut self, ctx: &egui::Context, now: Instant) -> Result<(), &'static str> {
        let Some((live, _, _)) = &self.live else { return Ok(()); };
        if live.finished.load(Ordering::Acquire) {
            self.stop();
            return Err("Radar preview ended. Check the data port or close other readers.");
        }
        let live_stale = live.stale;
        let transport_stale = self.baseline.iter().chain(self.draft.iter())
            .map(|profile| Duration::from_millis(profile.stale)).max().unwrap_or(live.stale);
        let update = live.inbox.lock().ok().map(|box_| {
            (box_.sensor.generation, box_.sensor.view(now, transport_stale))
        });
        let Some((generation, (link, frame, expiry))) = update else { return Ok(()); };
        if self.generation.is_some_and(|previous| previous != generation) {
            self.last_sample = None;
            self.posture_preview.interrupt();
            self.comparison = Default::default();
            if self.setup.countdown(now).is_some() {
                self.setup.cancel();
            }
        }
        self.generation = Some(generation);
        self.preview_link = Some(link);
        self.seen_frame |= link == Link::Tracking;
        self.frame = if link == Link::Tracking { frame } else { None };
        if link == Link::Stale {
            self.posture_preview.gap();
        } else if link != Link::Tracking {
            self.posture_preview.interrupt();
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
                    self.sample_fit(stamp, energy);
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
        self.setup.finish(now);
        if let Some((_, remaining)) = self.setup.countdown(now) {
            ctx.request_repaint_after(remaining.min(Duration::from_millis(250)));
        }
        Ok(())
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
