use super::{native, Desktop, Preferences, Profile};
use crate::{
    control::{Command, Fault},
    owner,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

pub(super) struct Running {
    until: Instant,
    cancelled: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<Prepared, Fault>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release)
    }
}
impl Running {
    pub fn launch(
        action: Command,
        agent: PathBuf,
        profile: Profile,
        prefs: Preferences,
        ctx: eframe::egui::Context,
    ) -> Result<Self, Fault> {
        let (tx, receiver) = mpsc::sync_channel(1);
        let until = Instant::now() + Duration::from_secs(4);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        ctx.request_repaint_after(Duration::from_secs(4));
        owner::enqueue(move || {
            let response = Prepared::load(action, agent, profile, prefs, until, &stop);
            let _ = tx.send(response);
            ctx.request_repaint();
        })?;
        Ok(Self {
            until,
            cancelled,
            receiver,
        })
    }
    pub fn poll(&self) -> Option<Result<Prepared, Fault>> {
        if Instant::now() >= self.until {
            return Some(Err(Fault::Timeout));
        }
        match self.receiver.try_recv() {
            Ok(value) => Some(value),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(Fault::Unavailable)),
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}

pub(super) struct Prepared {
    _helper: std::fs::File,
    pub profile: Profile,
    groups: String,
    displays: Option<Vec<(String, String)>>,
    group: Option<Vec<u8>>,
    pub ports: Option<Vec<String>>,
    pub preview: Option<Vec<Vec<Vec<u8>>>>,
}
impl Prepared {
    pub fn load(
        action: Command,
        agent: PathBuf,
        profile: Profile,
        prefs: Preferences,
        until: Instant,
        cancelled: &AtomicBool,
    ) -> Result<Self, Fault> {
        use Command::*;
        let check = || {
            if cancelled.load(Ordering::Acquire) || Instant::now() >= until {
                return Err(Fault::Timeout);
            }
            if !owner::active() {
                return Err(Fault::Denied);
            }
            Ok(())
        };
        check()?;
        let file = super::desktop_control::verified_helper(&agent)?;
        check()?;
        let run = |cmd: &mut std::process::Command| {
            check().map_err(|_| "Request expired.")?;
            owner::run_bounded(cmd, until, cancelled)
        };
        let validate = matches!(action, ConfigApply | ConfigRollback | Start);
        let coverage = validate && profile.requires_coverage(&prefs);
        let displays = if coverage || action == Displays {
            let data =
                run(native::command(&agent).arg("monitors")).map_err(|_| Fault::Unavailable)?;
            Some(super::Desktop::parse_displays(&data.stdout).map_err(|_| Fault::Unavailable)?)
        } else {
            None
        };
        let mut group = None;
        if validate {
            let out = native::with_profile(&profile.0, |path| {
                run(&mut super::profile_check(&agent, path, &prefs.groups))
            })
            .map_err(|_| Fault::Invalid)?;
            if !prefs.groups.is_empty() {
                group = Some(out.stdout)
            }
            if profile.value("away_action") == "system_screensaver" {
                let status = run(native::command(&agent).arg("screensaver-status"))
                    .map_err(|_| Fault::Unavailable)?;
                super::Desktop::check_saver(&status.stdout).map_err(|_| Fault::Denied)?;
            }
        }
        let preview = if action == EffectPreview {
            Some(native::preview_using(&agent, &profile.0, run).map_err(|_| Fault::Unavailable)?)
        } else {
            None
        };
        let ports = if matches!(action, RadarList | Identify | Recover | Flash) {
            check()?;
            #[cfg(test)]
            let ports = vec!["fixture".to_owned()];
            #[cfg(not(test))]
            let ports = native::discover(&agent).map_err(|_| Fault::Unavailable)?;
            Some(ports)
        } else {
            None
        };
        check()?;
        Ok(Self {
            _helper: file,
            profile,
            groups: prefs.groups,
            displays,
            group,
            ports,
            preview,
        })
    }
    pub fn check_scope(&mut self, desktop: &mut Desktop) -> Result<(), Fault> {
        if desktop.prefs.groups != self.groups {
            return Err(Fault::Conflict);
        }
        if let Some(choices) = self.displays.take() {
            desktop.install_displays(choices);
            if let Some(group) = self.group.take() {
                desktop.install_group(group).map_err(|_| Fault::Invalid)?
            }
            if self.profile.requires_coverage(&desktop.prefs) {
                desktop.require_coverage().map_err(|_| Fault::Denied)?
            }
        }
        Ok(())
    }
    pub fn check_draft(&self, path: &std::path::Path, groups: &str) -> Result<(), String> {
        if self.groups != groups
            || native::read(path, 8192)?.as_deref() != Some(self.profile.0.as_bytes())
        {
            return Err("The validated configuration changed.".into());
        }
        Ok(())
    }
}
