use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::{
    native::{self, Live, Paths, Preferences},
    telemetry::{Frame, Link},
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
    last_sample: Option<Instant>,
    practice_start: Option<Instant>,
    generation: Option<u64>,
    live: Option<(Live, tempfile::TempDir, Draft)>,
}

impl Tuning {
    pub fn load(&mut self, paths: &Paths) -> Result<(), String> {
        let original = native::read(&paths.profile, 8192)?;
        let source = original.as_deref().unwrap_or(native::DEFAULT_PROFILE.as_bytes());
        let draft = Draft::load(std::str::from_utf8(source).map_err(|e| e.to_string())?);
        self.validation.cancel();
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
            if self.setup.countdown(now).is_some() {
                self.setup.cancel();
                self.setup.warning = Some("Practice signal interrupted. Retry during the next cycle.");
            }
            return;
        };
        let Frame { motion, still, .. } = frame;
        self.last_sample = Some(now);
        self.frame = Some(frame);
        let mut energy = [0; 18];
        energy[..9].copy_from_slice(&motion);
        energy[9..].copy_from_slice(&still);
        self.setup.sample(now, crate::calibration::Energy(energy));
        self.setup.finish(now);
        if let (Some(saved), Some(draft)) = (&self.baseline, &self.draft) {
            self.comparison.saved.update(saved, Some((now, frame)), now);
            self.comparison.draft.update(draft, Some((now, frame)), now);
        }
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
        self.seen_frame = false;
        self.last_sample = None;
        self.generation = None;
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
        let transport_stale = self.baseline.iter().chain(self.draft.iter())
            .map(|profile| Duration::from_millis(profile.stale)).max().unwrap_or(live.stale);
        let update = live.inbox.lock().ok().map(|box_| {
            (box_.sensor.generation, box_.sensor.view(now, transport_stale))
        });
        let Some((generation, (link, frame, expiry))) = update else { return Ok(()); };
        if self.generation.is_some_and(|previous| previous != generation) {
            self.last_sample = None;
            self.comparison = Default::default();
            if self.setup.countdown(now).is_some() {
                self.setup.cancel();
            }
        }
        self.generation = Some(generation);
        self.preview_link = Some(link);
        self.seen_frame |= link == Link::Tracking;
        self.frame = if link == Link::Tracking { frame } else { None };
        if let Some(expires) = expiry {
            ctx.request_repaint_after(expires.saturating_duration_since(now));
            let stamp = expires - transport_stale;
            if self.last_sample != Some(stamp) {
                self.last_sample = Some(stamp);
                if let Some(frame) = self.frame.filter(|_| now.saturating_duration_since(stamp) < live.stale) {
                    let mut energy = [0; 18];
                    energy[..9].copy_from_slice(&frame.motion);
                    energy[9..].copy_from_slice(&frame.still);
                    self.setup.sample(stamp, crate::calibration::Energy(energy));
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
