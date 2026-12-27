//! Display discovery can stall inside Windows. Never wait for it while painting a page.
use super::{native, Desktop};
use crate::owner;
use eframe::egui;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::time::{Duration, Instant};

const TIMEOUT: &str =
    "Display discovery timed out. Check the desktop session, then refresh screens.";
const FAILURE: &str = "Display discovery failed. Check the desktop session, then refresh screens.";
type ResultList = Result<(Vec<(String, String)>, Option<Vec<u8>>), String>;

pub(super) struct Scan {
    deadline: Instant,
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<ResultList>,
    profile: String,
    groups: String,
    explicit: bool,
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Scan {
    #[cfg(test)]
    pub(super) fn expire_for_test(&mut self) {
        self.deadline = Instant::now();
    }

    fn poll(&self) -> Option<ResultList> {
        if Instant::now() >= self.deadline {
            return Some(Err(TIMEOUT.into()));
        }
        match self.result.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(FAILURE.into())),
        }
    }
}

impl Desktop {
    pub(super) fn request_displays(&mut self, ctx: &egui::Context, explicit: bool) {
        if native::simulation_active() || self.input_demo || self.closing {
            return;
        }
        if let Some(scan) = &mut self.display_scan {
            scan.explicit |= explicit;
            return;
        }
        if !explicit && self.display_retry_required {
            return;
        }
        self.displays_checked = false;
        self.group_ids.clear();
        self.displays.clear();
        self.display_choices.clear();
        let agent = self.paths.agent.clone();
        self.queue_scan(
            ctx,
            explicit,
            Duration::from_secs(4),
            move |deadline, stop, profile, groups| {
                let run = |cmd: &mut std::process::Command| {
                    owner::run_bounded(cmd, deadline, stop).map_err(|e| {
                        if e == "timeout" {
                            TIMEOUT.to_string()
                        } else {
                            FAILURE.to_string()
                        }
                    })
                };
                let output = run(native::command(&agent).arg("monitors"))?;
                let displays = Desktop::parse_displays(&output.stdout)?;
                let group = if groups.is_empty() {
                    None
                } else {
                    Some(native::with_profile(profile, |file| {
                        run(&mut super::profile_check(&agent, file, groups)).map(|o| o.stdout)
                    })?)
                };
                Ok((displays, group))
            },
        );
    }

    pub(super) fn queue_scan(
        &mut self,
        ctx: &egui::Context,
        explicit: bool,
        limit: Duration,
        read: impl FnOnce(Instant, &AtomicBool, &str, &str) -> ResultList + Send + 'static,
    ) {
        let (tx, result) = mpsc::sync_channel(1);
        let deadline = Instant::now() + limit;
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let profile = self.profile.0.clone();
        let groups = self.prefs.groups.clone();
        let repaint = self.worker_context(ctx);
        if owner::enqueue(move || {
            if !stop.load(Ordering::Acquire) && Instant::now() < deadline {
                let _ = tx.send(read(deadline, &stop, &profile, &groups));
                repaint.request_repaint();
            }
        })
        .is_err()
        {
            self.notice = "Another check is in progress. Refresh screens when it finishes.".into();
            return;
        }
        self.worker_context(ctx).request_repaint_after(limit);
        self.display_scan = Some(Scan {
            deadline,
            cancel,
            result,
            explicit,
            profile: self.profile.0.clone(),
            groups: self.prefs.groups.clone(),
        });
    }

    pub(super) fn poll_displays(&mut self) {
        let Some(scan) = &self.display_scan else {
            return;
        };
        if self.closing
            || self.displays_checked
            || self.prefs.groups != scan.groups
            || self.profile.0 != scan.profile
            || self.input_task.is_some()
        {
            if !self.closing && !self.displays_checked {
                self.display_view = None;
            }
            self.display_scan = None;
            return;
        }
        let Some(result) = scan.poll() else { return };
        let explicit = scan.explicit;
        self.display_scan = None;
        let outcome = result.and_then(|(choices, group)| {
            self.install_displays(choices);
            if let Some(plan) = group {
                self.install_group(plan)?;
            }
            Ok(())
        });
        self.display_retry_required = outcome.is_err();
        if explicit || outcome.is_err() {
            self.display_feedback(outcome);
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) enum AfterSave {
    #[default]
    Stay,
    CloseWindow,
    Quit,
}

impl AfterSave {
    pub fn request(&mut self, quit: bool) {
        if quit {
            *self = Self::Quit;
        } else if *self == Self::Stay {
            *self = Self::CloseWindow;
        }
    }
}

#[test]
fn a_second_close_does_not_downgrade_an_explicit_quit() {
    let mut intent = AfterSave::default();
    intent.request(false);
    assert_eq!(intent, AfterSave::CloseWindow);
    intent.request(true);
    intent.request(false);
    assert_eq!(intent, AfterSave::Quit);
}

enum SaveIntent {
    Settings,
    Media,
}

pub(super) struct Save {
    intent: SaveIntent,
    task: super::prepared::Running,
    draft: String,
    prefs: super::Preferences,
}

impl Save {
    pub(super) fn is_media(&self) -> bool {
        matches!(self.intent, SaveIntent::Media)
    }
}

impl Desktop {
    pub(super) fn begin_display_save(&mut self, ctx: &egui::Context) {
        self.display_scan = None;
        self.display_start = None;
        self.queue_save(ctx, self.profile.clone(), SaveIntent::Settings);
    }

    pub(super) fn begin_media_toggle(&mut self, ctx: &egui::Context) {
        if self.display_save.is_some() {
            self.notice = "A save is already underway. Wait for it to finish.".into();
            return;
        }
        if !self.ready_for_profile_change() || self.display_start.is_some() || self.monitor_drain.is_some() {
            self.notice = "Media setting unchanged. Finish pending edits and checks first.".into();
            return;
        }
        let mut draft = self.profile.clone();
        let key = crate::profile_fields::MEDIA_ENABLED;
        draft.set(key, draft.value(key) != "true");
        self.notice = "Checking the media change…".into();
        self.queue_save(ctx, draft, SaveIntent::Media);
    }

    fn queue_save(&mut self, ctx: &egui::Context, profile: super::Profile, intent: SaveIntent) {
        match super::prepared::Running::launch(
            self.profile_check_for(crate::control::Command::ConfigApply, &profile),
            self.paths.agent.clone(),
            profile,
            self.prefs.clone(),
            self.worker_context(ctx),
        ) {
            Ok(task) => {
                self.display_save = Some(Save {
                    intent,
                    task,
                    draft: self.profile.0.clone(),
                    prefs: self.prefs.clone(),
                })
            }
            Err(_) if matches!(intent, SaveIntent::Media) => {
                self.notice = "Media setting unchanged. Retry after the current check.".into();
            }
            Err(_) => self.display_save_failed("Another check is running. Retry when it finishes."),
        }
    }
    fn commit_media(&mut self, mut proof: super::prepared::Prepared) -> Result<String, String> {
        if !proof.media_only() || !self.ready_for_profile_change()
            || proof.check_scope(self).is_err()
        {
            return Err("Media setting unchanged. Check your settings and try again.".into());
        }
        super::save_settings(
            &self.paths,
            Some(super::ProfileEdit { draft: &proof.profile.0, expected: self.profile_source.as_deref() }),
            &self.saved_prefs,
            |file, groups| proof.check_draft(file, groups),
            |_| super::check_preferences_revision(&self.paths.prefs, &self.saved_prefs),
        )?;
        self.profile_source = Some(proof.profile.0.clone());
        self.profile = proof.profile.clone();
        self.reload_feature(&proof.profile).map_err(|error| format!("Media setting saved, but monitoring could not reload. {error}"))?;
        use crate::profile_fields::{MEDIA_ENABLED, MEDIA_TOGGLE};
        Ok(if self.profile.value(MEDIA_ENABLED) != "true" {
            "Automatic media pause off."
        } else if self.profile.value(MEDIA_TOGGLE) == "true" {
            "Play/Pause on. This can start paused media."
        } else {
            "Automatic media pause on."
        }.into())
    }

    fn display_save_failed(&mut self, message: &str) {
        self.display_close = AfterSave::Stay;
        self.notice = format!("Settings not saved. {message}");
        self.autosave.error.clone_from(&self.notice);
    }
    pub(super) fn poll_display_save(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.display_save else {
            if self.display_close != AfterSave::Stay
                && !self.autosave.settings
                && self.autosave.due.is_none()
            {
                let close = std::mem::take(&mut self.display_close);
                if self.can_close_after_edits(ctx) {
                    self.closing = close == AfterSave::Quit;
                    self.request_validated_close(ctx)
                }
            }
            return;
        };
        if pending.is_media() {
            let Some(result) = pending.task.poll() else { return };
            self.display_save = None;
            self.notice = match result {
                Ok(proof) => self.commit_media(proof).unwrap_or_else(|error| error),
                Err(_) => "Media setting unchanged. Check the helper and profile, then retry.".into(),
            };
            self.refresh_tray();
            self.shortcut_feedback(ctx);
            ctx.request_repaint();
            return;
        }
        if self.prefs != pending.prefs || self.profile.0 != pending.draft || self.autosave.settings
        {
            self.display_save = None;
            self.autosave.settings = true;
            self.autosave.due.get_or_insert(Instant::now());
            return;
        }
        let Some(result) = pending.task.poll() else {
            return;
        };
        let close = std::mem::take(&mut self.display_close);
        self.display_save = None;
        let Ok(mut proof) = result else {
            self.display_save_failed(
                "Check the display plan, helper and desktop session, then retry.",
            );
            return;
        };
        if proof.check_scope(self).is_err()
            || self.input_task.is_some()
            || self.wizard.open
            || self.tuning.validation.active()
        {
            self.display_save_failed(
                "Check the active displays and finish other tasks before retrying.",
            );
            return;
        }
        self.closing = close == AfterSave::Quit;
        self.save_ready(ctx, Some(&proof));
        self.closing = false;
        if self.settings_changed() || self.prefs.port != self.saved_prefs.port {
            self.autosave.error.clone_from(&self.notice);
        } else {
            self.autosave.error.clear();
        }
        if self.autosave.inputs {
            self.flush_edits(ctx);
        }
        if close != AfterSave::Stay && self.can_close_after_edits(ctx) {
            self.closing = close == AfterSave::Quit;
            self.request_validated_close(ctx);
        }
    }
}
pub(super) struct Start {
    pub unpause: bool,
    task: super::prepared::Running,
    port: String,
    prefs: super::Preferences,
    draft: String,
    source: Option<String>,
}

pub(super) enum Read {
    Timing,
    Saver,
    Group(String),
}
pub(super) struct Detail {
    read: Read,
    rx: mpsc::Receiver<Result<Vec<u8>, String>>,
    deadline: Instant,
    stop: Arc<AtomicBool>,
    profile: String,
    groups: String,
    overlay: String,
}
impl Drop for Detail {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release)
    }
}

impl Desktop {
    pub(super) fn begin_checked_start(&mut self, ctx: &egui::Context) {
        self.begin_checked_start_using(ctx, |agent, profile, prefs, repaint| {
            super::prepared::Running::launch(super::prepared::Check::Action(crate::control::Command::Start), agent, profile, prefs, repaint)
        });
    }

    pub(super) fn begin_checked_start_using(
        &mut self,
        ctx: &egui::Context,
        prepare: impl FnOnce(std::path::PathBuf, super::Profile, super::Preferences, egui::Context)
            -> Result<super::prepared::Running, crate::control::Fault>,
    ) {
        if self.monitor_drain.is_some()
            || self.display_start.is_some()
            || self.display_save.is_some()
        {
            self.notice = "Finish the current check first.".into();
            return;
        }
        self.display_scan = None;
        let active = self
            .profile_source
            .as_ref()
            .unwrap_or(&self.profile.0)
            .clone();
        match prepare(
            self.paths.agent.clone(),
            super::Profile(active),
            self.prefs.clone(),
            self.worker_context(ctx),
        ) {
            Ok(task) => {
                self.display_start = Some(Start {
                    unpause: false,
                    task,
                    port: self.radar_port().into(),
                    prefs: self.prefs.clone(),
                    draft: self.profile.0.clone(),
                    source: self.profile_source.clone(),
                });
                self.notice = "Checking monitoring settings…".into();
            }
            Err(_) => self.notice = "Another check is running. Try starting again shortly.".into(),
        }
    }

    pub(super) fn poll_checked_start(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.display_start else {
            return;
        };
        if self.closing
            || self.wizard.open
            || self.live.is_some()
            || self.replay.is_some()
            || self.tuning.validation.active()
            || self.tuning.has_live()
            || self.input_task.is_some()
            || job.port != self.radar_port()
            || job.prefs != self.prefs
            || job.draft != self.profile.0
            || job.source != self.profile_source
        {
            self.display_start = None;
            self.notice = "Start canceled because the settings or device changed.".into();
            return;
        }
        let Some(reply) = job.task.poll() else { return };
        let unpause = job.unpause && self.prefs.paused;
        self.monitor_drain = None;
        self.display_start = None;
        let result = (|| {
            let mut proof = reply.map_err(|_| {
                "Monitoring could not start. Check the profile and display setup, then retry."
            })?;
            proof
                .check_scope(self)
                .map_err(|_| "Check display coverage before starting.")?;
            if self.profile_source.is_none() {
                self.store_checked(&proof)
                    .map_err(|_| "The profile changed. Reopen PresSense.")?;
            }
            if super::local_profile(&self.paths.profile)? != proof.profile.0 {
                return Err("The saved profile changed. Reopen PresSense.".into());
            }
            let live = self.launch_monitor(ctx)?;
            if unpause {
                self.prefs.paused = false;
                if let Err(error) = self.save_preferences() {
                    self.prefs.paused = true;
                    self.live = Some(live);
                    self.stop_transport();
                    return Err(error);
                }
            }
            Ok(live)
        })();
        self.attach_monitor(result);
        self.refresh_tray();
    }

    pub(super) fn request_detail(&mut self, ctx: &egui::Context, read: Read) {
        if self.input_demo || native::simulation_active() || self.closing {
            return;
        }
        if self.display_detail.is_some() {
            self.notice = "Another display check is running.".into();
            return;
        }
        let agent = self.paths.agent.clone();
        let profile = self.profile.0.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let deadline = Instant::now() + Duration::from_secs(4);
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let repaint = self.worker_context(ctx);
        let operation = match &read {
            Read::Timing => {
                self.monitor_timing.clear();
                self.refresh_tray();
                "monitor-timings"
            }
            Read::Saver => "screensaver-status",
            Read::Group(_) => "display-plan",
        };
        let group = match &read {
            Read::Group(file) => Some(file.clone()),
            _ => None,
        };
        if owner::enqueue(move || {
            let run = |cmd: &mut std::process::Command| {
                owner::run_bounded(cmd, deadline, &cancel).map(|o| o.stdout)
            };
            let output = match group {
                Some(file) => native::with_profile(&profile, |path| {
                    run(&mut super::profile_check(&agent, path, &file))
                }),
                None => run(native::command(&agent).arg(operation)),
            };
            let _ = tx.send(output);
            repaint.request_repaint();
        })
        .is_err()
        {
            self.notice = "Another check is running. Retry shortly.".into();
            return;
        }
        self.display_detail = Some(Detail {
            read,
            rx,
            deadline,
            stop,
            profile: self.profile.0.clone(),
            groups: self.prefs.groups.clone(),
            overlay: self.prefs.overlay.clone(),
        });
        self.worker_context(ctx).request_repaint_after(Duration::from_secs(4));
    }

    pub(super) fn poll_display_detail(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.display_detail else {
            return;
        };
        let result = if Instant::now() >= job.deadline {
            Err(TIMEOUT.into())
        } else {
            match job.rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(Ok(bytes)) => Ok(bytes),
                _ => Err(FAILURE.to_string()),
            }
        };
        let job = self.display_detail.take().unwrap();
        if self.closing {
            return;
        }
        let data = match result {
            Ok(bytes) => bytes,
            Err(reason) => {
                self.notice = reason;
                return;
            }
        };
        match &job.read {
            Read::Timing => {
                self.monitor_timing = String::from_utf8_lossy(&data).trim().into();
                self.refresh_tray();
            }
            Read::Saver => ctx.data_mut(|d| {
                d.insert_temp(
                    egui::Id::new("system_screensaver_status"),
                    String::from_utf8_lossy(&data).into_owned(),
                )
            }),
            Read::Group(name) => {
                if job.groups != self.prefs.groups
                    || job.profile != self.profile.0
                    || job.overlay != self.prefs.overlay
                {
                    self.notice = "Display settings changed. Choose the group again.".into();
                    return;
                }
                if let Err(error) = self.install_group(data) {
                    self.notice = error;
                    return;
                }
                self.prefs.groups.clone_from(name);
                self.prefs.overlay.clear();
                self.autosave.settings = true;
                self.flush_edits(ctx);
            }
        }
    }
}
pub(super) struct Drain {
    done: Option<mpsc::Receiver<()>>,
    until: Instant,
    port: String,
    pub resume: bool,
}
impl Drain {
    #[cfg(test)]
    pub(super) fn finished(port: String) -> Self {
        Self { done: None, until: Instant::now(), port, resume: true }
    }
}
impl Desktop {
    pub(super) fn retire_monitor(&mut self, ctx: &egui::Context) {
        self.drain_transport(Some(ctx));
        self.notice = "Settings saved. Restarting monitoring…".into();
        self.refresh_tray();
        self.worker_context(ctx).request_repaint_after(Duration::from_secs(3));
    }
    pub(super) fn stop_transport(&mut self) {
        if let Some(job) = &mut self.monitor_drain {
            job.resume = false;
        }
        self.drain_transport(None);
    }
    fn drain_transport(&mut self, ctx: Option<&egui::Context>) {
        let port = self.radar_port().to_owned();
        let Some(live) = self.live.take() else { return };
        self.queue_monitor_drain(ctx, port, move || drop(live));
    }

    pub(super) fn queue_monitor_drain(
        &mut self,
        ctx: Option<&egui::Context>,
        port: String,
        retire: impl FnOnce() + Send + 'static,
    ) {
        let (tx, done) = mpsc::sync_channel(1);
        let repaint = ctx.map(|ctx| self.worker_context(ctx));
        native::retire_then(retire, move || {
            let _ = tx.send(());
            if let Some(ctx) = repaint { ctx.request_repaint(); }
        });
        self.monitor_drain = Some(Drain {
            done: Some(done),
            port,
            until: Instant::now() + Duration::from_secs(3),
            resume: ctx.is_some(),
        });
    }
    pub(super) fn poll_monitor_drain(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.monitor_drain else {
            return;
        };
        if self.closing
            || self.wizard.open
            || self.tuning.validation.active()
            || self.tuning.has_live()
            || self.replay.is_some()
        {
            job.resume = false;
        }
        let ready = match job.done.as_ref().map(|rx| rx.try_recv()).unwrap_or(Ok(())) {
            Ok(()) => true,
            Err(mpsc::TryRecvError::Disconnected) => false,
            Err(mpsc::TryRecvError::Empty) => {
                if job.resume && Instant::now() >= job.until {
                    job.resume = false;
                    self.notice =
                        "Monitoring is still stopping. Wait before starting again.".into();
                }
                return;
            }
        };
        let mut job = self.monitor_drain.take().unwrap();
        if !job.resume {
            if self.notice == "Waiting for the radar helper to close…" {
                self.notice = if ready && !native::retiring() {
                    "Monitoring stopped."
                } else {
                    "Could not confirm that monitoring stopped. Check the connection."
                }.into();
            }
            self.refresh_tray();
            return;
        }
        job.done = None;
        if ready && !native::retiring() && job.port == self.radar_port()
            && self.live.is_none() && self.input_task.is_none()
            && self.autosave.error.is_empty() && self.display_close == AfterSave::Stay
        {
            if self.settings_changed() || self.display_save.is_some() || self.autosave.settings
                || self.autosave.due.is_some() || self.display_start.is_some()
            {
                self.monitor_drain = Some(job);
                return;
            }
            self.start(ctx);
            if self.display_start.is_some() {
                self.monitor_drain = Some(job);
            }
        } else if !self.closing && self.autosave.error.is_empty() {
            self.notice = "Monitoring stopped. Check settings before starting again.".into();
        }
        self.refresh_tray();
    }
}
