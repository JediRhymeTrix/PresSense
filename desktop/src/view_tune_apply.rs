//! Pinned, profile-only disk stage for confirmed exact Holdout Apply.
use crate::{native::{self, Paths, Preferences, ProfileWriter, StagedFile},
    pinned_settings_file::{LeafMode, PinnedLocalFile}};
use std::ffi::OsStr;

pub(crate) struct Prepared {
    // Temporary cleanup must happen before directory pins/writer release.
    file: Option<StagedFile>,
    profile: PinnedLocalFile,
    prefs: PinnedLocalFile,
    _writer: ProfileWriter,
    text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error { Rejected(String), Unconfirmed }
impl From<String> for Error { fn from(value: String) -> Self { Self::Rejected(value) } }
impl From<&str> for Error { fn from(value: &str) -> Self { Self::Rejected(value.into()) } }

impl Prepared {
    pub(crate) fn stage(paths: &Paths, original: Option<&str>, expected_prefs: &Preferences,
        text: String) -> Result<Self, Error> {
        if text.len() > 8192 || paths.profile != paths.root.join("presence.conf")
            || paths.prefs != paths.root.join("desktop.json")
        { return Err("The learned profile or owner settings location is invalid.".into()); }
        let mut profile = PinnedLocalFile::open(&paths.root, OsStr::new("presence.conf"), LeafMode::ReplaceExclusive)?;
        let scoped = Paths::new(paths.agent.clone(), profile.root().to_owned(), paths.portable);
        let writer = native::profile_writer_existing_plain(&scoped)?;
        let mut prefs = PinnedLocalFile::open(&paths.root, OsStr::new("desktop.json"), LeafMode::ReadOnly)?;
        if prefs.root() != profile.root() { return Err("The owner settings directory changed.".into()); }
        profile.pin_leaf()?;
        prefs.pin_leaf()?;
        if profile.read()?.as_deref() != original.map(str::as_bytes) {
            return Err("The saved profile changed since your Holdout.".into());
        }
        let actual: Preferences = match prefs.read()? {
            Some(bytes) if bytes.len() <= 4096 => serde_json::from_slice(&bytes)
                .map_err(|_| "The owner routing settings cannot be verified.")?,
            _ => return Err("The owner routing settings cannot be verified.".into()),
        };
        if actual != *expected_prefs { return Err("The saved bridge or display route changed.".into()); }
        let file = if original == Some(text.as_str()) { None }
            else { Some(native::stage_file(profile.path(), text.as_bytes())?) };
        Ok(Self { file, profile, prefs, _writer: writer, text })
    }

    pub(crate) fn commit(self, allowed: impl Fn() -> bool) -> Result<String, Error> {
        self.commit_with(allowed, |file, absent|
            if absent { file.commit_if_absent() } else { file.commit() })
    }

    /// Read the exact replacement while this transaction still holds the
    /// common writer, parent directories and the original preferences.
    pub(crate) fn commit_readback(self, allowed: impl Fn() -> bool) -> Result<String, Error> {
        let root = self.profile.root().to_owned();
        let expected = self.text.clone();
        self.commit_with(allowed, |file, absent| {
            if absent { file.commit_if_absent()?; } else { file.commit()?; }
            let mut observed = PinnedLocalFile::open(&root, OsStr::new("presence.conf"), LeafMode::ReadOnly)?;
            observed.pin_leaf()?;
            if observed.read()?.as_deref() != Some(expected.as_bytes()) {
                return Err("The replaced learned settings could not be verified.".into());
            }
            Ok(())
        })
    }

    fn commit_with(mut self, allowed: impl Fn() -> bool,
        replace: impl FnOnce(StagedFile, bool) -> Result<(), String>) -> Result<String, Error> {
        let denied = "Learned settings not saved because Tune, the bridge or the display route changed.";
        self.profile.verify_unchanged()?;
        self.prefs.verify_unchanged()?;
        if !allowed() { return Err(denied.into()); }
        self.profile.verify_unchanged()?;
        self.prefs.verify_unchanged()?;
        if !allowed() { return Err(denied.into()); }
        if let Some(file) = self.file.take() {
            let absent = self.profile.file_id().is_none();
            self.profile.release_replacement_leaf()?;
            replace(file, absent).map_err(|_| Error::Unconfirmed)?;
        }
        Ok(self.text)
    }
}

// Display IDs are case-insensitive ASCII. Bijection matters: a duplicate
// returned by the native plan must not impersonate a missing output.
fn same_ids(left: &[String], right: &[String]) -> bool {
    left.len() == right.len() && right.iter().all(|target|
        left.iter().filter(|id| id.eq_ignore_ascii_case(target)).count() == 1)
}

pub(crate) struct Task {
    pub scope: super::Scope,
    pub until: std::time::Instant,
    pub receipt: std::sync::mpsc::Receiver<super::OwnerReceipt>,
    pub result: std::sync::mpsc::Receiver<Result<String, Error>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Task {
    #[cfg(test)]
    pub(crate) fn fixture(scope: super::Scope) ->
        (Self, std::sync::mpsc::SyncSender<Result<String, Error>>) {
        let (_ask, receipt) = std::sync::mpsc::sync_channel(1);
        let (send, result) = std::sync::mpsc::sync_channel(1);
        (Self { scope, until: std::time::Instant::now() + std::time::Duration::from_secs(5),
            receipt, result, stop: std::sync::Arc::default() }, send)
    }

    pub(crate) fn cancel(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
    }

    pub(crate) fn start(scope: super::Scope, evidence: super::HoldoutEvidence,
        paths: Paths, prefs: Preferences, original: Option<String>,
        native_scope: crate::alerts::PreviewGuard, wake: eframe::egui::Context) -> Result<Self, String> {
        use std::{sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant}};
        if !evidence.score.continuous_match() || !evidence.device_current() || !native_scope() {
            return Err("A fresh, passing independent Holdout is required.".into());
        }
        let route = native::LearnedDisplayRoute::from_preferences(&prefs)?;
        let until = (Instant::now() + Duration::from_secs(5)).min(evidence.expiry());
        let (ask, receipt) = mpsc::sync_channel(1);
        let (reply, result) = mpsc::sync_channel(1);
        let stop: Arc<AtomicBool> = Arc::default();
        let canceled = stop.clone();
        std::thread::Builder::new().name("pressense-confirmed-tune-apply".into()).spawn(move || {
            let live = || Instant::now() < until && !canceled.load(Ordering::Acquire)
                && evidence.device_current() && native_scope() && !canceled.load(Ordering::Acquire);
            let attempt = (|| {
                if !live() { return Err("The Tune Apply offer expired.".into()); }
                let catalog = crate::wizard::setup_usb_windows::Catalog::capture()
                    .map_err(|_| "Cannot verify the saved USB route.")?;
                if catalog.selected(&prefs.port) != Some(&evidence.witness.device) || !live() {
                    return Err("The saved USB bridge changed since Holdout.".into());
                }
                let desktop = std::env::current_exe().map_err(|_| "Cannot resolve the paired PresSense bundle.")?;
                let helper = crate::view_input::pinned_helper(&paths.agent, &desktop, option_env!("PRESSENSE_HELPER_SHA256"))?;
                let profile = original.as_deref().unwrap_or(native::DEFAULT_PROFILE);
                let baseline = crate::tuning_model::Draft::load(profile);
                let text = evidence.frozen.write_profile(profile, &evidence.draft, Some(&baseline), &evidence.witness.source)?;
                let before = crate::view_topology::bounded_capture(until.min(Instant::now() + Duration::from_millis(250)))
                    .ok_or("Cannot verify the selected display route.")?;
                if !live() { return Err("The Tune Apply offer expired.".into()); }
                let verify = |route: &native::LearnedDisplayRoute| -> Result<(), String> {
                    let selection = route.capture()?;
                    native::with_profile(&text, |file| {
                        helper.verify_unchanged()?;
                        if !live() { return Err("The Tune Apply offer expired.".into()); }
                        native::learned_capability(helper.path(), file, &prefs.port, &selection)
                    })
                };
                let groups = match &route {
                    native::LearnedDisplayRoute::Display(target) => {
                        if !before.covers_target_uniquely(target) { return Err("The selected display is unavailable.".into()); }
                        verify(&route)?;
                        None
                    }
                    native::LearnedDisplayRoute::Groups(path) => {
                        let path = std::path::Path::new(path);
                        if path.parent() != Some(paths.root.as_path()) {
                            return Err("Use the owner-generated display group before applying Tune.".into());
                        }
                        let manifest = crate::view_group_manifest::Snapshot::capture(path)?;
                        let ids = manifest.generated_ids()?;
                        if !before.covers_ids(&ids) { return Err("The display group must match every active output.".into()); }
                        manifest.compiled_with(|copy| {
                            let checked_path = copy.to_str().ok_or("Cannot encode the checked display group.")?;
                            let checked_route = native::LearnedDisplayRoute::Groups(checked_path.into());
                            let mut checked_prefs = prefs.clone();
                            checked_prefs.groups = checked_path.into();
                            let selected = crate::app::Desktop::native_tune_group_plan(helper.path().to_owned(),
                                text.clone(), checked_prefs, until, &canceled)?;
                            if !before.covers_ids(&selected) || !same_ids(&selected, &ids) {
                                return Err("The canonical learned plan and selected display group differ.".into());
                            }
                            verify(&checked_route)
                        })?;
                        Some((manifest, ids))
                    }
                };
                if !live() { return Err("The Tune Apply offer expired.".into()); }
                let observed = Instant::now();
                let after = crate::view_topology::bounded_capture(until.min(observed + Duration::from_millis(100)))
                    .ok_or("Cannot verify the selected display.")?;
                if groups.as_ref().is_some_and(|(_, ids)| !after.covers_ids(ids)) {
                    return Err("The current outputs no longer match the learned group.".into());
                }
                let topology = crate::view_topology::Proof::match_reads(before, after, observed)
                    .ok_or("The display route changed during Apply.")?;
                let held_group = groups.as_ref().map(|(manifest, _)| manifest.repin_for_commit()).transpose()?;
                let prepared = Prepared::stage(&paths, original.as_deref(), &prefs, text)?;
                let gate = || topology.recent(Instant::now()) && live()
                    && held_group.as_ref().is_none_or(|pin| pin.verify_unchanged().is_ok())
                    && topology.recent(Instant::now());
                if !gate() { return Err("Display or Tune changed during the learned save.".into()); }
                // Pins and the shared writer are held through the exact final
                // owner receipt. No driver query, helper start or unbounded
                // receipt wait occurs while they are held.
                let (ack, decision) = mpsc::sync_channel(1);
                ask.try_send(ack).map_err(|_| "The Tune owner is unavailable.")?;
                wake.request_repaint();
                let commit_by = until.min(observed + Duration::from_millis(100));
                if decision.recv_timeout(commit_by.saturating_duration_since(Instant::now())) != Ok(true) {
                    return Err("Tune or the owner settings changed before Apply.".into());
                }
                prepared.commit(gate)
            })();
            let _ = reply.try_send(attempt);
            wake.request_repaint();
        }).map_err(|e| e.to_string())?;
        Ok(Self { scope, until, receipt, result, stop })
    }
}
impl Drop for Task { fn drop(&mut self) { self.cancel(); } }

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> (tempfile::TempDir, Paths, Preferences) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("unused-agent.exe"), dir.path().to_owned(), true);
        let prefs = Preferences { port: "COM7".into(), ..Default::default() };
        std::fs::write(&paths.prefs, serde_json::to_vec(&prefs).unwrap()).unwrap();
        std::fs::write(&paths.profile, "before").unwrap();
        (dir, paths, prefs)
    }

    #[test]
    fn tune_apply_cross_thread_owner_topology_revokes_after_receipt() {
        unsafe extern "C" {
            fn ps_view_topology_epoch() -> u64;
            fn ps_view_topology_fixture_publish();
        }
        let (_dir, paths, prefs) = scratch();
        unsafe { ps_view_topology_fixture_publish(); }
        let admitted = unsafe { ps_view_topology_epoch() };
        assert!(admitted > 1);
        let (before, before_worker) = std::sync::mpsc::sync_channel(1);
        let (revoked, after_worker) = std::sync::mpsc::sync_channel(1);
        let worker_paths = paths.clone();
        let worker = std::thread::spawn(move || {
            assert_eq!(unsafe { ps_view_topology_epoch() }, admitted, "worker sees the real owner epoch");
            let stage = Prepared::stage(&worker_paths, Some("before"), &prefs, "after".into()).unwrap();
            let mut_gate_count = std::cell::Cell::new(0);
            stage.commit(|| {
                mut_gate_count.set(mut_gate_count.get() + 1);
                if mut_gate_count.get() == 1 {
                    before.send(()).unwrap(); // First exact gate passed.
                    after_worker.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
                    true
                } else {
                    unsafe { ps_view_topology_epoch() == admitted }
                }
            })
        });
        before_worker.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        unsafe { ps_view_topology_fixture_publish(); }
        revoked.send(()).unwrap();
        assert!(matches!(worker.join().unwrap(), Err(Error::Rejected(_))));
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), "before");
    }

    #[test]
    fn tune_apply_group_requires_exact_unique_native_target_ids() {
        let manifest = ["Display A".into(), "Display B".into()];
        assert!(same_ids(&["display B".into(), "DISPLAY A".into()], &manifest));
        assert!(!same_ids(&["Display A".into(), "DISPLAY A".into()], &manifest));
        assert!(!same_ids(&["Display A".into(), "Display C".into()], &manifest));
    }

    #[test]
    fn tune_apply_denied_during_final_gate_preserves_both_files() {
        let (_dir, paths, prefs) = scratch();
        let save = Prepared::stage(&paths, Some("before"), &prefs, "after".into()).unwrap();
        let attempt = std::cell::Cell::new(0);
        assert!(matches!(save.commit(|| { attempt.set(attempt.get()+1); attempt.get() == 1 }),
            Err(Error::Rejected(_))));
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), "before");
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), serde_json::to_vec(&prefs).unwrap());
    }

    #[test]
    fn tune_apply_exact_pinned_file_saves_profile_only() {
        let (_dir, paths, prefs) = scratch();
        let save = Prepared::stage(&paths, Some("before"), &prefs, "after".into()).unwrap();
        assert!(std::fs::rename(&paths.profile, paths.root.join("other")).is_err());
        assert_eq!(save.commit(|| true), Ok("after".into()));
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), "after");
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), serde_json::to_vec(&prefs).unwrap());
    }

    #[test]
    fn tune_apply_failed_replace_is_not_claimed_as_unchanged() {
        let (_dir, paths, prefs) = scratch();
        let save = Prepared::stage(&paths, Some("before"), &prefs, "after".into()).unwrap();
        assert_eq!(save.commit_with(|| true, |_, _| Err("uncertain".into())), Err(Error::Unconfirmed));
    }
}
