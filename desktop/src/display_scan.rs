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
        let repaint = ctx.clone();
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
        ctx.request_repaint_after(limit);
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

pub(super) struct Save {
    task: super::prepared::Running,
    draft: String,
    prefs: super::Preferences,
    pub close: AfterSave,
}

impl Desktop {
    pub(super) fn begin_display_save(&mut self, ctx: &egui::Context) {
        self.display_scan = None;
        match super::prepared::Running::launch(
            crate::control::Command::ConfigApply,
            self.paths.agent.clone(),
            self.profile.clone(),
            self.prefs.clone(),
            ctx.clone(),
        ) {
            Ok(task) => {
                self.display_save = Some(Save {
                    task,
                    draft: self.profile.0.clone(),
                    prefs: self.prefs.clone(),
                    close: AfterSave::default(),
                })
            }
            Err(_) => self.display_save_failed("Another check is running. Retry when it finishes."),
        }
    }
    fn display_save_failed(&mut self, message: &str) {
        self.notice = format!("Settings not saved. {message}");
        self.autosave.error.clone_from(&self.notice);
    }
    pub(super) fn poll_display_save(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.display_save else {
            return;
        };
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
        let close = pending.close;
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
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}
