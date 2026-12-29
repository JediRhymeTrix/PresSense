//! Owner-only Setup source persistence. No device or Settings entrypoint.
use crate::pinned_settings_file::{LeafMode, PinnedLocalFile};
use crate::native::{self, Paths, Preferences, ProfileWriter, StagedFile};
use crate::setup_health_peer::OwnerRoute;
use std::{sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant}};

pub(super) struct Prepared {
    // Drop the staged temporary before releasing either pin or writer.
    file: Option<StagedFile>,
    prefs: PinnedLocalFile,
    profile: PinnedLocalFile,
    _writer: ProfileWriter,
    next: Preferences,
}

#[derive(Debug)]
pub(super) enum SaveError {
    Denied(String),
    Unconfirmed,
}
impl From<String> for SaveError {
    fn from(message: String) -> Self { Self::Denied(message) }
}
impl From<&str> for SaveError {
    fn from(message: &str) -> Self { Self::Denied(message.into()) }
}

fn valid_com(port: &str) -> bool {
    let Some(n) = port.strip_prefix("COM") else { return false; };
    (1..=4).contains(&n.len()) && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit())
}

impl Prepared {
    pub(super) fn stage(paths: &Paths, saved: &Preferences, original_profile: Option<&str>, verified_port: &str) -> Result<Self, String> {
        use std::ffi::OsStr;
        if !valid_com(verified_port) { return Err("The checked USB port is invalid.".into()); }
        if paths.prefs != paths.root.join("desktop.json") || paths.profile != paths.root.join("presence.conf") {
            return Err("Could not identify the owner settings location.".into());
        }
        let mut prefs = PinnedLocalFile::open(&paths.root, OsStr::new("desktop.json"), LeafMode::ReplaceExclusive)?;
        let scoped = Paths::new(paths.agent.clone(), prefs.root().to_owned(), paths.portable);
        let writer = native::profile_writer_existing_plain(&scoped)?;
        let mut profile = PinnedLocalFile::open(&paths.root, OsStr::new("presence.conf"), LeafMode::ReadOnly)?;
        if profile.root() != prefs.root() { return Err("The owner settings directory changed.".into()); }
        prefs.pin_leaf()?;
        profile.pin_leaf()?;
        let disk = match prefs.read()? {
            Some(bytes) if bytes.len() <= 4096 => serde_json::from_slice(&bytes).map_err(|_| "Cannot read saved bridge settings.")?,
            Some(_) => return Err("Settings exceed the size limit.".into()),
            None => Preferences::default(),
        };
        if disk != *saved { return Err("Preferences changed elsewhere. Reopen PresSense to load them.".into()); }
        if profile.read()?.as_deref() != original_profile.map(str::as_bytes) {
            return Err("The saved radar profile changed. No bridge settings were saved.".into());
        }
        let mut next = disk.clone();
        next.port = verified_port.into();
        let file = if next == disk { None } else {
            let bytes = serde_json::to_vec_pretty(&next).map_err(|_| "Cannot prepare bridge settings.")?;
            if bytes.len() > 4096 { return Err("Bridge settings exceed the size limit.".into()); }
            Some(native::stage_file(prefs.path(), &bytes)?)
        };
        Ok(Self { file, prefs, profile, _writer: writer, next })
    }

    pub(super) fn commit(self, authorized_and_same_usb: impl Fn() -> bool) -> Result<Preferences, SaveError> {
        self.commit_with(authorized_and_same_usb, |file, absent| {
            if absent { file.commit_if_absent() } else { file.commit() }
        })
    }

    fn commit_with(
        mut self, authorized_and_same_usb: impl Fn() -> bool,
        replace: impl FnOnce(StagedFile, bool) -> Result<(), String>,
    ) -> Result<Preferences, SaveError> {
        // Initial bytes remain protected by share-accounted data reads.
        // Reopen identity without following links while the writer holds both
        // directory pins. Even a byte-identical replacement is a new scope.
        self.prefs.verify_unchanged()?;
        self.profile.verify_unchanged()?;
        let denied = "Bridge not saved. The selected USB device or Settings changed.";
        if !authorized_and_same_usb() { return Err(denied.into()); }
        self.prefs.verify_unchanged()?;
        self.profile.verify_unchanged()?;
        if !authorized_and_same_usb() { return Err(denied.into()); }
        self.prefs.verify_unchanged()?;
        self.profile.verify_unchanged()?;
        if let Some(file) = self.file.take() {
            let absent = self.prefs.file_id().is_none();
            self.prefs.release_replacement_leaf()?;
            // From here on an error is not enough evidence to keep routing
            // with the cached pre-commit port. Require a full owner reload.
            replace(file, absent).map_err(|_| SaveError::Unconfirmed)?;
        }
        Ok(self.next)
    }
}

pub(super) struct SaveTask {
    pub until: Instant,
    stop: Arc<AtomicBool>,
    receipt: mpsc::Receiver<mpsc::SyncSender<()>>,
    result: mpsc::Receiver<Result<Preferences, SaveError>>,
    reported_timeout: bool,
}

pub(super) enum Progress {
    Pending,
    TimedOut,
    Finished(Result<Preferences, SaveError>),
}

impl SaveTask {
    pub(super) fn start(
        route: Arc<OwnerRoute>, paths: Paths, saved: Preferences, profile: Option<String>,
        native_scope: crate::alerts::PreviewGuard, wake: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let watched = route.clone();
        Self::start_with(paths, saved, profile, Some(watched.deadline()), move || {
            let catalog = crate::wizard::setup_usb_windows::Catalog::capture().map_err(|_| "Cannot verify the selected bridge.")?;
            let selected = catalog.selected(route.selected_port()).ok_or("The checked USB device is no longer available.")?;
            if !route.same_present_source(selected, Instant::now()) {
                return Err("The checked USB device changed. Run the bridge check again.".into());
            }
            Ok(route.selected_port().to_owned())
        }, Arc::new(move || native_scope() && watched.current(Instant::now())), wake)
    }

    fn start_with(
        paths: Paths, saved: Preferences, profile: Option<String>,
        witness_deadline: Option<Instant>, verify_source: impl FnOnce() -> Result<String, String> + Send + 'static,
        scope_and_watch: crate::alerts::PreviewGuard, wake: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let now = Instant::now();
        let cap = now + Duration::from_secs(4);
        let until = witness_deadline.map_or(cap, |witness| cap.min(witness));
        if now >= until { return Err("Bridge save authorization expired.".into()); }
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let (request, receipt) = mpsc::sync_channel(1);
        let (send, result) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("pressense-setup-source-save".into()).spawn(move || {
            let allowed = || !worker_stop.load(Ordering::Acquire) && Instant::now() < until
                && scope_and_watch() && Instant::now() < until && !worker_stop.load(Ordering::Acquire);
            let save = || -> Result<Preferences, SaveError> {
                if !allowed() { return Err("Bridge save authorization expired.".into()); }
                let verified_port = verify_source()?;
                if !allowed() {
                    return Err("The checked USB device or foreground changed. Run the bridge check again.".into());
                }
                let prepared = Prepared::stage(&paths, &saved, profile.as_deref(), &verified_port)?;
                let (permit, answer) = mpsc::sync_channel(1);
                if !allowed() || request.try_send(permit).is_err() { return Err("Bridge save authorization expired.".into()); }
                wake();
                let left = until.saturating_duration_since(Instant::now()).min(Duration::from_millis(750));
                answer.recv_timeout(left).map_err(|_| "Bridge save authorization expired.")?;
                prepared.commit(allowed)
            };
            let result = save();
            let _ = send.try_send(result);
            wake();
        }).map_err(|_| "Could not start the private bridge settings writer.")?;
        Ok(Self { until, stop, receipt, result, reported_timeout: false })
    }

    pub(super) fn deadline(&self) -> Option<Instant> { (!self.reported_timeout).then_some(self.until) }

    pub(super) fn revoke(&self) { self.stop.store(true, Ordering::Release); }

    pub(super) fn poll(&mut self, current: impl Fn() -> bool) -> Progress {
        let valid = current();
        let timeout = !self.reported_timeout && (!valid || Instant::now() >= self.until);
        if timeout {
            self.reported_timeout = true;
            self.revoke();
        }
        if let Ok(permit) = self.receipt.try_recv() {
            if !self.reported_timeout && current() && Instant::now() < self.until {
                let _ = permit.try_send(());
            }
        }
        match self.result.try_recv() {
            Ok(result) => Progress::Finished(result),
            Err(mpsc::TryRecvError::Disconnected) => Progress::Finished(Err(SaveError::Unconfirmed)),
            Err(mpsc::TryRecvError::Empty) if timeout => Progress::TimedOut,
            Err(mpsc::TryRecvError::Empty) => Progress::Pending,
        }
    }
}

impl Drop for SaveTask {
    fn drop(&mut self) { self.revoke(); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> (tempfile::TempDir, Paths, Preferences) {
        let folder = tempfile::tempdir().unwrap();
        let paths = Paths::new(folder.path().join("unused"), folder.path().into(), true);
        let prefs = Preferences { port: "COM7".into(), paused: true, lock_grace_ms: 1234, ..Default::default() };
        native::save_file(&paths.prefs, &serde_json::to_vec(&prefs).unwrap()).unwrap();
        native::save_file(&paths.profile, b"away_action = os_idle\n").unwrap();
        (folder, paths, prefs)
    }

    #[test]
    fn legacy_setup_receipt_commits_only_the_port_and_keeps_exact_observed_tune_version() {
        let (_dir, paths, saved) = profile();
        let before = std::fs::read(&paths.profile).unwrap();
        let (source, row) = crate::setup_health_peer::legacy_setup_source_fixture();
        let result = Prepared::stage(&paths, &saved, Some("away_action = os_idle\n"), source.port())
            .unwrap().commit(|| true).unwrap();
        let mut expected = saved;
        expected.port = "COM8".into();
        let disk: Preferences = serde_json::from_slice(&std::fs::read(&paths.prefs).unwrap()).unwrap();
        assert!(result == expected && disk == expected);
        assert_eq!(std::fs::read(&paths.profile).unwrap(), before);
        assert_eq!(source.evidence().verified, Some(("esp32s3".into(), "0.2.0-alpha.13".into())));
        assert!(source.grant(&row).is_some());
    }

    #[test]
    fn persists_only_the_verified_port_and_never_changes_profile() {
        let (_dir, paths, saved) = profile();
        let before = std::fs::read(&paths.profile).unwrap();
        let next = Prepared::stage(&paths, &saved, Some("away_action = os_idle\n"), "COM8")
            .unwrap().commit(|| true).unwrap();
        let mut expected = saved;
        expected.port = "COM8".into();
        assert!(next == expected);
        let disk: Preferences = serde_json::from_slice(&std::fs::read(&paths.prefs).unwrap()).unwrap();
        assert!(disk == expected);
        assert_eq!(std::fs::read(&paths.profile).unwrap(), before);
    }

    #[test]
    fn asynchronous_writer_rechecks_native_scope_after_owner_receipt() {
        for revoked in [true, false] {
            let (_dir, paths, saved) = profile();
            let before = std::fs::read(&paths.prefs).unwrap();
            let native_live = Arc::new(AtomicBool::new(true));
            let worker_signal = native_live.clone();
            let (wake, seen) = mpsc::sync_channel(2);
            let mut task = SaveTask::start_with(paths.clone(), saved, Some("away_action = os_idle\n".into()), None,
                || Ok("COM8".into()), Arc::new(move || worker_signal.load(Ordering::Acquire)),
                move || { let _ = wake.try_send(()); }).unwrap();
            seen.recv_timeout(Duration::from_secs(2)).unwrap(); // staged, not committed
            assert_eq!(std::fs::read(&paths.prefs).unwrap(), before);
            let first = task.poll(|| {
                if revoked { native_live.store(false, Ordering::Release); }
                true // even a positive owner receipt cannot override the native gate
            });
            let outcome = match first {
                Progress::Finished(result) => result,
                Progress::Pending => {
                    seen.recv_timeout(Duration::from_secs(2)).unwrap();
                    let Progress::Finished(result) = task.poll(|| true) else { panic!("missing terminal save"); };
                    result
                }
                Progress::TimedOut => panic!("unexpected Setup deadline"),
            };
            if revoked {
                assert!(outcome.is_err());
                assert_eq!(std::fs::read(&paths.prefs).unwrap(), before);
            } else {
                assert_eq!(outcome.unwrap().port, "COM8");
            }
        }
    }

    #[test]
    fn exact_pins_refuse_same_bytes_on_new_leaf_and_prevent_root_rename() {
        let (folder, paths, saved) = profile();
        let txn = Prepared::stage(&paths, &saved, Some("away_action = os_idle\n"), "COM8").unwrap();
        let raw = std::fs::read(&paths.prefs).unwrap();
        assert!(std::fs::rename(folder.path(), folder.path().with_extension("setup-save-moved")).is_err());
        assert!(std::fs::rename(&paths.profile, folder.path().join("old-presence.conf")).is_err());
        let saved = txn.commit(|| {
            // This is the actual late permission callback; even here another
            // same-byte leaf cannot be substituted before releasing the pin.
            assert!(std::fs::rename(&paths.prefs, folder.path().join("old-desktop.json")).is_err());
            assert_eq!(std::fs::read(&paths.prefs).unwrap(), raw);
            true
        }).unwrap();
        assert_eq!(saved.port, "COM8");
    }

    #[test]
    fn same_content_owner_directory_junction_is_refused_before_staging() {
        let (_data, paths, saved) = profile();
        let outer = tempfile::tempdir().unwrap();
        let alias = outer.path().join("same-content-alias");
        let status = native::command(std::path::Path::new("powershell.exe")).args(["-NoProfile", "-NonInteractive", "-Command",
            "New-Item -ItemType Junction -Path $env:PRESSENSE_TEST_ALIAS -Target $env:PRESSENSE_TEST_DEST -ErrorAction Stop | Out-Null"])
            .env("PRESSENSE_TEST_ALIAS", &alias).env("PRESSENSE_TEST_DEST", &paths.root).status().unwrap();
        assert!(status.success(), "could not construct temporary Windows junction");
        let redirected = Paths::new(paths.agent.clone(), alias.clone(), true);
        let before = std::fs::read(&paths.prefs).unwrap();
        assert!(Prepared::stage(&redirected, &saved, Some("away_action = os_idle\n"), "COM8").is_err());
        let mut entries: Vec<_> = std::fs::read_dir(&paths.root).unwrap()
            .map(|entry| entry.unwrap().file_name()).collect();
        entries.sort();
        assert_eq!(entries, ["desktop.json", "presence.conf"].map(std::ffi::OsString::from));
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), before);
        std::fs::remove_dir(alias).unwrap();
    }

    #[test]
    fn missing_prefs_never_clobbers_an_owner_file_created_at_the_final_boundary() {
        let (_dir, paths, _) = profile();
        std::fs::remove_file(&paths.prefs).unwrap();
        let original = Preferences::default();
        let txn = Prepared::stage(&paths, &original, Some("away_action = os_idle\n"), "COM8").unwrap();
        let other = serde_json::to_vec(&original).unwrap();
        let result = txn.commit_with(|| true, |file, absent| {
            assert!(absent);
            // Linux/Windows atomic no-clobber semantics must protect a new
            // desktop.json even in the last window after all checks.
            std::fs::write(&paths.prefs, &other).unwrap();
            file.commit_if_absent()
        });
        assert!(matches!(result, Err(SaveError::Unconfirmed)));
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), other);
    }

    #[test]
    fn only_a_post_release_replace_error_is_unconfirmed() {
        let (_dir, paths, saved) = profile();
        let before = std::fs::read(&paths.prefs).unwrap();
        let denied = Prepared::stage(&paths, &saved, Some("away_action = os_idle\n"), "COM8").unwrap()
            .commit_with(|| false, |_, _| panic!("denied save must not call replacement"));
        assert!(matches!(denied, Err(SaveError::Denied(_))));
        let uncertain = Prepared::stage(&paths, &saved, Some("away_action = os_idle\n"), "COM8").unwrap()
            .commit_with(|| true, |_, _| Err("fixture replacement returned an error".into()));
        assert!(matches!(uncertain, Err(SaveError::Unconfirmed)));
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), before);
    }

    #[test]
    fn scope_loss_noop_and_stale_revision_stay_safe() {
        let (_dir, paths, saved) = profile();
        let before = std::fs::read(&paths.prefs).unwrap();
        assert!(Prepared::stage(&paths, &saved, Some("away_action = os_idle\n"), "COM8")
            .unwrap().commit(|| false).is_err());
        assert!(Prepared::stage(&paths, &saved, Some("away_action = os_idle\n"), "COM7")
            .unwrap().commit(|| true).is_ok());
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), before);
        assert!(Prepared::stage(&paths, &saved, Some("away_action = screensaver\n"), "COM7").is_err());
        assert!(Prepared::stage(&paths, &saved, Some("away_action = os_idle\n"), "COM00").is_err());
        let mut external = saved.clone();
        external.paused = false;
        native::save_file(&paths.prefs, &serde_json::to_vec(&external).unwrap()).unwrap();
        assert!(Prepared::stage(&paths, &saved, Some("away_action = os_idle\n"), "COM7").is_err());
    }
}
