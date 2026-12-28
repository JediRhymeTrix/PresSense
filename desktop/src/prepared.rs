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

pub(super) enum Check {
    Action(Command),
    MediaOnly { source: Option<String> },
}

impl Desktop {
    pub(super) fn profile_check_for(&self, action: Command, draft: &Profile) -> Check {
        if matches!(action, Command::ConfigApply | Command::ConfigRollback)
            && self.prefs == self.saved_prefs
            && media_only(self.profile_source.as_deref().unwrap_or(super::DEFAULT_PROFILE), &draft.0)
        {
            Check::MediaOnly { source: self.profile_source.clone() }
        } else {
            Check::Action(action)
        }
    }
}

// Compare the complete profile, including unknown fields. Profile::set normalizes line endings.
fn media_only(before: &str, after: &str) -> bool {
    use crate::profile_fields::{MEDIA_ENABLED, MEDIA_RESUME, MEDIA_TOGGLE};
    let unrelated = |line: &&str| !line.split_once('=')
        .is_some_and(|(key, _)| matches!(key.trim(), MEDIA_ENABLED | MEDIA_TOGGLE | MEDIA_RESUME));
    before != after && before.lines().filter(unrelated).eq(after.lines().filter(unrelated))
        && [MEDIA_ENABLED, MEDIA_TOGGLE, MEDIA_RESUME].iter().any(|key| {
            crate::profile_fields::value(before, key) != crate::profile_fields::value(after, key)
        })
}

#[cfg(test)]
#[test]
fn media_only_proof_excludes_display_edits_and_unrelated_profile_changes() {
    let saved = "away_action=system_screensaver\npause_media_on_idle=true\n";
    let off = saved.replace("true", "false");
    assert!(media_only(saved, &off));
    assert!(media_only("away_action=sleep\n", "away_action=sleep\nmedia_pause_toggle=true\n"));
    assert!(!media_only(saved, &off.replace("system_screensaver", "sleep")));
    assert!(!media_only(saved, &format!("{off}absence_ms=5000\n")));
    assert!(!media_only(saved, saved));
}

#[test]
fn media_and_alerts_saved_together_update_the_same_live_monitor() {
    check_media_alert_batch("", b"C\nN\nC\nn\n");
}

#[test]
fn media_and_alert_failures_do_not_block_each_other() {
    check_media_alert_batch("n", b"C\nN\nC\n");
    check_media_alert_batch("C", b"C\nN\nn\n");
    check_media_alert_batch("Cn", b"C\nN\n");
}

#[cfg(test)]
fn check_media_alert_batch(reject_on_disable: &'static str, expected: &[u8]) {
    let root = tempfile::tempdir().unwrap();
    let ctx = eframe::egui::Context::default();
    let paths = native::Paths::new("unused".into(), root.path().to_owned(), true);
    let log = root.path().join("commands");
    let mut app = Desktop::new_inner(&ctx, paths.clone(), "unused".into(), true, false, true);
    app.input_demo = false;
    app.live = Some(native::Live::control_fixture(&app.prefs, "OS idle", &log));
    let owner = app.live.as_ref().unwrap().finished.clone();
    let mut rules = vec![serde_json::json!({}); 9];
    rules[0] = serde_json::json!({"toast": true});
    let on = serde_json::from_value(serde_json::Value::Array(rules)).unwrap();

    for enabled in [true, false] {
        if !enabled {
            app.live.as_mut().unwrap().reject_controls = reject_on_disable;
        }
        app.profile.set(crate::profile_fields::MEDIA_ENABLED, enabled);
        app.alert_draft = if enabled { on } else { Default::default() };
        let mut proof = Prepared::pipe_fixture(
            &std::env::current_exe().unwrap(), app.profile.clone(), app.prefs.clone(),
        );
        proof.check = app.profile_check_for(Command::ConfigApply, &app.profile);
        assert!(proof.media_only());
        proof.check_scope(&mut app).unwrap();
        app.save_ready(&ctx, Some(&proof));
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), app.profile.0);
        assert!(super::local_preferences(&paths.prefs).unwrap().notifications == app.alert_draft);
        let live = app.live.as_ref().unwrap();
        assert!(Arc::ptr_eq(&live.finished, &owner));
        assert_eq!(live.alerts.is_some(), enabled, "{}", app.notice);
    }
    drop(app.live.take());
    assert_eq!(std::fs::read(&log).unwrap(), expected, "{}", app.notice);
    for command in ['C', 'n'] {
        assert_eq!(app.notice.contains(&format!("Rejected {command}")), reject_on_disable.contains(command), "{}", app.notice);
    }
}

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
    #[cfg(test)]
    pub(super) fn pending_fixture() -> Self {
        let (_send, receiver) = mpsc::channel();
        Self {
            until: Instant::now() + Duration::from_secs(4),
            cancelled: Arc::new(AtomicBool::new(false)),
            receiver,
        }
    }

    pub fn launch(
        action: Check,
        agent: PathBuf,
        profile: Profile,
        prefs: Preferences,
        ctx: eframe::egui::Context,
    ) -> Result<Self, Fault> {
        Self::spawn(ctx, move |until, stop| Prepared::load(action, agent, profile, prefs, until, stop))
    }

    #[cfg(all(windows, feature = "developer-webhooks-transport", any(debug_assertions, pressense_transient)))]
    pub(super) fn launch_start_with_developer(
        paths: native::Paths, profile: Profile, prefs: Preferences,
        ctx: eframe::egui::Context, owner: crate::developer_live::LiveEvents, mark: Option<u64>,
    ) -> Result<Self, Fault> {
        Self::spawn(ctx, move |until, stop| {
            let may_observe = !prefs.paused;
            let mut proof = Prepared::load(Check::Action(Command::Start), paths.agent.clone(), profile,
                                           prefs, until, stop)?;
            if may_observe && Instant::now() < until && !stop.load(Ordering::Acquire) {
                // Optional-source refusal never prevents ordinary monitoring.
                proof.developer = mark.and_then(|mark| native::DeveloperLaunch::prepare(&paths, &owner, mark).ok().flatten());
            }
            if stop.load(Ordering::Acquire) || Instant::now() >= until { return Err(Fault::Timeout); }
            Ok(proof)
        })
    }

    pub(super) fn spawn(
        ctx: eframe::egui::Context,
        load: impl FnOnce(Instant, &AtomicBool) -> Result<Prepared, Fault> + Send + 'static,
    ) -> Result<Self, Fault> {
        let (tx, receiver) = mpsc::sync_channel(1);
        let until = Instant::now() + Duration::from_secs(4);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        ctx.request_repaint_after(Duration::from_secs(4));
        owner::enqueue(move || {
            let response = load(until, &stop);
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
    check: Check,
    pub profile: Profile,
    groups: String,
    displays: Option<Vec<(String, String)>>,
    group: Option<Vec<u8>>,
    pub ports: Option<Vec<String>>,
    pub preview: Option<Vec<Vec<Vec<u8>>>>,
    #[cfg(all(windows, feature = "developer-webhooks-transport", any(debug_assertions, pressense_transient)))]
    pub(super) developer: Option<native::DeveloperLaunch>,
}
impl Prepared {
    #[cfg(test)]
    pub(super) fn pipe_fixture(agent: &std::path::Path, profile: Profile, prefs: Preferences) -> Self {
        Self {
            _helper: std::fs::File::open(agent).unwrap(),
            check: Check::Action(Command::Start),
            profile,
            groups: prefs.groups,
            displays: None,
            group: None,
            ports: None,
            preview: None,
            #[cfg(all(windows, feature = "developer-webhooks-transport", any(debug_assertions, pressense_transient)))]
            developer: None,
        }
    }

    #[cfg(test)]
    pub(super) fn checked_fixture(desktop: &Desktop, profile: Profile) -> Self {
        let mut proof = Self::pipe_fixture(&desktop.paths.agent, profile, desktop.saved_prefs.clone());
        proof.check = desktop.profile_check_for(Command::ConfigApply, &proof.profile);
        proof
    }

    #[cfg(test)]
    pub(super) fn global_saver_fixture(desktop: &Desktop, profile: Profile, all_outputs: bool) -> Self {
        let mut prepared = Self::checked_fixture(desktop, profile);
        prepared.displays = Some(vec![("Display A".into(), "A".into()), ("Display B".into(), "B".into())]);
        prepared.group = Some(if all_outputs { b"A  opacity=90
B  opacity=90
".to_vec() }
            else { b"A  opacity=90
".to_vec() });
        prepared
    }

    pub fn load(
        action: Check,
        agent: PathBuf,
        profile: Profile,
        prefs: Preferences,
        until: Instant,
        cancelled: &AtomicBool,
    ) -> Result<Self, Fault> {
        Self::load_inner(action, agent, profile, prefs, until, cancelled, None)
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(super) fn load_global_snapshot(
        agent: PathBuf, profile: Profile, prefs: Preferences, until: Instant, cancelled: &AtomicBool,
        staged_manifest: &std::path::Path,
    ) -> Result<Self, Fault> {
        if prefs.groups.is_empty() || profile.value("away_action") != "system_screensaver" {
            return Err(Fault::Denied);
        }
        Self::load_inner(Check::Action(Command::ConfigApply), agent, profile, prefs, until, cancelled,
            Some(staged_manifest))
    }

    fn load_inner(
        action: Check, agent: PathBuf, profile: Profile, prefs: Preferences,
        until: Instant, cancelled: &AtomicBool, global_manifest: Option<&std::path::Path>,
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
        let self::Check::Action(command) = action else {
            native::with_profile(&profile.0, |path| run(&mut super::profile_check(&agent, path, "")))
                .map_err(|_| Fault::Invalid)?;
            check()?;
            return Ok(Self {
                _helper: file, check: action, profile, groups: prefs.groups,
                displays: None, group: None, ports: None, preview: None,
                #[cfg(all(windows, feature = "developer-webhooks-transport", any(debug_assertions, pressense_transient)))]
                developer: None,
            });
        };
        let validate = matches!(command, ConfigApply | ConfigRollback | Start);
        let coverage = validate && profile.requires_coverage(&prefs);
        let displays = if coverage || command == Displays {
            let data =
                run(native::command(&agent).arg("monitors")).map_err(|_| Fault::Unavailable)?;
            Some(super::Desktop::parse_displays(&data.stdout).map_err(|_| Fault::Unavailable)?)
        } else {
            None
        };
        let mut group = None;
        if validate {
            let out = native::with_profile(&profile.0, |path| {
                if let Some(manifest) = global_manifest {
                    run(native::command(&agent).arg("display-plan").arg(path).arg(manifest).arg("--global-only"))
                } else {
                    run(&mut super::profile_check(&agent, path, &prefs.groups))
                }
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
        let preview = if command == EffectPreview {
            Some(native::preview_using(&agent, &profile.0, run).map_err(|_| Fault::Unavailable)?)
        } else {
            None
        };
        let ports = if matches!(command, RadarList | Identify | Recover | Flash) {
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
            check: action,
            profile,
            groups: prefs.groups,
            displays,
            group,
            ports,
            preview,
            #[cfg(all(windows, feature = "developer-webhooks-transport", any(debug_assertions, pressense_transient)))]
            developer: None,
        })
    }
    pub fn media_only(&self) -> bool {
        matches!(self.check, Check::MediaOnly { .. })
    }

    pub fn check_scope(&mut self, desktop: &mut Desktop) -> Result<(), Fault> {
        if let Check::MediaOnly { source } = &self.check {
            if desktop.profile_source != *source || desktop.prefs != desktop.saved_prefs || !owner::active() {
                return Err(Fault::Conflict);
            }
        }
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
    #[cfg(any(debug_assertions, pressense_transient))]
    pub(super) fn check_profile_coverage(&self, prefs: &Preferences) -> Result<(), Fault> {
        let ids = self.selected_profile_ids(prefs)?;
        if self.profile.requires_coverage(prefs)
            && !self.displays.as_deref().is_some_and(|choices| Desktop::choices_cover(choices, &ids))
        {
            return Err(Fault::Denied);
        }
        Ok(())
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(super) fn selected_profile_ids(&self, prefs: &Preferences) -> Result<Vec<String>, Fault> {
        if self.groups != prefs.groups { return Err(Fault::Conflict); }
        let ids = if !prefs.groups.is_empty() {
            if !prefs.overlay.is_empty() { return Err(Fault::Conflict); }
            let plan = self.group.as_deref().ok_or(Fault::Invalid)?;
            let plan = std::str::from_utf8(plan).map_err(|_| Fault::Invalid)?;
            Desktop::group_ids_from_plan(plan).map_err(|_| Fault::Invalid)?
        } else if !prefs.overlay.is_empty() {
            vec![prefs.overlay.clone()]
        } else {
            Vec::new()
        };
        Ok(ids)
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
