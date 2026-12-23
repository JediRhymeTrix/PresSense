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
    pub fixture_view: bool,
    pub comparison: crate::comparison::Comparison,
    last_sample: Option<Instant>,
    generation: Option<u64>,
    live: Option<(Live, tempfile::TempDir, Draft)>,
}

impl Tuning {
    pub fn load(&mut self, paths: &Paths) -> Result<(), String> {
        self.original = native::read(&paths.profile, 8192)?;
        let source = self.original.as_deref().unwrap_or(native::DEFAULT_PROFILE.as_bytes());
        let draft = Draft::load(std::str::from_utf8(source).map_err(|e| e.to_string())?);
        self.baseline = Some(draft.clone());
        self.draft = Some(draft);
        Ok(())
    }

    pub fn apply(&mut self, paths: &Paths) -> Result<String, String> {
        if self.setup.candidate_in_draft { return Err("The fitted draft needs an independent validation session before Apply.".into()); }
        let draft = self.draft.as_ref().ok_or("Open tuning first.")?;
        let source = self.original.as_deref().unwrap_or(native::DEFAULT_PROFILE.as_bytes());
        let result = draft.write_into(std::str::from_utf8(source).map_err(|e| e.to_string())?, self.baseline.as_ref());
        if result.len() > 8192 {
            return Err("The edited profile exceeds its size limit.".into());
        }
        native::with_profile(&result, |file| {
            native::output(native::command(&paths.agent).arg("validate").arg(file))?;
            if native::read(&paths.profile, 8192)? != self.original {
                return Err("Another settings screen saved changes. Cancel the draft to reload before applying.".into());
            }
            native::save_file(&paths.profile, result.as_bytes())
        })?;
        self.original = Some(result.as_bytes().to_vec());
        self.baseline = self.draft.clone();
        Ok(result)
    }

    pub fn dirty(&self) -> bool {
        self.draft != self.baseline
    }

    pub fn stop(&mut self) {
        self.live = None;
        self.setup.cancel();
        self.frame = None;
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
