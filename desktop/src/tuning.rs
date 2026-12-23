use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::{
    native::{self, Live, Paths, Preferences},
    telemetry::{Frame, Link, Presence},
    tuning_model::{Draft, Guide, Step},
};

#[derive(Default)]
pub struct Tuning {
    pub draft: Option<Draft>,
    pub baseline: Option<Draft>,
    original: Option<Vec<u8>>,
    pub guide: Guide,
    pub trace: Vec<(Step, Presence)>,
    pub demo: bool,
    pub frame: Option<Frame>,
    last_sample: Option<Instant>,
    sequence: u64,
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
        self.demo = false;
        self.frame = None;
        self.last_sample = None;
    }

    pub fn has_live(&self) -> bool {
        self.live.is_some()
    }

    pub fn is_current(&self) -> bool {
        self.live.as_ref().is_some_and(|(_, _, snapshot)| Some(snapshot) == self.draft.as_ref())
    }

    fn begin_guide(&mut self) {
        self.trace.clear();
        self.sequence = 0;
        self.guide.restart(0);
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
        self.begin_guide();
        Ok(())
    }

    pub fn start_demo(&mut self) {
        self.stop();
        self.demo = true;
        self.begin_guide();
    }

    pub fn demo_sample(&mut self) {
        if !self.demo || self.guide.step == Step::Complete { return; }
        let away = self.guide.step == Step::Away;
        let lean = self.guide.step == Step::Lean;
        let gate = if lean { 4usize } else { 2 };
        let presence = if away { Presence::Away } else { Presence::Present };
        let mut motion = [0; 9];
        let mut still = [0; 9];
        if !away {
            motion[gate] = if lean { 16 } else { 58 };
            still[gate] = if lean { 42 } else { 75 };
        }
        self.frame = Some(Frame { presence, gate: (!away).then_some(gate as u8), display_ok: false, motion, still });
        self.sequence += 1;
        self.record();
    }

    pub fn poll(&mut self, ctx: &egui::Context, now: Instant) -> Result<(), &'static str> {
        let Some((live, _, draft)) = &self.live else { return Ok(()); };
        if live.finished.load(Ordering::Acquire) {
            self.stop();
            return Err("Radar preview ended. Check the data port or close other readers.");
        }
        let update = live.inbox.lock().ok().map(|box_| box_.sensor.view(now, live.stale));
        let Some((link, frame, expiry)) = update else { return Ok(()); };
        self.frame = if link == Link::Tracking { frame } else { None };
        if let Some(expires) = expiry {
            ctx.request_repaint_after(expires.saturating_duration_since(now));
            let stamp = expires - Duration::from_millis(draft.stale);
            if self.last_sample != Some(stamp) {
                self.sequence += 1;
                self.last_sample = Some(stamp);
                if self.guide.step == Step::Away {
                    self.record();
                }
            }
        }
        Ok(())
    }

    pub fn ready(&self) -> bool {
        self.is_current() && self.guide.ready(self.sequence, self.frame.map(|f| f.presence))
    }

    pub fn record(&mut self) {
        if !self.demo && !self.is_current() { return; }
        if let Some(frame) = self.frame {
            let step = self.guide.step;
            if self.guide.record(self.sequence, Some(frame.presence)) {
                self.trace.push((step, frame.presence));
            }
        }
    }
}

#[cfg(test)]
#[test]
fn demo_is_opt_in_four_stage_and_opens_no_live_agent() {
    let mut tune = Tuning::default();
    tune.start_demo();
    for _ in 0..5 { tune.demo_sample(); }
    assert_eq!(tune.guide.step, Step::Complete);
    assert_eq!(tune.trace.len(), 4);
    assert_eq!(tune.trace[2], (Step::Away, Presence::Away));
    assert!(!tune.has_live());
    tune.stop();
    assert!(!tune.demo && tune.frame.is_none());
}
