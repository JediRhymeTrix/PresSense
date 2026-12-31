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

#[cfg(any(debug_assertions, pressense_transient))]
pub(super) struct ScopedSettingsSave {
    source: Option<String>,
    expected: [u8; 32],
    revision: crate::view_settings::Revision,
    topology: u64,
    until: Instant,
    cancelled: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<ScopedStage, String>>,
    reported_cancel: bool,
    scope: ScopedSaveScope,
}

#[cfg(any(debug_assertions, pressense_transient))]
enum ScopedSaveScope { Standard, StoppedSaver, OledRules, OledEnable, DisplayGroup }

#[cfg(any(debug_assertions, pressense_transient))]
enum ScopedStage {
    OverviewDeveloper(super::developer_view_preference::Stage),
    DisplayGroup {
        file: GroupPreferences,
        ids: Vec<String>,
        route: crate::view_topology::Proof,
    },
    ProfileNoop(native::ProfileWriter),
    StoppedProfile { file: super::StagedProfileEdit, profile: super::Profile, purpose: StoppedProfilePurpose },
    Shortcut(super::shortcut_save::Staged),
    SaverPolicy {
        file: super::StagedProfileEdit,
        _pinned_group: Option<crate::pinned_settings_file::PinnedLocalFile>,
        proof: super::prepared::Prepared,
        route: crate::view_topology::Proof,
    },
    ProtectionRule(crate::oled::StagedProtectionSettings),
    ProtectionEnable { prepared: crate::oled::PreparedProtection, route: crate::view_topology::Proof },
    ProtectionOff { file: crate::oled::StagedProtectionSettings, route: crate::view_topology::Proof },
    NotificationTheme { file: Option<native::StagedFile>, enabled: bool, _writer: native::ProfileWriter },
    Profile {
        file: super::StagedProfileEdit,
        proof: super::prepared::Prepared,
        topology_proof: Option<crate::view_topology::Proof>,
    },
    Notifications {
        file: Option<native::StagedFile>,
        next: ScopedPreference,
        _writer: native::ProfileWriter,
    },
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
struct GroupPreferences {
    replacement: native::StagedFile,
    prefs: crate::pinned_settings_file::PinnedLocalFile,
    profile: crate::pinned_settings_file::PinnedLocalFile,
    manifest: Option<crate::pinned_settings_file::PinnedLocalFile>,
    _writer: native::ProfileWriter,
    next: super::Preferences,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl GroupPreferences {
    fn stage(paths: &native::Paths, saved: &super::Preferences, original: Option<&str>,
             group: Option<&std::path::Path>, expected_manifest: Option<&[u8]>) -> Result<Self, String> {
        use crate::pinned_settings_file::{LeafMode, PinnedLocalFile};
        use std::ffi::OsStr;
        if paths.prefs != paths.root.join("desktop.json") || paths.profile != paths.root.join("presence.conf") {
            return Err("The owner settings location could not be verified.".into());
        }
        let mut prefs = PinnedLocalFile::open(&paths.root, OsStr::new("desktop.json"), LeafMode::ReplaceExclusive)?;
        let scoped = native::Paths::new(paths.agent.clone(), prefs.root().to_owned(), paths.portable);
        let writer = native::profile_writer_existing_plain(&scoped)?;
        let mut profile = PinnedLocalFile::open(&paths.root, OsStr::new("presence.conf"), LeafMode::ReadOnly)?;
        if profile.root() != prefs.root() { return Err("The owner settings directory changed.".into()); }
        prefs.pin_leaf()?;
        profile.pin_leaf()?;
        let saved_on_disk = match prefs.read()? {
            Some(bytes) if bytes.len() <= 4096 => serde_json::from_slice(&bytes)
                .map_err(|_| "Could not read the saved settings.")?,
            Some(_) => return Err("Settings exceed the size limit.".into()),
            None => super::Preferences::default(),
        };
        if saved_on_disk != *saved || profile.read()?.as_deref() != original.map(str::as_bytes) {
            return Err("Settings changed elsewhere. Reopen PresSense and try again.".into());
        }
        let manifest = match (group, expected_manifest) {
            (Some(group), Some(bytes)) if group.parent() == Some(paths.root.as_path()) => {
                let name = group.file_name().ok_or("The group file is invalid.")?;
                let mut pin = PinnedLocalFile::open(&paths.root, name, LeafMode::ReadOnly)?;
                pin.pin_leaf()?;
                if pin.root() != prefs.root() || pin.read()?.as_deref() != Some(bytes) {
                    return Err("The verified group changed before save.".into());
                }
                Some(pin)
            }
            (None, None) => None,
            _ => return Err("The group file is not owner-verified.".into()),
        };
        let mut next = saved.clone();
        next.overlay.clear();
        next.groups = match &manifest {
            Some(pin) => pin.path().to_str().ok_or("The display group path is unsupported.")?.into(),
            None => String::new(),
        };
        let bytes = serde_json::to_vec_pretty(&next).map_err(|_| "Could not prepare display preferences.")?;
        if bytes.len() > 4096 { return Err("Settings exceed the size limit.".into()); }
        let replacement = native::stage_file(prefs.path(), &bytes)?;
        Ok(Self { replacement, prefs, profile, manifest, _writer: writer, next })
    }

    fn commit(self, allowed: impl FnMut() -> bool) -> Result<super::Preferences, (String, bool)> {
        self.commit_with(allowed, |file, absent| if absent { file.commit_if_absent() } else { file.commit() })
    }

    fn commit_with(
        mut self, mut allowed: impl FnMut() -> bool,
        replace: impl FnOnce(native::StagedFile, bool) -> Result<(), String>,
    ) -> Result<super::Preferences, (String, bool)> {
        let deny = || ("The display group was not saved. Settings or the display layout changed.".to_owned(), false);
        let recheck = |file: &Self| -> Result<(), (String, bool)> {
            file.prefs.verify_unchanged().map_err(|_| deny())?;
            file.profile.verify_unchanged().map_err(|_| deny())?;
            if let Some(pin) = &file.manifest { pin.verify_unchanged().map_err(|_| deny())?; }
            Ok(())
        };
        recheck(&self)?;
        if !allowed() { return Err(deny()); }
        recheck(&self)?;
        // Keep the exclusive prefs leaf through the final foreground/topology
        // callback, then reopen the identities once more before replacement.
        if !allowed() { return Err(deny()); }
        recheck(&self)?;
        let absent = self.prefs.file_id().is_none();
        self.prefs.release_replacement_leaf().map_err(|_| deny())?;
        replace(self.replacement, absent).map_err(|_| (Desktop::display_group_reopen_message().into(), true))?;
        Ok(self.next)
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient), test))]
#[test]
fn generated_group_pinned_cas_rejects_revoke_and_file_change() {
    let root = tempfile::tempdir().unwrap();
    let paths = native::Paths::new(root.path().join("not-an-agent"), root.path().into(), true);
    let mut saved = super::Preferences::default();
    saved.overlay = "previous single display".into();
    let profile = "absence_ms=7000\n";
    std::fs::write(&paths.profile, profile).unwrap();
    let old = serde_json::to_vec(&saved).unwrap();
    std::fs::write(&paths.prefs, &old).unwrap();
    let group = paths.root.join("generated.groups");
    let bytes = b"display \"A\" \"-\" \"-\"\n";
    std::fs::write(&group, bytes).unwrap();
    assert!(GroupPreferences::stage(&paths, &saved, Some(profile), Some(&group), Some(b"wrong")).is_err());
    assert!(GroupPreferences::stage(&paths, &saved, Some("different"), Some(&group), Some(bytes)).is_err());
    let staged = GroupPreferences::stage(&paths, &saved, Some(profile), Some(&group), Some(bytes)).unwrap();
    let mut observations = 0;
    let refused = staged.commit(|| {
        observations += 1;
        assert!(std::fs::write(&paths.prefs, b"cannot write during permission callback").is_err());
        assert!(std::fs::rename(&paths.prefs, paths.root.join("cannot-move.json")).is_err());
        observations < 2
    });
    assert!(refused.is_err());
    assert_eq!(observations, 2);
    assert_eq!(std::fs::read(&paths.prefs).unwrap(), old);
    let ambiguous = GroupPreferences::stage(&paths, &saved, Some(profile), Some(&group), Some(bytes)).unwrap()
        .commit_with(|| true, |_, _| Err("fixture replacement returned an error".into()));
    assert!(matches!(ambiguous, Err((_, true))));
    let staged = GroupPreferences::stage(&paths, &saved, Some(profile), Some(&group), Some(bytes)).unwrap();
    let next = staged.commit(|| true).unwrap();
    assert!(next.overlay.is_empty());
    assert!(next.groups.ends_with("generated.groups"));
    assert!(GroupPreferences::stage(&paths, &saved, Some(profile), None, None).is_err());
    let cleared = GroupPreferences::stage(&paths, &next, Some(profile), None, None).unwrap()
        .commit(|| true).unwrap();
    assert!(cleared.groups.is_empty() && cleared.overlay.is_empty());
    assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), profile);
    assert_eq!(std::fs::read(&group).unwrap(), bytes);
}

#[cfg(all(windows, any(debug_assertions, pressense_transient), test))]
#[test]
fn generated_group_uncertain_write_fences_common_start_and_saver_cannot_clear() {
    let root = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let paths = native::Paths::new(root.path().join("never-executed"), root.path().into(), true);
    let mut app = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    app.saved_prefs.groups = "active.groups".into();
    app.profile = super::Profile("away_action=system_screensaver\n".into());
    assert!(!app.can_clear_display_group());
    app.profile = super::Profile("away_action=os_idle\n".into());
    app.profile_source = Some(app.profile.0.clone());
    app.prefs = app.saved_prefs.clone();
    assert!(app.can_clear_display_group());
    app.display_group_write_uncertain = true;
    app.begin_checked_start_using(&ctx, |_, _, _, _| panic!("must not run native validation under uncertainty"));
    assert!(app.display_start.is_none() && app.notice.contains("Quit and reopen"));
    assert!(app.launch_monitor(&ctx).err().unwrap().contains("Quit and reopen"));
    assert!(app.save_preferences().unwrap_err().contains("Quit and reopen"));
    app.hidden = true;
    app.closing = true;
    app.advance_dormant_quit(&ctx, Instant::now());
    assert!(app.resident_exit_ready);
    let reopened = Desktop::new_inner(&ctx, paths, std::path::PathBuf::new(), false, false, true);
    assert!(reopened.display_group_prefs_current());
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
enum StoppedProfilePurpose { Camera, Effects }


#[cfg(any(debug_assertions, pressense_transient))]
#[derive(Clone, Copy)]
enum ScopedPreference {
    Alerts(crate::alerts::Settings),
    StartOnLogin(bool),
    KeepInTray(bool),
}

#[cfg(any(debug_assertions, pressense_transient))]
impl ScopedPreference {
    fn apply(self, prefs: &mut super::Preferences) {
        match self {
            Self::Alerts(rules) => prefs.notifications = rules,
            Self::StartOnLogin(start) => prefs.start_at_login = start,
            Self::KeepInTray(keep) => prefs.tray = keep,
        }
    }
}

#[cfg(any(debug_assertions, pressense_transient))]
impl ScopedSettingsSave {
    // A stalled filesystem call cannot be forcibly interrupted safely. Tell
    // the renderer now, but keep the unique job slot until the worker exits.
    pub(super) fn cancellation_reported(&self) -> bool { self.reported_cancel }

    pub(super) fn take_cancelled_notice(&mut self) -> bool {
        self.cancelled.load(Ordering::Acquire) && !std::mem::replace(&mut self.reported_cancel, true)
    }
}

#[cfg(any(debug_assertions, pressense_transient))]
impl Drop for ScopedSettingsSave {
    fn drop(&mut self) { self.cancelled.store(true, Ordering::Release); }
}

#[cfg(any(debug_assertions, pressense_transient))]
use super::settings_view::{DisplayReading, SaverReading};

#[cfg(any(debug_assertions, pressense_transient))]
fn parse_view_saver(text: &str) -> Option<SaverReading> {
    let field = |prefix| {
        let mut matches = text.lines().filter_map(|line| line.strip_prefix(prefix));
        let value = matches.next()?;
        matches.next().is_none().then_some(value)
    };
    let enabled = field("Screen saving enabled: ")?;
    let configured = field("Configured saver path: ")?;
    if !matches!(enabled, "yes" | "no") || !matches!(configured, "yes" | "no") { return None; }
    if enabled != "yes" || configured != "yes" { return Some(SaverReading::NotConfigured); }
    let dismissal = field("Automatic dismissal profile: ").and_then(|value| value.split_once(". ").map(|(profile, _)| profile));
    Some(match (field("Secure resume: "), dismissal) {
        (Some("yes"), _) => SaverReading::SecureResume,
        (Some("no"), Some("Wallpaper Engine")) => SaverReading::CompatibleProfile,
        (Some("no"), Some("unsupported")) => SaverReading::ManualDismissal,
        _ => SaverReading::Unconfirmed,
    })
}


#[cfg(any(debug_assertions, pressense_transient))]
pub(super) struct ScopedDisplayCheck {
    until: Instant,
    pending: mpsc::Receiver<DisplayReading>,
    stop: Arc<AtomicBool>,
}

#[cfg(any(debug_assertions, pressense_transient))]
impl Drop for ScopedDisplayCheck {
    fn drop(&mut self) { self.stop.store(true, Ordering::Release); }
}

#[cfg(any(debug_assertions, pressense_transient))]
impl ScopedDisplayCheck {
    pub(super) fn result(&self) -> Option<DisplayReading> {
        if Instant::now() >= self.until { return Some(DisplayReading { outputs: None, saver: None }); }
        match self.pending.try_recv() {
            Ok(report) => Some(report),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(DisplayReading { outputs: None, saver: None }),
        }
    }
}

#[cfg(any(debug_assertions, pressense_transient))]
fn spawn_display_read(
    reply: mpsc::SyncSender<DisplayReading>,
    repaint: egui::Context,
    until: Instant,
    cancel: Arc<AtomicBool>,
    read: impl FnOnce(&AtomicBool) -> DisplayReading + Send + 'static,
) -> Option<()> {
    static FLIGHT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    std::thread::Builder::new().name("view display status".into()).spawn(move || {
        if let Ok(_flight) = FLIGHT.try_lock() {
            if !cancel.load(Ordering::Acquire) && Instant::now() < until {
                let result = read(&cancel);
                if !cancel.load(Ordering::Acquire) && Instant::now() < until {
                    let _ = reply.send(result);
                }
            }
        }
        // Report completion/rejection before the wake, even if no result.
        drop(reply);
        repaint.request_repaint();
    }).ok().map(|_| ())
}

#[cfg(any(debug_assertions, pressense_transient))]
impl Desktop {
    pub(super) fn check_view_display(&self, ctx: &egui::Context) -> Option<ScopedDisplayCheck> {
        if self.input_demo || self.split_stopped_fixture || native::simulation_active() || self.closing { return None; }
        let helper = self.paths.agent.clone();
        let until = Instant::now() + Duration::from_secs(4);
        let repaint = self.worker_context(ctx);
        let worker_repaint = repaint.clone();
        let (reply, pending) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        spawn_display_read(reply, worker_repaint, until, cancel, move |cancel| {
            let outputs = crate::view_topology::bounded_capture(until.min(Instant::now() + Duration::from_millis(250)))
                .map(|routes| routes.count());
            let saver = owner::run_bounded(&mut native::command(&helper).arg("screensaver-status"), until, cancel)
                .ok().and_then(|result| String::from_utf8(result.stdout).ok())
                .and_then(|text| parse_view_saver(&text));
            DisplayReading { outputs, saver }
        })?;
        repaint.request_repaint_after(Duration::from_secs(4));
        Some(ScopedDisplayCheck { until, pending, stop })
    }

    pub(super) fn effect_edit_ready(&self) -> bool {
        !self.closing && !self.input_demo && !self.split_stopped_fixture && self.live.is_none()
            && !native::retiring() && self.camera_task.is_none() && !self.wizard.open
            && self.profile.value("away_action") == "os_idle"
            && self.scoped_settings_ready()
            && self.profile.0 == self.profile_source.as_deref().unwrap_or(super::DEFAULT_PROFILE)
    }

    pub(super) fn camera_selection_ready(&self) -> bool {
        !self.closing && !self.input_demo && !self.split_stopped_fixture && self.live.is_none()
            && !native::retiring() && self.camera_task.is_none() && !self.wizard.open
            && !self.split_tune.owns_device()
            && self.profile.value("camera_master") != "true"
            && self.scoped_settings_ready()
            && self.profile.0 == self.profile_source.as_deref().unwrap_or(super::DEFAULT_PROFILE)
    }

    pub(super) fn prepare_camera_selection(
        &self, id: &str, expected: [u8; 32], ctx: &egui::Context,
    ) -> Result<ScopedSettingsSave, String> {
        if !self.camera_selection_ready() || self.view_profile_revision() != expected
            || id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("Stop monitoring and turn off camera checks before changing the selected camera.".into());
        }
        let mut profile = self.profile.clone();
        if profile.value("camera_device") != id { profile.set("camera_device", id); }
        self.prepare_stopped_profile(profile, StoppedProfilePurpose::Camera, expected, ctx)
    }

    fn prepare_stopped_profile(
        &self, profile: super::Profile, purpose: StoppedProfilePurpose, expected: [u8; 32], ctx: &egui::Context,
    ) -> Result<ScopedSettingsSave, String> {
        let paths = self.paths.clone();
        let prefs = self.saved_prefs.clone();
        let source = self.profile_source.clone();
        let old = source.clone();
        let repaint = self.worker_context(ctx);
        let until = Instant::now() + Duration::from_secs(3);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let (send, result) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("stopped profile edit".into()).spawn(move || {
            let parse = (|| {
                if stop.load(Ordering::Acquire) || Instant::now() >= until { return Err("Settings edit expired.".into()); }
                if profile.0 != old.as_deref().unwrap_or(super::DEFAULT_PROFILE) {
                    native::with_profile(&profile.0, |path| {
                        owner::run_bounded(&mut native::command(&paths.agent).arg("validate").arg(path), until, &stop)
                            .map(|_| ())
                    })?;
                }
                let file = super::StagedProfileEdit::prepare(&paths, super::ProfileEdit {
                    draft: &profile.0, expected: old.as_deref(),
                }, &prefs)?;
                Ok(ScopedStage::StoppedProfile { file, profile, purpose })
            })();
            let _ = send.send(parse);
            repaint.request_repaint();
        }).map_err(|_| "Settings edit is busy. Try again.".to_owned())?;
        self.worker_context(ctx).request_repaint_after(Duration::from_secs(3));
        Ok(ScopedSettingsSave { source, expected, revision: crate::view_settings::Revision::Profile,
            topology: self.profile_topology_epoch, until, cancelled, result, reported_cancel: false, scope: ScopedSaveScope::Standard })
    }

    pub(super) fn stopped_saver_ready(&self) -> bool {
        self.ready_for_profile_change() && !self.split_stopped_fixture && self.live.is_none()
            && !native::retiring() && !crate::view_camera::test_active() && self.display_save.is_none()
            && self.display_start.is_none() && self.monitor_drain.is_none()
            && self.profile.0 == self.profile_source.as_deref().unwrap_or(super::DEFAULT_PROFILE)
    }

    pub(super) fn prepare_stopped_saver(&self, expected: [u8; 32], ctx: &egui::Context)
        -> Result<ScopedSettingsSave, String>
    {
        if !self.stopped_saver_ready() || self.view_profile_revision() != expected {
            return Err("Stop monitoring and check displays before choosing System Screensaver.".into());
        }
        let paths = self.paths.clone();
        let prefs = self.saved_prefs.clone();
        let source = self.profile_source.clone();
        let old = source.clone();
        let mut profile = self.profile.clone();
        if profile.value("away_action") != "system_screensaver" { profile.set("away_action", "system_screensaver"); }
        let until = Instant::now() + Duration::from_secs(4);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let repaint = self.worker_context(ctx);
        let (send, result) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("stopped screensaver profile validation".into()).spawn(move || {
            let checked = (|| {
                let current = || !stop.load(Ordering::Acquire) && Instant::now() < until;
                let capture = || crate::view_topology::bounded_capture(until.min(Instant::now() + Duration::from_millis(250)))
                    .ok_or("Cannot verify the active displays. Check the display connection and try again.");
                let before = capture()?;
                if !current() { return Err("The screensaver check expired.".into()); }
                let group = (!prefs.groups.is_empty()).then(||
                    crate::view_group_manifest::Snapshot::capture(std::path::Path::new(&prefs.groups))).transpose()?;
                let load_failed = |_| "Could not verify the screensaver or the display group uses profile overrides. Check standard Settings.".to_owned();
                let proof = if let Some(group) = &group {
                    group.compiled_with(|manifest| super::prepared::Prepared::load_global_snapshot(
                        paths.agent.clone(), profile, prefs.clone(), until, &stop, manifest).map_err(load_failed))?
                } else {
                    super::prepared::Prepared::load(super::prepared::Check::Action(crate::control::Command::ConfigApply),
                        paths.agent.clone(), profile, prefs.clone(), until, &stop).map_err(load_failed)?
                };
                proof.check_profile_coverage(&prefs).map_err(|_| "Select every active display before choosing System Screensaver.")?;
                if !current() { return Err("The screensaver check expired.".into()); }
                let observed = Instant::now();
                let after = capture()?;
                let selected = proof.selected_profile_ids(&prefs)
                    .map_err(|_| "The selected displays could not be verified.")?;
                if !after.covers_ids(&selected) {
                    return Err("The selected displays differ from the current display layout. Check displays and try again.".into());
                }
                let route = crate::view_topology::Proof::match_reads(before, after, observed)
                    .ok_or("The active display layout changed. Check displays and try again.")?;
                let pinned_group = group.as_ref().map(crate::view_group_manifest::Snapshot::repin_for_commit).transpose()?;
                if !current() { return Err("The screensaver check expired.".into()); }
                let file = super::StagedProfileEdit::prepare(&paths, super::ProfileEdit {
                    draft: &proof.profile.0, expected: old.as_deref(),
                }, &prefs)?;
                Ok(ScopedStage::SaverPolicy { file, _pinned_group: pinned_group, proof, route })
            })();
            let _ = send.send(checked);
            repaint.request_repaint();
        }).map_err(|_| "The display check is busy. Try again.")?;
        self.worker_context(ctx).request_repaint_after(Duration::from_secs(4));
        Ok(ScopedSettingsSave { source, expected, revision: crate::view_settings::Revision::Profile,
            topology: self.profile_topology_epoch, until, cancelled, result, reported_cancel: false, scope: ScopedSaveScope::StoppedSaver })
    }

    pub(super) fn scoped_oled_rules_ready(&self) -> bool {
        self.ready_for_profile_change() && !self.split_stopped_fixture
            && self.display_save.is_none() && self.display_start.is_none() && self.monitor_drain.is_none()
            && self.oled.scoped_rules_available()
    }

    pub(super) fn scoped_oled_enable_ready(&self) -> bool {
        self.scoped_oled_rules_ready() && self.oled.scoped_enable_available()
    }

    fn prepare_oled_enable(&self, expected: [u8; 32], allow_brightness: bool, ctx: &egui::Context)
        -> Result<ScopedSettingsSave, String>
    {
        let revision = crate::view_settings::Revision::Protection;
        if !self.scoped_oled_enable_ready() || self.scoped_revision(revision) != expected {
            return Err("Check your screen settings and wait for any brightness restoration.".into());
        }
        let paths = self.paths.clone();
        let saved = self.oled.settings.clone();
        let plan = crate::view_oled_rules::enable_plan(&saved, allow_brightness)?;
        let source = self.profile_source.clone();
        let repaint = self.worker_context(ctx);
        let until = Instant::now() + Duration::from_secs(4);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let (send, result) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("OLED start checks".into()).spawn(move || {
            let staged = (|| {
                let current = || !stop.load(Ordering::Acquire) && Instant::now() < until;
                let capture = || crate::view_topology::bounded_blackout_capture(until.min(Instant::now() + Duration::from_millis(250)))
                    .ok_or("Could not verify the active displays. Check the display connection.");
                if !current() { return Err("The OLED check expired.".into()); }
                let first = capture()?;
                if !first.supports_oled(&plan.all, &plan.sdr) {
                    return Err("A selected screen can't use its saved mode. Check the connection and use SDR for brightness controls.".into());
                }
                if !current() { return Err("The OLED check expired.".into()); }
                let observed = Instant::now();
                let last = capture()?;
                if !last.supports_oled(&plan.all, &plan.sdr) {
                    return Err("OLED screen selection changed. Check displays and try again.".into());
                }
                let route = crate::view_topology::Proof::match_reads(first, last, observed)
                    .ok_or("The active display layout changed. Try again.")?;
                if !current() { return Err("The OLED check expired.".into()); }
                let prepared = crate::oled::PreparedProtection::stage(&paths, &saved, allow_brightness)?;
                Ok(ScopedStage::ProtectionEnable { prepared, route })
            })();
            let _ = send.send(staged);
            repaint.request_repaint();
        }).map_err(|_| "OLED protection is busy. Try again.".to_owned())?;
        self.worker_context(ctx).request_repaint_after(Duration::from_secs(4));
        Ok(ScopedSettingsSave { source, expected, revision, topology: self.profile_topology_epoch,
            until, cancelled, result, reported_cancel: false, scope: ScopedSaveScope::OledEnable })
    }

    pub(super) fn prepare_oled_rule_change(&self, change: crate::view_oled_rules::RuleChange,
        expected: [u8; 32], ctx: &egui::Context) -> Result<ScopedSettingsSave, String>
    {
        self.prepare_oled_offline_change(expected, ctx, move |paths, saved| {
            crate::oled::StagedProtectionSettings::prepare_rule_change(paths, saved, change)
        })
    }

    fn prepare_oled_offline_change(&self, expected: [u8; 32], ctx: &egui::Context,
        stage: impl FnOnce(&crate::native::Paths, &crate::oled::Settings)
            -> Result<crate::oled::StagedProtectionSettings, String> + Send + 'static)
        -> Result<ScopedSettingsSave, String>
    {
        let revision = crate::view_settings::Revision::Protection;
        if !self.scoped_oled_rules_ready() || self.scoped_revision(revision) != expected {
            return Err("Turn protection off and wait for restoration before editing its settings.".into());
        }
        let paths = self.paths.clone();
        let saved = self.oled.settings.clone();
        let source = self.profile_source.clone();
        let repaint = self.worker_context(ctx);
        let until = Instant::now() + Duration::from_secs(4);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let (send, result) = mpsc::sync_channel(1);
        owner::enqueue(move || {
            let staged = if stop.load(Ordering::Acquire) || Instant::now() >= until {
                Err("The OLED settings check expired.".into())
            } else {
                stage(&paths, &saved).map(ScopedStage::ProtectionRule)
            };
            let _ = send.send(staged);
            repaint.request_repaint();
        }).map_err(|_| "OLED settings are busy. Try again.")?;
        self.worker_context(ctx).request_repaint_after(Duration::from_secs(4));
        Ok(ScopedSettingsSave { source, expected, revision, topology: self.profile_topology_epoch,
            until, cancelled, result, reported_cancel: false, scope: ScopedSaveScope::OledRules })
    }

    pub(super) fn prepare_oled_screen_change(&self, change: crate::view_oled_rules::ScreenChange,
        expected: [u8; 32], ctx: &egui::Context) -> Result<ScopedSettingsSave, String>
    {
        self.prepare_oled_offline_change(expected, ctx, move |paths, saved| {
            // The list proves what the user chose; the fresh native check
            // proves it still exists before opening any writer lock or file.
            if let crate::view_oled_rules::ScreenChange::Add(id) = &change {
                if !crate::view_topology::bounded_blackout_capture(Instant::now() + Duration::from_millis(250))
                    .is_some_and(|routes| routes.contains_blackout_ids(std::slice::from_ref(id)))
                {
                    return Err("The selected display is no longer available for blackout.".into());
                }
            }
            crate::oled::StagedProtectionSettings::prepare_screen_change(paths, saved, change)
        })
    }


    pub(super) fn can_clear_display_group(&self) -> bool {
        !self.saved_prefs.groups.is_empty() && !self.profile.requires_coverage(&Default::default())
    }

    pub(super) fn display_group_ready(&self) -> bool {
        self.ready_for_profile_change() && !self.split_stopped_fixture && self.live.is_none()
            && !native::retiring() && self.display_save.is_none() && self.display_start.is_none()
            && self.monitor_drain.is_none() && !crate::view_camera::test_active()
    }

    pub(super) fn prepare_display_group(
        &self, edit: crate::display_group_owner::Edit, request: crate::view_settings::Request,
        native_topology: u64, ctx: &egui::Context,
    ) -> Result<ScopedSettingsSave, String> {
        use crate::display_group_owner as groups;
        let revision = crate::view_settings::Revision::Preferences;
        let expected = request.expected_revision;
        if edit == crate::display_group_owner::Edit::ClearGroup && !self.can_clear_display_group() {
            return Err("Choose OS idle before clearing a group required by System Screensaver.".into());
        }
        if request.generation == 0 || request.focus_epoch == 0 || !self.display_group_ready() || self.scoped_revision(revision) != expected {
            return Err("Settings changed or monitoring is running. Try again with monitoring stopped.".into());
        }
        let source = self.profile_source.clone();
        let original = source.clone();
        let profile = self.profile.clone();
        let paths = self.paths.clone();
        let saved = self.saved_prefs.clone();
        let topology = self.profile_topology_epoch;
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let until = Instant::now() + Duration::from_secs(4);
        let repaint = self.worker_context(ctx);
        let (send, result) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("verify display group".into()).spawn(move || {
            let stage = (|| {
                let current = || !stop.load(Ordering::Acquire) && Instant::now() < until;
                let capture = || crate::view_topology::bounded_capture(
                    until.min(Instant::now() + Duration::from_millis(250)))
                    .ok_or("The active display layout could not be verified.");
                if !current() { return Err("Display group check expired.".into()); }
                let before = capture()?;
                let ids = before.screen_reading().into_iter().map(|screen| screen.id).collect::<Vec<_>>();
                if !before.covers_ids(&ids) { return Err("The physical displays could not all be identified.".into()); }
                let snapshot = groups::Revision {
                    // The resident independently enforces complete SHA-256
                    // prefs revision and focus generation at final CAS.
                    view: request.generation,
                    settings: u64::from_le_bytes(expected[..8].try_into().expect("fixed revision")).max(1),
                    topology: native_topology.max(1), active_outputs: Some(ids),
                    current_group: (!saved.groups.is_empty()).then(|| saved.groups.clone().into()),
                };
                let pending = groups::Pending::prepare(snapshot.clone(), edit, Instant::now())
                    .map_err(|_| "Choose at least two active displays or clear an existing group.")?;
                let manifest = pending.generated_candidate().map(<[u8]>::to_vec);
                let scratch = tempfile::tempdir().map_err(|_| "The group check could not create a temporary copy.")?;
                let mut proposed = saved.clone();
                proposed.overlay.clear();
                proposed.groups = if let Some(bytes) = pending.generated_candidate() {
                    let path = scratch.path().join("candidate.groups");
                    std::fs::write(&path, bytes).map_err(|_| "The group candidate could not be prepared.")?;
                    path.into_os_string().into_string().map_err(|_| "The group candidate path is unsupported.")?
                } else { String::new() };
                let selected = if proposed.groups.is_empty() {
                    let _agent = super::desktop_control::verified_helper(&paths.agent)
                        .map_err(|_| "The installed native validator could not be verified.")?;
                    native::with_profile(&profile.0, |path| {
                        owner::run_bounded(&mut super::profile_check(&paths.agent, path, ""), until, &stop)
                            .map(|_| ())
                    })?;
                    Vec::new()
                } else {
                    let copy = crate::view_group_manifest::Snapshot::capture(std::path::Path::new(&proposed.groups))?;
                    let pin = copy.repin_for_commit()?;
                    if pin.read()?.as_deref() != manifest.as_deref() {
                        return Err("The generated display group changed before validation.".into());
                    }
                    let proof = super::prepared::Prepared::load(
                        super::prepared::Check::Action(crate::control::Command::ConfigApply),
                        paths.agent.clone(), profile, proposed.clone(), until, &stop)
                        .map_err(|_| "The native display group plan could not be verified.")?;
                    proof.check_profile_coverage(&proposed)
                        .map_err(|_| "The native plan did not cover every active display.")?;
                    proof.selected_profile_ids(&proposed)
                        .map_err(|_| "The native plan did not return a valid display group.")?
                };
                let observed = Instant::now();
                let after = capture()?;
                if !selected.is_empty() && !after.covers_ids(&selected) {
                    return Err("The native display plan and current displays do not match.".into());
                }
                let current_snapshot = groups::Revision {
                    active_outputs: Some(after.screen_reading().into_iter().map(|screen| screen.id).collect()),
                    ..snapshot
                };
                let route = crate::view_topology::Proof::match_reads(before, after, observed)
                    .ok_or("The display layout changed. Try again.")?;
                let checked = pending.checked(&current_snapshot, Instant::now(),
                    (!proposed.groups.is_empty()).then_some(selected.as_slice()))
                    .map_err(|_| "The display group changed or failed validation.")?;
                use crate::pinned_settings_file::{LeafMode, PinnedLocalFile};
                let _root_pin = PinnedLocalFile::open(&paths.root, std::ffi::OsStr::new("desktop.json"), LeafMode::ReadOnly)?;
                let mut staged = None;
                checked.commit(&current_snapshot, Instant::now(), |name, bytes| groups::stage_owned(&paths.root, name, bytes),
                    || current() && route.recent(Instant::now()), |group| {
                        staged = Some(GroupPreferences::stage(&paths, &saved, original.as_deref(), group, manifest.as_deref()));
                        Ok(())
                    }).map_err(|_| "Display group changed before save. Try again.")?;
                let file = staged.ok_or("The display group was not staged.")??;
                Ok(ScopedStage::DisplayGroup { file, ids: selected, route })
            })();
            let _ = send.send(stage);
            repaint.request_repaint();
        }).map_err(|_| "The display group check is busy.".to_owned())?;
        self.worker_context(ctx).request_repaint_after(Duration::from_secs(4));
        Ok(ScopedSettingsSave { source, expected, revision, topology, until, cancelled, result,
            reported_cancel: false, scope: ScopedSaveScope::DisplayGroup })
    }

    pub(super) fn prepare_scoped_settings(
        &self,
        edit: crate::view_settings::Edit,
        expected: [u8; 32],
        ctx: &egui::Context,
    ) -> Result<ScopedSettingsSave, String> {
        use super::settings_view::ProfileEdit;
        use crate::view_settings::Edit;
        match edit {
            Edit::OledPlaybackOnly(enabled) => return self.prepare_oled_offline_change(expected, ctx, move |paths, saved| {
                crate::oled::StagedProtectionSettings::prepare_playback_only(paths, saved, enabled)
            }),
            Edit::OledSoftwareEnable => return self.prepare_oled_enable(expected, false, ctx),
            Edit::OledBrightnessEnable => return self.prepare_oled_enable(expected, true, ctx),
            Edit::OledScreen(change) => return self.prepare_oled_screen_change(
                crate::view_oled_rules::ScreenChange::Edit(change), expected, ctx),
            Edit::OledScreenRemove(index) => return self.prepare_oled_screen_change(
                crate::view_oled_rules::ScreenChange::Remove(index), expected, ctx),
            Edit::OledRule(change) => return self.prepare_oled_rule_change(
                crate::view_oled_rules::RuleChange::Edit(change), expected, ctx),
            Edit::OledRemove(index) => return self.prepare_oled_rule_change(
                crate::view_oled_rules::RuleChange::Remove(index), expected, ctx),
            _ => {}
        }

        if let Edit::EffectDraft(draft) = edit {
            if !self.effect_edit_ready() || self.view_profile_revision() != expected {
                return Err("Stop monitoring before editing effects.".into());
            }
            let mut profile = self.profile.clone();
            draft.apply(&mut profile).ok_or("Effect settings are invalid.")?;
            return self.prepare_stopped_profile(profile, StoppedProfilePurpose::Effects, expected, ctx);
        }
        let revision = edit.revision();
        let supported = match edit {
            Edit::Profile(ProfileEdit::Timing(patch)) => patch != Default::default(),
            Edit::Profile(ProfileEdit::Media(patch)) => patch != Default::default(),
            Edit::Profile(ProfileEdit::DisplayPolicy(policy)) => policy == super::settings_view::DisplayPolicy::SystemIdle,
            Edit::Profile(ProfileEdit::Camera(patch)) => patch != Default::default(),
            Edit::Profile(ProfileEdit::Power(patch)) => patch != Default::default(),
            Edit::Notifications(rules) => rules.valid_for_view() && !native::alerts_retiring(),
            Edit::NotificationTheme(_) => true,
            Edit::OverviewDebug(_) => self.overview_debug_saved.is_some(),
            Edit::StartMonitoringAtLogin(_) => self.background_state().can_edit_start_monitoring(),
            Edit::KeepInTrayOnClose(_) => self.tray.is_some() && !self.split_stopped_fixture,
            Edit::OledOff => self.oled.scoped_off_available(),
            Edit::OledPlaybackOnly(_) | Edit::OledSoftwareEnable | Edit::OledBrightnessEnable | Edit::OledScreen(_) | Edit::OledScreenRemove(_) | Edit::OledScreensDiscover | Edit::OledScreenAdd(_) | Edit::OledRule(_) | Edit::OledChooseOverrides(_) | Edit::OledScreenOverride(_) | Edit::OledRemove(_) | Edit::OledDiscoverApps | Edit::OledCaptureApp | Edit::OledAdd(_) => false,
            Edit::Shortcut(_) => !self.split_stopped_fixture,
            Edit::UpdateInformation(_, _) | Edit::QuickAccess(_) | Edit::Preview(_) | Edit::DisplayGroup(_) | Edit::CheckDisplayStatus | Edit::PrepareSleep(_) | Edit::ConfirmSleep(_) | Edit::CheckWakeRoute { .. } | Edit::ConfirmWakeContinuity { .. } | Edit::SwitchInput(_) | Edit::ScanInput(_) | Edit::DiscoverInputMonitors | Edit::ScanDiscoveredMonitor(_) | Edit::AssignInput(_) | Edit::RemoveInput(_) | Edit::TuneDraft(_) | Edit::TuneConnection(_) | Edit::Startup(_) | Edit::SetupDraft(_) | Edit::SetupCheck(_) | Edit::SaveSystemSaver(_) | Edit::EffectDraft(_) | Edit::EffectPreview | Edit::DiscoverCameras | Edit::SelectCamera(_) | Edit::VerifyCamera(_) => false,
        };
        if !supported || !self.scoped_settings_ready() || self.scoped_revision(revision) != expected {
            return Err("Settings changed or are busy. Refresh and try again.".into());
        }
        let proposed = match edit {
            Edit::Profile(profile) => Some(self.proposed_settings_profile(profile)?),
            Edit::Notifications(_) | Edit::NotificationTheme(_) | Edit::OverviewDebug(_) | Edit::StartMonitoringAtLogin(_) | Edit::UpdateInformation(_, _) | Edit::QuickAccess(_) | Edit::Preview(_) | Edit::OledOff | Edit::OledPlaybackOnly(_) | Edit::OledSoftwareEnable | Edit::OledBrightnessEnable | Edit::OledScreen(_) | Edit::OledScreenRemove(_) | Edit::OledScreensDiscover | Edit::OledScreenAdd(_) | Edit::OledRule(_) | Edit::OledChooseOverrides(_) | Edit::OledScreenOverride(_) | Edit::OledRemove(_) | Edit::OledDiscoverApps | Edit::OledCaptureApp | Edit::OledAdd(_) | Edit::DisplayGroup(_) | Edit::CheckDisplayStatus | Edit::PrepareSleep(_) | Edit::ConfirmSleep(_) | Edit::CheckWakeRoute { .. } | Edit::ConfirmWakeContinuity { .. } | Edit::SwitchInput(_) | Edit::ScanInput(_) | Edit::DiscoverInputMonitors | Edit::ScanDiscoveredMonitor(_) | Edit::AssignInput(_) | Edit::RemoveInput(_) | Edit::TuneDraft(_) | Edit::TuneConnection(_) | Edit::Startup(_) | Edit::SetupDraft(_) | Edit::SetupCheck(_) | Edit::SaveSystemSaver(_) | Edit::EffectDraft(_) | Edit::EffectPreview | Edit::DiscoverCameras | Edit::SelectCamera(_) | Edit::VerifyCamera(_) | Edit::Shortcut(_) | Edit::KeepInTrayOnClose(_) => None,
        };
        let paths = self.paths.clone();
        let prefs = self.saved_prefs.clone();
        let saved_theme = self.match_theme;
        let developer_saved = self.overview_debug_saved.clone();
        let oled = matches!(edit, Edit::OledOff).then(|| self.oled.settings.clone());
        let source = self.profile_source.clone();
        let old = source.clone();
        let check = proposed.as_ref().map(|draft| self.profile_check_for(crate::control::Command::ConfigApply, draft));
        let repaint = self.worker_context(ctx);
        let until = Instant::now() + Duration::from_secs(4);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let (send, result) = mpsc::sync_channel(1);
        if matches!(edit, Edit::Shortcut(binding) if binding.index() == crate::shortcuts::HDR)
            && !self.hdr_shortcut_visible() {
            return Err("HDR format management is off.".into());
        }
        let shortcut = matches!(edit, Edit::Shortcut(_)).then(|| super::shortcut_save::Admission::capture(self, ctx));
        let shortcut_worker = shortcut.is_some();
        let run = move || {
            let stage = (|| {
                if stop.load(Ordering::Acquire) || Instant::now() >= until {
                    return Err("Settings not saved. The check expired.".into());
                }
                match edit {
                    Edit::Notifications(next) => return Self::stage_scoped_preferences(&paths, &prefs, old.as_deref(), ScopedPreference::Alerts(next)),
                    Edit::StartMonitoringAtLogin(start) => return Self::stage_scoped_preferences(&paths, &prefs, old.as_deref(), ScopedPreference::StartOnLogin(start)),
                    Edit::OverviewDebug(enabled) => return developer_saved.as_ref().ok_or("Developer Settings could not be verified.")?.stage(&paths, enabled).map(ScopedStage::OverviewDeveloper),
                    Edit::KeepInTrayOnClose(keep) => return Self::stage_scoped_preferences(&paths, &prefs, old.as_deref(), ScopedPreference::KeepInTray(keep)),
                    Edit::NotificationTheme(next) => return Self::stage_notification_theme(&paths, &prefs, old.as_deref(), saved_theme, next),
                    Edit::UpdateInformation(_, _) | Edit::QuickAccess(_) | Edit::Preview(_) | Edit::DisplayGroup(_) | Edit::CheckDisplayStatus | Edit::PrepareSleep(_) | Edit::ConfirmSleep(_) | Edit::CheckWakeRoute { .. } | Edit::ConfirmWakeContinuity { .. } | Edit::SwitchInput(_) | Edit::ScanInput(_) | Edit::DiscoverInputMonitors | Edit::ScanDiscoveredMonitor(_) | Edit::AssignInput(_) | Edit::RemoveInput(_) | Edit::TuneDraft(_) | Edit::TuneConnection(_) | Edit::Startup(_) | Edit::SetupDraft(_) | Edit::SetupCheck(_) | Edit::SaveSystemSaver(_) | Edit::EffectDraft(_) | Edit::EffectPreview | Edit::DiscoverCameras | Edit::SelectCamera(_) | Edit::VerifyCamera(_) => return Err("This is not a saved setting.".into()),
                    Edit::Shortcut(edit) => return shortcut.ok_or("Shortcut source unavailable.")?
                        .stage(edit, until, &stop).map(ScopedStage::Shortcut),
                    Edit::OledPlaybackOnly(_) | Edit::OledSoftwareEnable | Edit::OledBrightnessEnable | Edit::OledScreen(_) | Edit::OledScreenRemove(_) | Edit::OledScreensDiscover | Edit::OledScreenAdd(_) | Edit::OledRule(_) | Edit::OledChooseOverrides(_) | Edit::OledScreenOverride(_) | Edit::OledRemove(_) | Edit::OledDiscoverApps | Edit::OledCaptureApp | Edit::OledAdd(_) => {
                        return Err("This OLED action is not available through this settings request.".into());
                    }
                    Edit::OledOff => {
                        use crate::view_topology::{Proof, bounded_capture};
                        let recent_read = || bounded_capture(until.min(Instant::now() + Duration::from_millis(250)));
                        let initial = recent_read()
                            .ok_or("OLED protection not changed. Could not verify the active display route.")?;
                        if stop.load(Ordering::Acquire) || Instant::now() >= until {
                            return Err("OLED protection not changed. The check expired.".into());
                        }
                        let observed = Instant::now();
                        let final_paths = recent_read()
                            .ok_or("OLED protection not changed. Could not recheck the active displays.")?;
                        let route = Proof::match_reads(initial, final_paths, observed)
                            .ok_or("OLED protection not changed. The active display layout changed.")?;
                        // Take protected filesystem handles only after both driver reads.
                        // A slow file stage invalidates the short-lived physical proof.
                        let saved = oled.ok_or("OLED protection source is unavailable.")?;
                        let file = crate::oled::StagedProtectionSettings::prepare(&paths, &saved)?;
                        return Ok(ScopedStage::ProtectionOff { file, route });
                    }
                    Edit::Profile(_) => {}
                }
                let (Some(check), Some(proposed)) = (check, proposed) else {
                    return Err("Settings edit was not recognized.".into());
                };
                if matches!(edit, Edit::Profile(ProfileEdit::Media(_))) {
                    if proposed.0 == old.as_deref().unwrap_or(super::DEFAULT_PROFILE) {
                        return Self::scoped_profile_noop(&paths, &prefs, old.as_deref());
                    }
                    if !matches!(check, super::prepared::Check::MediaOnly { .. }) {
                        return Err("Media settings were not saved. The profile would change beyond media preferences.".into());
                    }
                }
                let check_topology = !matches!(check, super::prepared::Check::MediaOnly { .. })
                    && proposed.requires_coverage(&prefs);
                let read_route = || crate::view_topology::bounded_capture(
                    until.min(Instant::now() + Duration::from_millis(250)));
                let before = if check_topology {
                    Some(read_route()
                        .ok_or("Settings not saved. Active displays could not be verified.")?)
                } else { None };
                let proof = super::prepared::Prepared::load(check, paths.agent.clone(), proposed, prefs.clone(), until, &stop)
                    .map_err(|_| "Settings not saved. The native check did not pass.".to_owned())?;
                if stop.load(Ordering::Acquire) || Instant::now() >= until {
                    return Err("Settings not saved. The check expired.".into());
                }
                if !proof.media_only() {
                    proof.check_profile_coverage(&prefs)
                        .map_err(|_| "Settings not saved. Check display coverage and try again.".to_owned())?;
                }
                let topology_proof = if let Some(before) = before {
                    if stop.load(Ordering::Acquire) || Instant::now() >= until {
                        return Err("Settings not saved. The check expired.".into());
                    }
                    let observed = Instant::now();
                    let after = read_route()
                        .ok_or("Settings not saved. Active displays could not be rechecked.")?;
                    Some(crate::view_topology::Proof::match_reads(before, after, observed)
                        .ok_or("Settings not saved. The active display layout changed.")?)
                } else { None };
                // A platform query never waits while the profile writer is held.
                // The final native proof may expire during staging; commit rechecks its age.
                let file = super::StagedProfileEdit::prepare(&paths, super::ProfileEdit {
                    draft: &proof.profile.0, expected: old.as_deref(),
                }, &prefs)?;
                Ok(ScopedStage::Profile { file, proof, topology_proof })
            })();
            let _ = send.send(stage);
            repaint.request_repaint();
        };
        if shortcut_worker {
            std::thread::Builder::new().name("settings shortcut staging".into()).spawn(run)
                .map_err(|_| "Shortcut validation is busy. Try again.".to_owned())?;
        } else {
            owner::enqueue(run).map_err(|_| "Settings validation is busy. Try again.".to_owned())?;
        }
        self.worker_context(ctx).request_repaint_after(Duration::from_secs(4));
        Ok(ScopedSettingsSave {
            source, expected, revision, topology: self.profile_topology_epoch, until, cancelled, result, reported_cancel: false, scope: ScopedSaveScope::Standard,
        })
    }

    fn scoped_profile_noop(paths: &native::Paths, saved: &super::Preferences, profile: Option<&str>)
        -> Result<ScopedStage, String>
    {
        let writer = native::profile_writer(paths)?;
        super::check_preferences_revision(&paths.prefs, saved)?;
        super::ProfileEdit { draft: "", expected: profile }.check_revision(&paths.profile)?;
        Ok(ScopedStage::ProfileNoop(writer))
    }

    fn stage_notification_theme(paths: &native::Paths, prefs: &super::Preferences, profile: Option<&str>, saved: bool, next: bool) -> Result<ScopedStage, String> {
        let marker = paths.root.join("notification-theme");
        let file = if saved == next { None } else {
            Some(native::stage_file(&marker, if next { b"match" } else { b"neutral" })?)
        };
        let writer = native::profile_writer(paths)?;
        super::check_preferences_revision(&paths.prefs, prefs)?;
        super::ProfileEdit { draft: "", expected: profile }.check_revision(&paths.profile)?;
        let actual = native::read(&marker, 16)?;
        let current = match actual.as_deref() {
            None | Some(b"match") => true,
            Some(b"neutral") => false,
            _ => return Err("Notification appearance could not be verified.".into()),
        };
        if saved != current { return Err("Notification appearance changed elsewhere.".into()); }
        Ok(ScopedStage::NotificationTheme { file, enabled: next, _writer: writer })
    }

    fn stage_scoped_preferences(
        paths: &native::Paths,
        saved: &super::Preferences,
        profile: Option<&str>,
        next: ScopedPreference,
    ) -> Result<ScopedStage, String> {
        let mut prefs = saved.clone();
        next.apply(&mut prefs);
        let file = if prefs == *saved { None } else {
            let bytes = serde_json::to_vec_pretty(&prefs).map_err(|error| error.to_string())?;
            if bytes.len() > 4096 { return Err("Settings exceed the size limit.".into()); }
            Some(native::stage_file(&paths.prefs, &bytes)?)
        };
        let writer = native::profile_writer(paths)?;
        super::check_preferences_revision(&paths.prefs, saved)?;
        super::ProfileEdit { draft: "", expected: profile }.check_revision(&paths.profile)?;
        Ok(ScopedStage::Notifications { file, next, _writer: writer })
    }

    pub(super) fn scoped_revision(&self, revision: crate::view_settings::Revision) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        match revision {
            crate::view_settings::Revision::Profile => return self.view_profile_revision(),
            crate::view_settings::Revision::Protection => {
                return Sha256::digest(serde_json::to_vec(&self.oled.settings)
                    .expect("bounded local OLED settings serialize")).into();
            }
            crate::view_settings::Revision::Preferences => {}
        }
        let mut hash = Sha256::new();
        hash.update(self.view_profile_revision());
        hash.update([u8::from(self.match_theme)]);
        hash.update(serde_json::to_vec(&self.saved_prefs).expect("fixed local preferences serialize"));
        hash.update([u8::from(self.overview_debug_saved.is_some())]);
        if let Some(developer) = &self.overview_debug_saved { hash.update(developer.source()); }
        hash.finalize().into()
    }

    pub(super) fn scoped_settings_ready(&self) -> bool {
        self.ready_for_profile_change() && self.saved_prefs.groups.is_empty()
            && self.display_save.is_none() && self.display_start.is_none()
            && self.monitor_drain.is_none()
    }

    pub(super) fn poll_scoped_settings(
        &mut self,
        pending: &mut ScopedSettingsSave,
        ctx: &egui::Context,
        mut allowed: impl FnMut() -> bool,
    ) -> Option<Result<crate::view_settings::Persisted, String>> {
        let ready = match pending.scope {
            ScopedSaveScope::Standard => self.scoped_settings_ready(),
            ScopedSaveScope::DisplayGroup => self.display_group_ready(),
            ScopedSaveScope::StoppedSaver => self.stopped_saver_ready(),
            ScopedSaveScope::OledRules => self.scoped_oled_rules_ready(),
            ScopedSaveScope::OledEnable => self.scoped_oled_enable_ready(),
        };
        let current = ready && self.profile_source == pending.source
            && self.scoped_revision(pending.revision) == pending.expected && self.profile_topology_epoch == pending.topology;
        if !current || Instant::now() >= pending.until || !allowed() {
            pending.cancelled.store(true, Ordering::Release);
        }
        let stage = match pending.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("Settings not saved. Try again.".into()),
        };
        Some(stage.and_then(|stage| self.commit_scoped_settings(stage, ctx, ||
            !pending.cancelled.load(Ordering::Acquire) && allowed() && Instant::now() < pending.until
        )))
    }

    fn commit_scoped_settings(
        &mut self,
        stage: ScopedStage,
        ctx: &egui::Context,
        mut allowed: impl FnMut() -> bool,
    ) -> Result<crate::view_settings::Persisted, String> {
        use crate::view_settings::MonitorUpdate;
        let (file, proof, topology_proof) = match stage {
            ScopedStage::Profile { file, proof, topology_proof } => (file, proof, topology_proof),
            ScopedStage::DisplayGroup { file, ids, route } => {
                if !self.display_group_ready() { return Err("Stop monitoring before changing display groups.".into()); }
                let next = match file.commit(|| allowed() && route.recent(Instant::now())) {
                    Ok(next) => next,
                    Err((message, uncertain)) => {
                        if uncertain {
                            self.display_group_write_uncertain = true;
                            self.display_start = None;
                            self.notice = message.clone();
                        }
                        return Err(message);
                    }
                };
                self.saved_prefs = next.clone();
                self.prefs = next;
                self.group_ids = ids;
                self.display_choices.clear();
                self.displays.clear();
                self.displays_checked = false;
                return Ok(crate::view_settings::Persisted {
                    revision: self.scoped_revision(crate::view_settings::Revision::Preferences),
                    monitor: MonitorUpdate::Unchanged,
                });
            }
            ScopedStage::SaverPolicy { file, _pinned_group, proof, route } => {
                if !self.stopped_saver_ready() {
                    return Err("Monitoring must remain stopped while saving System Screensaver.".into());
                }
                if file.commit(|| allowed() && route.recent(Instant::now()))? {
                    self.profile_source = Some(proof.profile.0.clone());
                    self.profile = proof.profile;
                }
                return Ok(crate::view_settings::Persisted {
                    revision: self.view_profile_revision(), monitor: MonitorUpdate::Unchanged,
                });
            }
            ScopedStage::ProtectionEnable { prepared, route } => {
                if !self.scoped_oled_enable_ready() { return Err("OLED protection or display state changed. Check the screens and try again.".into()); }
                let enabled = prepared.commit(|| allowed() && route.recent(Instant::now()))?;
                let started = self.oled.activate_verified_protection(enabled, || allowed() && route.recent(Instant::now()));
                return Ok(crate::view_settings::Persisted {
                    revision: self.scoped_revision(crate::view_settings::Revision::Protection),
                    monitor: if started { MonitorUpdate::OledEnabledWorker } else { MonitorUpdate::OledSavedNotActive },
                });
            }
            ScopedStage::ProtectionRule(change) => {
                if !self.scoped_oled_rules_ready() { return Err("Turn off protection and wait for restoration before editing app rules.".into()); }
                if let Some(next) = change.commit(allowed)? {
                    self.oled.apply_persisted_rule(next);
                }
                return Ok(crate::view_settings::Persisted {
                    revision: self.scoped_revision(crate::view_settings::Revision::Protection), monitor: MonitorUpdate::Unchanged,
                });
            }
            ScopedStage::ProtectionOff { file, route } => {
                let mut monitor = MonitorUpdate::Unchanged;
                if let Some(next) = file.commit(|| allowed() && route.recent(Instant::now()))? {
                    let repaint = self.worker_context(ctx);
                    self.oled.apply_persisted_off(next, &self.paths, &repaint);
                    self.refresh_tray();
                    let (_, restoring, _, _, pending, failed) = self.oled.view_totals();
                    monitor = if failed { MonitorUpdate::OledRestoreFailed }
                        else if restoring || pending != 0 { MonitorUpdate::OledRestorePending }
                        else { MonitorUpdate::Unchanged };
                }
                return Ok(crate::view_settings::Persisted {
                    revision: self.scoped_revision(crate::view_settings::Revision::Protection), monitor,
                });
            }
            ScopedStage::StoppedProfile { file, profile, purpose } => {
                match purpose {
                    StoppedProfilePurpose::Camera if !self.camera_selection_ready() => {
                        return Err("Camera selection was not saved. Stop monitoring and turn off camera checks first.".into());
                    }
                    StoppedProfilePurpose::Effects if !self.effect_edit_ready() => {
                        return Err("Effects were not saved because monitoring or display mode changed.".into());
                    }
                    _ => {}
                }
                if file.commit(allowed)? {
                    self.profile_source = Some(profile.0.clone());
                    self.profile = profile;
                }
                return Ok(crate::view_settings::Persisted {
                    revision: self.view_profile_revision(), monitor: MonitorUpdate::Unchanged,
                });
            }
            ScopedStage::Shortcut(change) => {
                let active = change.commit(self, allowed)?;
                return Ok(crate::view_settings::Persisted {
                    revision: self.scoped_revision(crate::view_settings::Revision::Preferences),
                    monitor: if active { MonitorUpdate::Unchanged } else { MonitorUpdate::ShortcutNotActive },
                });
            }
            ScopedStage::ProfileNoop(_writer) => {
                if !allowed() { return Err("Settings not saved. Open PresSense and try again.".into()); }
                return Ok(crate::view_settings::Persisted { revision: self.view_profile_revision(), monitor: MonitorUpdate::Unchanged });
            }
            ScopedStage::NotificationTheme { file, enabled, _writer } => {
                if !allowed() { return Err("Settings not saved. Open PresSense and try again.".into()); }
                if let Some(file) = file {
                    file.commit()?;
                    drop(_writer);
                    self.apply_notification_theme(enabled, ctx);
                }
                return Ok(crate::view_settings::Persisted { revision: self.scoped_revision(crate::view_settings::Revision::Preferences), monitor: MonitorUpdate::Unchanged });
            }
            ScopedStage::OverviewDeveloper(file) => {
                self.accept_overview_debug(file.commit(|| allowed())?);
                return Ok(crate::view_settings::Persisted {
                    revision: self.scoped_revision(crate::view_settings::Revision::Preferences),
                    monitor: MonitorUpdate::Unchanged,
                });
            }
            ScopedStage::Notifications { file, next, _writer } => {
                if !allowed() { return Err("Settings not saved. Open PresSense and try again.".into()); }
                let mut monitor = MonitorUpdate::Unchanged;
                if let Some(file) = file {
                    file.commit()?;
                    drop(_writer);
                    next.apply(&mut self.saved_prefs);
                    next.apply(&mut self.prefs);
                    // When turning off background close, keep the live icon as a recovery
                    // access point until the user closes the view and guarded Quit succeeds.
                    // Its eventual removal is handled by ordinary owner shutdown.

                    if let ScopedPreference::Alerts(rules) = next {
                        self.alert_draft = rules;
                        self.alert_preview = None;
                        let repaint = self.worker_context(ctx);
                        if let Some(live) = &mut self.live {
                            monitor = if live.configure_scoped_alerts(rules, &repaint).is_ok() {
                                MonitorUpdate::ReloadRequested
                            } else {
                                MonitorUpdate::ReloadFailed
                            };
                        }
                    }
                }
                return Ok(crate::view_settings::Persisted { revision: self.scoped_revision(crate::view_settings::Revision::Preferences), monitor });
            }
        };
        let mut monitor = MonitorUpdate::Unchanged;
        if file.commit(|| allowed() && topology_proof.as_ref().is_none_or(|proof| proof.recent(Instant::now())))? {
            let media_only = proof.media_only();
            self.profile = proof.profile;
            self.profile_source = Some(self.profile.0.clone());
            if media_only && self.live.is_some() {
                let saved = self.profile.clone();
                monitor = match self.reload_feature(&saved) {
                    Ok(()) => {
                        self.notice = "Media setting saved. Monitoring reload requested.".into();
                        MonitorUpdate::ReloadRequested
                    }
                    Err(error) => {
                        self.notice = format!("Media setting saved, but monitoring could not reload. {error}");
                        MonitorUpdate::ReloadFailed
                    }
                };
            } else if self.restart_checked_profile(ctx) {
                monitor = MonitorUpdate::Restarting;
            } else {
                self.notice = "Settings saved.".into();
            }
        }
        Ok(crate::view_settings::Persisted { revision: self.view_profile_revision(), monitor })
    }
}

impl Desktop {
    pub(super) fn begin_display_save(&mut self, ctx: &egui::Context) {
        if !self.display_group_prefs_current() {
            self.notice = Self::display_group_reopen_message().into();
            return;
        }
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
        self.notice = "Checking the media changeÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¦".into();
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
    #[cfg(any(debug_assertions, pressense_transient))]
    pub quick_current: Option<crate::alerts::PreviewGuard>,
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
        #[cfg(all(windows, feature = "developer-webhooks-transport"))]
        {
            let paths = self.paths.clone();
            let owner = self.developer_events.clone();
            let mark = owner.launch_mark();
            self.begin_checked_start_using(ctx, move |_, profile, prefs, repaint| {
                super::prepared::Running::launch_start_with_developer(paths, profile, prefs, repaint, owner, mark)
            });
        }
        #[cfg(not(all(windows, feature = "developer-webhooks-transport")))]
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
        if !self.display_group_prefs_current() {
            self.notice = Self::display_group_reopen_message().into();
            return;
        }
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
                    #[cfg(any(debug_assertions, pressense_transient))]
                    quick_current: None,
                    task,
                    port: self.radar_port().into(),
                    prefs: self.prefs.clone(),
                    draft: self.profile.0.clone(),
                    source: self.profile_source.clone(),
                });
                self.notice = "Checking monitoring settingsÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¦".into();
            }
            Err(_) => self.notice = "Another check is running. Try starting again shortly.".into(),
        }
    }

    pub(super) fn poll_checked_start(&mut self, ctx: &egui::Context) {
        if !self.display_group_prefs_current() && self.display_start.take().is_some() {
            self.notice = Self::display_group_reopen_message().into();
            return;
        }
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
        #[cfg(any(debug_assertions, pressense_transient))]
        let quick_current = job.quick_current.clone();
        #[cfg(any(debug_assertions, pressense_transient))]
        if quick_current.as_ref().is_some_and(|current| !current()) {
            self.display_start = None;
            self.notice = "Start canceled because Settings was no longer active.".into();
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
            #[cfg(any(debug_assertions, pressense_transient))]
            if let Some(current) = quick_current {
                super::check_preferences_revision(&self.paths.prefs, &self.saved_prefs)?;
                if !current() { return Err("Start canceled because Settings was no longer active.".into()); }
            }
            let live = self.launch_monitor_scoped(ctx, #[cfg(all(windows, feature = "developer-webhooks-transport"))] proof.developer.take())?;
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
        self.notice = "Settings saved. Restarting monitoringÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¦".into();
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
        #[cfg(all(windows, feature = "developer-webhooks-transport"))]
        self.revoke_developer_events();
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
            if self.notice == "Waiting for the radar helper to closeÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¦" {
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

#[cfg(all(test, windows, feature = "developer-webhooks-transport"))]
#[test]
fn developer_windows_drain_retires_even_before_no_child_early_return() {
    use crate::{
        developer_endpoint::Endpoint, developer_event_store::Denial, developer_event_wire::EventSurface,
        developer_owner::{LiveScope, OriginClock}, developer_settings::Settings,
        developer_webhooks::{Cancellation, Failure, Transport},
    };
    use std::num::NonZeroU64;
    struct Never;
    impl Transport for Never {
        fn post(&mut self, _: &Endpoint, _: &[u8], _: Instant, _: &Cancellation) -> Result<(), Failure> {
            panic!("no delivery permitted in stop fixture");
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let paths = crate::native::Paths::new(temp.path().join("unused-helper"), temp.path().into(), true);
    let mut app = Desktop::new_inner(&ctx, paths, std::path::PathBuf::new(), false, false, true);
    let id = NonZeroU64::new(1).unwrap();
    let scope = LiveScope { stream_epoch: id, source_generation: id, committed_revision: id };
    let plan = Settings::parse(br#"{"schema":1,"enabled":true,"readers":{"cli":true,"mcp":false,"developer_stream":false},"webhooks":[]}"#)
        .unwrap().plan(false).unwrap();
    let mark = app.developer_events.launch_mark().unwrap();
    let mut old = app.developer_events.prepare(mark, scope, plan, || Never).unwrap();
    old.receive(b"PSER1 1 ready\n", OriginClock { native_now_ms: 1, at: Instant::now() });
    assert!(app.developer_events.open_cursor(EventSurface::CliRead).is_ok());
    // Call the Windows method, not the cfg(not(windows)) stop or a fake owner.
    app.stop_transport();
    assert_eq!(app.developer_events.open_cursor(EventSurface::CliRead), Err(Denial::Disabled));
    assert_eq!(old.retirement().armed(), None);
    assert_ne!(app.developer_events.launch_mark(), Some(mark));
}

#[cfg(test)]
#[cfg(any(debug_assertions, pressense_transient))]
#[test]
fn scoped_timing_save_requires_current_view_and_round_trips_the_owner_profile() {
    use super::settings_view::{ProfileEdit, TimingPatch};
    let scratch = tempfile::tempdir().unwrap();
    let helper = scratch.path().join("inert-fixture");
    std::fs::write(&helper, b"file identity only; never executed").unwrap();
    let paths = crate::native::Paths::new(helper.clone(), scratch.path().into(), true);
    let ctx = egui::Context::default();
    let mut owner = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    let from = owner.profile_source.clone();
    let revision = owner.view_profile_revision();
    let edit = ProfileEdit::Timing(TimingPatch { absence: Some(8500), stale: Some(650), return_ms: Some(400), ..Default::default() });
    let request = crate::view_settings::Request { generation: 1, focus_epoch: 2, id: 3, expected_revision: revision, edit: crate::view_settings::Edit::Profile(edit) };
    let mut pipe = Vec::new();
    request.write(&mut pipe).unwrap();
    let request = crate::view_settings::Request::read(&pipe[..]).unwrap();
    let crate::view_settings::Edit::Profile(edit) = request.edit else { panic!("expected timing edit"); };
    let requested = owner.proposed_settings_profile(edit).unwrap();
    let stage = || ScopedStage::Profile {
        file: super::StagedProfileEdit::prepare(&paths, super::ProfileEdit {
            draft: &requested.0, expected: from.as_deref(),
        }, &super::Preferences::default()).unwrap(),
        proof: super::prepared::Prepared::pipe_fixture(&helper, requested.clone(), super::Preferences::default()),
        topology_proof: None,
    };
    for denial in ["focus", "topology", "deadline"] {
        let (send, result) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut pending = ScopedSettingsSave {
            source: from.clone(), expected: revision, revision: crate::view_settings::Revision::Profile, topology: owner.profile_topology_epoch,
            until: Instant::now() + Duration::from_secs(4), cancelled: cancelled.clone(), result, reported_cancel: false, scope: ScopedSaveScope::Standard,
        };
        let before = owner.display_choices.clone();
        let prepared = stage();
        assert!(owner.poll_scoped_settings(&mut pending, &ctx, || true).is_none());
        if denial == "topology" { owner.invalidate_display_view(); }
        if denial == "deadline" { pending.until = Instant::now(); }
        assert!(owner.poll_scoped_settings(&mut pending, &ctx, || denial != "focus").is_none());
        assert!(cancelled.load(Ordering::Acquire));
        assert!(pending.take_cancelled_notice());
        assert!(!pending.take_cancelled_notice());
        assert!(send.send(Ok(prepared)).is_ok());
        assert!(owner.poll_scoped_settings(&mut pending, &ctx, || true).unwrap().is_err());
        assert_eq!(owner.display_choices, before);
        assert!(owner.live.is_none());
        assert!(!paths.profile.exists());
        assert!(!paths.prefs.exists());
    }
    assert_eq!(owner.view_profile_revision(), revision);
    assert!(!paths.profile.exists());
    assert!(!paths.prefs.exists());
    let (send, result) = mpsc::sync_channel(1);
    let mut pending = ScopedSettingsSave {
        source: from.clone(), expected: request.expected_revision, revision: crate::view_settings::Revision::Profile, topology: owner.profile_topology_epoch,
        until: Instant::now() + Duration::from_secs(4), cancelled: Arc::default(), result, reported_cancel: false, scope: ScopedSaveScope::Standard,
    };
    assert!(send.send(Ok(stage())).is_ok());
    let next = owner.poll_scoped_settings(&mut pending, &ctx, || true).unwrap().unwrap();
    assert_eq!(next.monitor, crate::view_settings::MonitorUpdate::Unchanged);
    let mut out = None;
    crate::view_settings::remember(&mut out, crate::view_settings::Reply {
        request: request.id, epoch: request.focus_epoch, persisted: Some(next), preview: None, shortcut_issue: None,
    });
    crate::view_settings::remember(&mut out, crate::view_settings::Reply {
        request: request.id - 1, epoch: request.focus_epoch - 1, persisted: None, preview: None, shortcut_issue: None,
    });
    let wire = serde_json::to_vec(&out).unwrap();
    let reply: crate::view_settings::Reply = serde_json::from_slice(&wire).unwrap();
    assert_eq!(reply.request, request.id);
    assert_eq!(reply.persisted, Some(next));
    assert!(!paths.prefs.exists());
    assert_ne!(next.revision, revision);
    assert_eq!(owner.profile.number("absence_ms"), 8500);
    let reopened = Desktop::new_inner(&ctx, paths, std::path::PathBuf::new(), false, false, true);
    assert_eq!(reopened.profile.number("absence_ms"), 8500);
    assert_eq!(reopened.profile.number("stale_ms"), 650);
    assert_eq!(reopened.profile.number("return_ms"), 400);
    assert_eq!(reopened.view_profile_revision(), next.revision);
}

#[cfg(all(test, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_media_save_keeps_running_helper_and_reports_reload_failure() {
    use crate::{profile_fields::MEDIA_ENABLED, view_settings::MonitorUpdate};
    for fail in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let helper = root.path().join("inert-helper");
        std::fs::write(&helper, b"fixture identity").unwrap();
        let paths = native::Paths::new(helper, root.path().into(), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
        app.profile.set(MEDIA_ENABLED, true);
        native::save_file(&paths.profile, app.profile.0.as_bytes()).unwrap();
        app.profile_source = Some(app.profile.0.clone());
        let log = root.path().join("controls");
        let mut live = native::Live::control_fixture(&app.saved_prefs, "OS idle", &log);
        if fail { live.reject_controls = "C"; }
        let helper = live.finished.clone();
        app.live = Some(live);

        let mut proposed = app.profile.clone();
        proposed.set(MEDIA_ENABLED, false);
        let proof = super::prepared::Prepared::checked_fixture(&app, proposed);
        assert!(proof.media_only());
        let file = super::StagedProfileEdit::prepare(&paths, super::ProfileEdit {
            draft: &proof.profile.0, expected: app.profile_source.as_deref(),
        }, &app.saved_prefs).unwrap();
        let result = app.commit_scoped_settings(ScopedStage::Profile { file, proof, topology_proof: None }, &ctx, || true).unwrap();
        assert_eq!(result.monitor, if fail { MonitorUpdate::ReloadFailed } else { MonitorUpdate::ReloadRequested });
        assert_eq!(app.profile.value(MEDIA_ENABLED), "false");
        assert!(Arc::ptr_eq(&app.live.as_ref().unwrap().finished, &helper));
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), app.profile.0);
        assert!(!paths.prefs.exists());
        drop(app.live.take());
        assert_eq!(std::fs::read(&log).unwrap(), if fail { &b""[..] } else { &b"C\n"[..] });
    }
}

#[cfg(all(test, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_media_annotated_semantic_noop_never_writes_or_restarts() {
    let root = tempfile::tempdir().unwrap();
    let paths = native::Paths::new("unused".into(), root.path().into(), true);
    let ctx = egui::Context::default();
    let old = "pause_media_on_idle = true # keep this note\n";
    native::save_file(&paths.profile, old.as_bytes()).unwrap();
    let mut app = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    assert_eq!(app.profile.value("pause_media_on_idle"), "true");
    let mut draft = app.profile.clone();
    Desktop::apply_settings_patch(&mut draft, super::settings_view::ProfileEdit::Media(
        super::settings_view::MediaPatch { enabled: Some(true), toggle: None, resume: None },
    ));
    assert_eq!(draft.0, old);
    let log = root.path().join("operations");
    app.live = Some(native::Live::control_fixture(&app.saved_prefs, "OS idle", &log));
    let helper = app.live.as_ref().unwrap().finished.clone();
    let exact = Desktop::scoped_profile_noop(&paths, &app.saved_prefs, app.profile_source.as_deref()).unwrap();
    let result = app.commit_scoped_settings(exact, &ctx, || true).unwrap();
    assert_eq!(result.monitor, crate::view_settings::MonitorUpdate::Unchanged);
    assert!(Arc::ptr_eq(&helper, &app.live.as_ref().unwrap().finished));
    assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), old);
    drop(app.live.take());
    assert!(std::fs::read(&log).unwrap().is_empty());
    assert!(!paths.prefs.exists());
}

#[cfg(all(test, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_notifications_save_only_preferences_and_respects_locked_base() {
    let root = tempfile::tempdir().unwrap();
    let paths = native::Paths::new("unused".into(), root.path().into(), true);
    let ctx = egui::Context::default();
    let mut app = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    let mut rows = vec![serde_json::json!({}); 9];
    rows[7] = serde_json::json!({"toast": true, "lead": 600});
    let next: crate::alerts::Settings = serde_json::from_value(serde_json::Value::Array(rows)).unwrap();
    assert!(next.valid_for_view());
    let initial = app.saved_prefs.clone();
    let revision = app.scoped_revision(crate::view_settings::Revision::Preferences);
    let denied = Desktop::stage_scoped_preferences(&paths, &initial, None, ScopedPreference::Alerts(next)).unwrap();
    assert!(app.commit_scoped_settings(denied, &ctx, || false).is_err());
    assert!(!paths.prefs.exists());
    let granted = Desktop::stage_scoped_preferences(&paths, &initial, None, ScopedPreference::Alerts(next)).unwrap();
    let result = app.commit_scoped_settings(granted, &ctx, || true).unwrap();
    assert_ne!(result.revision, revision);
    let mut expected = initial.clone();
    expected.notifications = next;
    assert!(super::local_preferences(&paths.prefs).unwrap() == expected);
    assert!(app.saved_prefs == expected);
    assert!(Desktop::stage_scoped_preferences(&paths, &initial, None, ScopedPreference::Alerts(next)).is_err());
    assert!(!paths.profile.exists());
    let reopened = Desktop::new_inner(&ctx, paths, std::path::PathBuf::new(), false, false, true);
    assert!(reopened.saved_prefs == expected);
    assert_eq!(reopened.scoped_revision(crate::view_settings::Revision::Preferences), result.revision);
}

#[cfg(all(test, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_notification_appearance_changes_only_the_compatible_marker() {
    let root = tempfile::tempdir().unwrap();
    let paths = native::Paths::new("unused".into(), root.path().into(), true);
    native::save_file(&paths.prefs, b"{}").unwrap();
    let marker = paths.root.join("notification-theme");
    let ctx = egui::Context::default();
    let mut app = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    let revision = app.scoped_revision(crate::view_settings::Revision::Preferences);
    let log = root.path().join("control");
    let mut live = native::Live::control_fixture(&app.saved_prefs, "OS idle", &log);
    live.alerts = Some(crate::alerts::Worker::style_fixture());
    app.live = Some(live);
    let denied = Desktop::stage_notification_theme(&paths, &app.saved_prefs, None, true, false).unwrap();
    assert!(app.commit_scoped_settings(denied, &ctx, || false).is_err());
    assert!(app.match_theme && !marker.exists());
    let granted = Desktop::stage_notification_theme(&paths, &app.saved_prefs, None, true, false).unwrap();
    let result = app.commit_scoped_settings(granted, &ctx, || true).unwrap();
    assert_ne!(revision, result.revision);
    assert_eq!(std::fs::read(&marker).unwrap(), b"neutral");
    assert!(app.live.as_ref().unwrap().alerts.as_ref().unwrap().has_style(crate::alerts::Banner::current(&ctx)));
    assert!(!app.live.as_ref().unwrap().alerts.as_ref().unwrap().previewing());
    drop(app.live.take());
    assert!(std::fs::read(&log).unwrap().is_empty());
    assert_eq!(std::fs::read(&paths.prefs).unwrap(), b"{}");
    assert!(!paths.profile.exists());
    assert!(Desktop::stage_notification_theme(&paths, &app.saved_prefs, None, true, true).is_err());

    let reopened = Desktop::new_inner(&ctx, paths, std::path::PathBuf::new(), false, false, true);
    assert!(!reopened.match_theme);
    assert_eq!(reopened.scoped_revision(crate::view_settings::Revision::Preferences), result.revision);
}

#[cfg(all(test, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_login_monitoring_stages_preference_only_without_registration_or_profile_write() {
    let root = tempfile::tempdir().unwrap();
    let paths = native::Paths::new("fixture".into(), root.path().into(), false);
    let ctx = egui::Context::default();
    let mut app = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    let registered = app.login;
    let saved = app.saved_prefs.clone();
    assert!(!saved.start_at_login);
    let stage = Desktop::stage_scoped_preferences(&paths, &saved, None, ScopedPreference::StartOnLogin(true)).unwrap();
    let result = app.commit_scoped_settings(stage, &ctx, || true).unwrap();
    assert_eq!(result.monitor, crate::view_settings::MonitorUpdate::Unchanged);
    assert!(app.saved_prefs.start_at_login);
    assert_eq!(app.login, registered);
    assert!(!paths.profile.exists());
    let mut expected = saved;
    expected.start_at_login = true;
    assert!(super::local_preferences(&paths.prefs).unwrap() == expected);
}


#[cfg(all(test, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_oled_off_binds_typed_request_to_staged_file_with_no_new_device_claims() {
    use crate::view_settings::{Edit, MonitorUpdate, Request, Revision};

    let root = tempfile::tempdir().unwrap();
    let paths = native::Paths::new("inert".into(), root.path().into(), true);
    let ctx = egui::Context::default();
    let mut owner = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    owner.oled.settings.enabled = true;
    let original = serde_json::to_vec_pretty(&owner.oled.settings).unwrap();
    let target = paths.root.join("oled.json");
    let recovery = paths.root.join("oled-recovery.json");
    std::fs::write(&target, &original).unwrap();
    std::fs::write(&recovery, b"fixture: no restoration may be dispatched").unwrap();

    let request = Request { generation: 9, focus_epoch: 1, id: 2,
        expected_revision: owner.scoped_revision(Revision::Protection), edit: Edit::OledOff };
    let mut wire = Vec::new();
    request.write(&mut wire).unwrap();
    let decoded = Request::read(wire.as_slice()).unwrap();
    assert_eq!(decoded, request);
    assert!(owner.prepare_scoped_settings(decoded.edit, decoded.expected_revision, &ctx).is_err(),
        "inert owner cannot admit native OLED changes");

    let mut finish = |age, allowed| {
        // Control proof age at the commit decision; real NTFS stage/readback
        // duration under CI load must not change which branch this case tests.
        let route = crate::view_topology::Proof::fixture_age(Duration::from_millis(age));
        let file = crate::oled::StagedProtectionSettings::prepare(&paths, &owner.oled.settings).unwrap();
        owner.commit_scoped_settings(ScopedStage::ProtectionOff { file, route }, &ctx, || allowed)
    };
    assert!(finish(0, false).is_err());
    assert!(finish(101, true).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), original);
    let success = finish(100, true).unwrap();
    assert_ne!(success.revision, request.expected_revision);
    assert_eq!(success.monitor, MonitorUpdate::Unchanged);
    assert!(!owner.oled.settings.armed());
    assert!(!paths.prefs.exists() && !paths.profile.exists());
    assert_eq!(std::fs::read(&recovery).unwrap(), b"fixture: no restoration may be dispatched");
}

#[cfg(all(test, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_display_read_is_status_only_and_preserves_newer_reply() {
    use crate::view_settings::{Edit, Request};
    use super::settings_view::{DisplayReadReply, remember_display_read};
    let request = Request { generation: 4, focus_epoch: 3, id: 21, expected_revision: [0; 32], edit: Edit::CheckDisplayStatus };
    let mut frame = Vec::new();
    request.write(&mut frame).unwrap();
    assert_eq!(Request::read(frame.as_slice()).unwrap(), request);
    assert_eq!(parse_view_saver("Screen saving enabled: yes\nConfigured saver path: yes"), Some(SaverReading::Unconfirmed));
    assert_eq!(parse_view_saver("Screen saving enabled: yes\nConfigured saver path: no"), Some(SaverReading::NotConfigured));
    let configured = "Screen saving enabled: yes\nConfigured saver path: yes\n";
    let profile = "Automatic dismissal profile: Wallpaper Engine. Requires a verified fullscreen saver";
    let check = |extra: &str| parse_view_saver(&format!("{configured}{extra}"));
    assert_eq!(check(&format!("Secure resume: no\n{profile}")), Some(SaverReading::CompatibleProfile));
    assert_eq!(check(&format!("Secure resume: yes\n{profile}")), Some(SaverReading::SecureResume));
    assert_eq!(check(&format!("Secure resume: no\nSecure resume: yes\n{profile}")), Some(SaverReading::Unconfirmed));
    assert_eq!(check("Secure resume: no\nAutomatic dismissal profile: unsupported. More details"), Some(SaverReading::ManualDismissal));
    assert_eq!(parse_view_saver("Screen saving enabled: yes"), None);
    assert_eq!(parse_view_saver("Screen saving enabled: yes\nScreen saving enabled: no\nConfigured saver path: yes"), None);
    let mut slot = None;
    let newer = DisplayReadReply { request: 22, epoch: 5, reading: None };
    remember_display_read(&mut slot, 4, newer);
    let old = DisplayReadReply { request: 21, epoch: 3,
        reading: Some(DisplayReading { outputs: Some(2), saver: Some(SaverReading::Unconfirmed) }) };
    remember_display_read(&mut slot, 4, old);
    assert_eq!(slot, Some((4, newer)));
    let root = tempfile::tempdir().unwrap();
    let paths = native::Paths::new("inert".into(), root.path().join("absent"), true);
    let ctx = egui::Context::default();
    let owner = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), true, false, true);
    assert!(owner.check_view_display(&ctx).is_none(), "scratch demo never invokes a native probe");
    assert!(!paths.root.exists());
}

#[cfg(all(test, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_display_read_stalled_flight_does_not_hold_owner_worker() {
    let (ready, entered) = mpsc::channel();
    let (resume, gate) = mpsc::channel();
    let (report, received) = mpsc::sync_channel(1);
    let ctx = egui::Context::default();
    let stop = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + Duration::from_secs(3);
    spawn_display_read(report, ctx.clone(), deadline, stop.clone(), move |_| {
        ready.send(()).unwrap();
        let _ = gate.recv_timeout(Duration::from_secs(3));
        DisplayReading { outputs: Some(2), saver: Some(SaverReading::Unconfirmed) }
    }).unwrap();
    entered.recv_timeout(Duration::from_secs(1)).unwrap();
    let (owner_probe, owner_woke) = mpsc::sync_channel(1);
    assert!(owner::enqueue(move || { let _ = owner_probe.send(()); }).is_ok());
    owner_woke.recv_timeout(Duration::from_secs(1)).unwrap();
    let (overlap, rejected) = mpsc::sync_channel(1);
    spawn_display_read(overlap, ctx, deadline, Arc::default(), |_| {
        panic!("no second native read while earlier read is still running")
    }).unwrap();
    assert_eq!(rejected.recv_timeout(Duration::from_secs(1)), Err(mpsc::RecvTimeoutError::Disconnected));
    stop.store(true, Ordering::Release);
    resume.send(()).unwrap();
    assert_eq!(received.recv_timeout(Duration::from_secs(1)), Err(mpsc::RecvTimeoutError::Disconnected));
}

#[cfg(all(test, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_tray_close_writes_only_preferences_without_shell_or_restarting_owner() {
    let root = tempfile::tempdir().unwrap();
    let paths = native::Paths::new("inert".into(), root.path().into(), true);
    let mut seed = super::Preferences::default();
    seed.tray = true;
    let original = serde_json::to_vec_pretty(&seed).unwrap();
    std::fs::write(&paths.prefs, &original).unwrap();
    let ctx = egui::Context::default();
    let mut owner = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    let saved = owner.saved_prefs.clone();
    assert!(saved.tray);
    assert!(owner.tray.is_none());
    let denied = Desktop::stage_scoped_preferences(&paths, &saved, None, ScopedPreference::KeepInTray(false)).unwrap();
    assert!(owner.commit_scoped_settings(denied, &ctx, || false).is_err());
    assert_eq!(std::fs::read(&paths.prefs).unwrap(), original);
    let change = Desktop::stage_scoped_preferences(&paths, &saved, None, ScopedPreference::KeepInTray(false)).unwrap();
    let applied = owner.commit_scoped_settings(change, &ctx, || true).unwrap();
    assert_eq!(applied.monitor, crate::view_settings::MonitorUpdate::Unchanged);
    assert!(!owner.prefs.tray && !owner.saved_prefs.tray && !owner.closing && owner.tray.is_none());
    let mut expected = saved;
    expected.tray = false;
    assert!(super::local_preferences(&paths.prefs).unwrap() == expected);
    assert!(!paths.profile.exists());
}

#[cfg(all(test, any(debug_assertions, pressense_transient)))]
#[test]
fn split_overview_debug_visibility_commit_requires_owner_and_does_not_reload() {
    let root = tempfile::tempdir().unwrap();
    let paths = native::Paths::new("inert".into(), root.path().into(), true);
    let ctx = egui::Context::default();
    let initial = br#"{"tray":false,"paused":true}"#;
    std::fs::write(&paths.prefs, initial).unwrap();
    let mut owner = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    let saved = owner.overview_debug_saved.clone().unwrap();
    let denied = ScopedStage::OverviewDeveloper(saved.stage(&paths,true).unwrap());
    assert!(owner.commit_scoped_settings(denied, &ctx, || false).is_err());
    assert!(!paths.root.join("developer-view.json").exists());
    let change = ScopedStage::OverviewDeveloper(saved.stage(&paths,true).unwrap());
    let applied = owner.commit_scoped_settings(change, &ctx, || true).unwrap();
    assert_eq!(applied.monitor, crate::view_settings::MonitorUpdate::Unchanged);
    assert!(owner.show_overview_debug() && owner.prefs.paused);
    assert!(owner.live.is_none() && owner.sharing.is_none() && owner.alert_preview.is_none());
    let commands = root.path().join("controls");
    let mut live = native::Live::control_fixture(&owner.prefs, "OS idle", &commands);
    live.scoped_view(true, None, true).unwrap();
    let inbox = live.inbox.clone();
    assert!(inbox.lock().unwrap().begin_capture(std::time::Instant::now()));
    live.scoped_view(true, None, true).unwrap();
    owner.live = Some(live);
    let saved = owner.overview_debug_saved.clone().unwrap();
    let off = || ScopedStage::OverviewDeveloper(saved.stage(&paths, false).unwrap());
    assert!(owner.commit_scoped_settings(off(), &ctx, || false).is_err());
    assert!(inbox.lock().unwrap().trace.recording(std::time::Instant::now()));
    owner.commit_scoped_settings(off(), &ctx, || true).unwrap();
    assert!(!owner.show_overview_debug());
    assert!(!inbox.lock().unwrap().trace.recording(std::time::Instant::now()));
    drop(owner.live.take());
    assert_eq!(std::fs::read_to_string(commands).unwrap(), "S 1\nM 1 1\nm 1 1\n");
    assert_eq!(std::fs::read(&paths.prefs).unwrap(), initial);
    assert!(!paths.profile.exists());
}

#[cfg(all(test, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_camera_selection_persists_only_the_choice_and_never_starts_camera_checks() {
    let root = tempfile::tempdir().unwrap();
    let paths = native::Paths::new("inert".into(), root.path().into(), true);
    let ctx = egui::Context::default();
    let mut profile = super::Profile(super::DEFAULT_PROFILE.into());
    profile.set("camera_master", false);
    std::fs::write(&paths.profile, profile.0.as_bytes()).unwrap();
    let mut owner = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    assert!(owner.camera_selection_ready() && owner.live.is_none() && owner.camera_task.is_none());
    let original = owner.profile_source.clone();
    let mut selected = owner.profile.clone();
    selected.set("camera_device", &"a".repeat(64));
    let stage = || ScopedStage::StoppedProfile {
        purpose: StoppedProfilePurpose::Camera,
        file: super::StagedProfileEdit::prepare(&paths, super::ProfileEdit { draft: &selected.0, expected: original.as_deref() },
            &super::Preferences::default()).unwrap(),
        profile: selected.clone(),
    };
    assert!(owner.commit_scoped_settings(stage(), &ctx, || false).is_err());
    assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), profile.0);
    let staged_before_focus_return = stage();
    let listed_focus_ticket = 23;
    let current_focus_ticket = 25; // Two native edges, same child-focus value.
    assert!(owner.commit_scoped_settings(staged_before_focus_return, &ctx,
        || listed_focus_ticket == current_focus_ticket).is_err());
    let delayed_stage = stage();
    let expiry = Instant::now();
    let completed_at = expiry + Duration::from_millis(1);
    assert!(owner.commit_scoped_settings(delayed_stage, &ctx, || completed_at < expiry).is_err());
    assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), profile.0);
    owner.wizard.open = true;
    assert!(owner.commit_scoped_settings(stage(), &ctx, || true).is_err());
    owner.wizard.open = false;
    let saved = owner.commit_scoped_settings(stage(), &ctx, || true).unwrap();
    assert_eq!(saved.monitor, crate::view_settings::MonitorUpdate::Unchanged);
    assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), selected.0);
    assert_eq!(owner.profile.value("camera_master"), "false");
    assert!(owner.live.is_none() && owner.camera_task.is_none() && !paths.prefs.exists());
}

#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_offline_effect_edit_round_trips_and_rechecks_owner_route_at_commit() {
    use crate::view_settings::{Edit, Request};
    let root = tempfile::tempdir().unwrap();
    let paths = native::Paths::new("inert".into(), root.path().into(), true);
    let ctx = egui::Context::default();
    let mut original = super::Profile(super::DEFAULT_PROFILE.into());
    original.set("away_action", "os_idle");
    std::fs::write(&paths.profile, original.0.as_bytes()).unwrap();
    let mut app = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    assert!(app.effect_edit_ready());
    let mut changed = original.clone();
    changed.set("effect_intensity", if original.number("effect_intensity") == 1 { 2 } else { 1 });
    let edit = Request { generation: 3, focus_epoch: 8, id: 11, expected_revision: app.view_profile_revision(),
        edit: Edit::EffectDraft(super::effects_view::Draft::from_profile(&changed).unwrap()) };
    let mut wire = Vec::new();
    edit.write(&mut wire).unwrap();
    let parsed = Request::read(wire.as_slice()).unwrap();
    assert_eq!(parsed, edit);
    let Edit::EffectDraft(draft) = parsed.edit else { panic!("effect draft expected"); };
    let mut proposal = original.clone();
    draft.apply(&mut proposal).unwrap();
    let stage = || ScopedStage::StoppedProfile {
        purpose: StoppedProfilePurpose::Effects,
        profile: proposal.clone(),
        file: super::StagedProfileEdit::prepare(&paths, super::ProfileEdit {
            draft: &proposal.0, expected: Some(&original.0),
        }, &super::Preferences::default()).unwrap(),
    };
    let pending = stage();
    app.profile.set("away_action", "sleep");
    assert!(app.commit_scoped_settings(pending, &ctx, || true).is_err());
    assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), original.0);
    app.profile = original.clone();
    let saved = app.commit_scoped_settings(stage(), &ctx, || true).unwrap();
    assert_eq!(saved.monitor, crate::view_settings::MonitorUpdate::Unchanged);
    assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), changed.0);
    assert!(app.live.is_none() && !paths.prefs.exists());
}

#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[test]
fn stopped_saver_policy_saves_only_the_profile_after_fresh_pinned_dual_output_proof() {
    use crate::view_settings::{Edit, Request};
    let root = tempfile::tempdir().unwrap();
    let helper = root.path().join("inert-helper");
    std::fs::write(&helper, b"inert proof, not executable").unwrap();
    let paths = native::Paths::new(helper, root.path().into(), true);
    let ctx = egui::Context::default();
    let manifest = root.path().join("test.groups");
    let bytes = b"display A; display B fixture";
    std::fs::write(&manifest, bytes).unwrap();
    let old = super::DEFAULT_PROFILE;
    std::fs::write(&paths.profile, old).unwrap();
    let mut app = Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
    app.prefs.groups = manifest.to_str().unwrap().into();
    app.saved_prefs = app.prefs.clone();
    std::fs::write(&paths.prefs, serde_json::to_vec(&app.saved_prefs).unwrap()).unwrap();
    let prefs_before = std::fs::read(&paths.prefs).unwrap();
    assert!(app.stopped_saver_ready() && !app.scoped_settings_ready());
    let request = Request { generation: 9, focus_epoch: 8, id: 7,
        expected_revision: app.view_profile_revision(), edit: Edit::SaveSystemSaver(6) };
    let mut wire = Vec::new();
    request.write(&mut wire).unwrap();
    assert_eq!(Request::read(wire.as_slice()).unwrap(), request);
    let manifest_proof = crate::view_group_manifest::Snapshot::capture(&manifest).unwrap();
    let mut next = app.profile.clone();
    next.set("away_action", "system_screensaver");
    let saved_prefs = app.saved_prefs.clone();
    let partial = super::prepared::Prepared::global_saver_fixture(&app, next.clone(), false);
    assert!(partial.check_profile_coverage(&saved_prefs).is_err());
    let proof = super::prepared::Prepared::global_saver_fixture(&app, next.clone(), true);
    assert!(proof.check_profile_coverage(&saved_prefs).is_ok());
    let stage = |seen, proof| ScopedStage::SaverPolicy {
        file: super::StagedProfileEdit::prepare(&paths, super::ProfileEdit { draft: &next.0, expected: Some(old) },
            &saved_prefs).unwrap(),
        _pinned_group: Some(manifest_proof.repin_for_commit().unwrap()), proof,
        route: crate::view_topology::Proof::test_at(seen),
    };
    let stale = stage(Instant::now() - Duration::from_secs(1), proof);
    let revoked = stage;
    assert!(app.commit_scoped_settings(stale, &ctx, || true).is_err());
    assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), old);
    let denied = revoked(Instant::now(), super::prepared::Prepared::global_saver_fixture(&app, next.clone(), true));
    assert!(app.commit_scoped_settings(denied, &ctx, || false).is_err());
    let authorized = revoked(Instant::now(), super::prepared::Prepared::global_saver_fixture(&app, next.clone(), true));
    let result = app.commit_scoped_settings(authorized, &ctx, || true).unwrap();
    assert_eq!(result.monitor, crate::view_settings::MonitorUpdate::Unchanged);
    assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), next.0);
    assert_eq!(std::fs::read(&manifest).unwrap(), bytes);
    assert_eq!(std::fs::read(&paths.prefs).unwrap(), prefs_before);
    assert!(app.live.is_none());
}
