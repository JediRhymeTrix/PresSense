//! Explicit saved-model removal transaction. Intentionally has no runtime caller.
//! Sole mutable effect is a pinned replacement of one saved presence profile.
#![allow(dead_code)]

use crate::{
    native::{self, Paths, Preferences},
    view_process::FocusProof,
    view_tune_connection::apply::{Error, Prepared},
};
use sha2::{Digest, Sha256};
use std::{sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant}};

const TTL: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Scope {
    pub focus: FocusProof,
    pub page: (u64, u64),
    pub exit: u64,
    pub topology: u64,
    profile: [u8; 32],
    prefs: [u8; 32],
}

impl Scope {
    pub(crate) fn new(focus: FocusProof, page: (u64, u64), exit: u64, topology: u64, profile: &str, prefs: &Preferences) -> Self {
        let (profile, prefs) = Self::revisions(profile, prefs);
        Self { focus, page, exit, topology, profile, prefs }
    }

    pub(crate) fn matches_material(&self, profile: &str, prefs: &Preferences) -> bool {
        (self.profile, self.prefs) == Self::revisions(profile, prefs)
    }

    fn revisions(profile: &str, prefs: &Preferences) -> ([u8; 32], [u8; 32]) {
        (Sha256::digest(profile.as_bytes()).into(),
            Sha256::digest(serde_json::to_vec(prefs).expect("fixed local preferences serialize")).into())
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Quiet {
    pub monitor_stopped: bool,
    pub work_retired: bool,
    pub owner_clean: bool,
    pub foreground: bool,
    pub no_practice: bool,
}

impl Quiet {
    pub(crate) fn permits(self) -> bool {
        self.monitor_stopped && self.work_retired && self.owner_clean && self.foreground && self.no_practice
    }
}

pub(crate) struct Offer { ticket: u64, scope: Scope, until: Instant }
pub(crate) struct Approved(Offer);

impl Offer {
    pub(crate) fn ticket(&self) -> u64 { self.ticket }
    pub(crate) fn deadline(&self) -> Instant { self.until }

    pub(crate) fn current(&self, scope: Scope, quiet: Quiet, now: Instant) -> bool {
        self.scope == scope && quiet.permits() && now < self.until
    }

    pub(crate) fn open(ticket: u64, scope: Scope, quiet: Quiet, saved: &str, prefs: &Preferences, now: Instant) -> Option<Self> {
        match ticket != 0 && scope.page.0 != 0 && scope.page.1 != 0 && quiet.permits()
            && crate::posture_holdout::has_saved_fields(saved)
            && (scope.profile, scope.prefs) == Scope::revisions(saved, prefs) {
            true => Some(Self { ticket, scope, until: now + TTL }),
            false => None,
        }
    }

    pub(crate) fn confirm(self, ticket: u64, current: Scope, quiet: Quiet, affirmed: bool, now: Instant) -> Option<Approved> {
        (ticket == self.ticket && affirmed && self.current(current, quiet, now)).then_some(Approved(self))
    }
}

fn replacement(original: &str) -> Result<String, Error> {
    if original.len() > 8192 || !crate::posture_holdout::has_saved_fields(original) {
        return Err("No valid saved learned fields are available to remove.".into());
    }
    let text = crate::posture_holdout::without_saved_fields(original);
    if text == original || crate::posture_holdout::has_saved_fields(&text) {
        return Err("Cannot safely remove the saved learned fields.".into());
    }
    Ok(text)
}

impl Approved {
    fn stage(self, paths: &Paths, original: &str, prefs: &Preferences, now: Instant,
        validate: impl FnOnce(&str) -> Result<(), String>) -> Result<(Scope, Instant, Prepared), Error> {
        let offer = self.0;
        if now >= offer.until || (offer.scope.profile, offer.scope.prefs) != Scope::revisions(original, prefs) {
            return Err("The reviewed saved learned settings changed.".into());
        }
        let text = replacement(original)?;
        validate(&text)?;
        if Instant::now() >= offer.until { return Err("The review expired.".into()); }
        let stage = Prepared::stage(paths, Some(original), prefs, text)?;
        Ok((offer.scope, offer.until, stage))
    }
}

pub(crate) struct Task {
    scope: Scope,
    until: Instant,
    stop: Arc<AtomicBool>,
    request: mpsc::Receiver<mpsc::SyncSender<bool>>,
    result: mpsc::Receiver<Result<String, Error>>,
    granted: bool,
}

impl Task {
    /// Worker runs only the exact paired helper's non-actuating validate
    /// command, before acquiring writer/file pins. Do not call from a renderer.
    pub(crate) fn start(approval: Approved, paths: Paths, original: String, prefs: Preferences,
        allowed: crate::alerts::PreviewGuard, wake: eframe::egui::Context) -> Result<Self, String> {
        let scope = approval.0.scope;
        let until = approval.0.until.min(Instant::now() + Duration::from_secs(4));
        let stop = Arc::new(AtomicBool::new(false));
        let worker = stop.clone();
        let (ready, request) = mpsc::sync_channel(1);
        let (done, result) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("presense-remove-saved-model".into()).spawn(move || {
            let live = || !worker.load(Ordering::Acquire) && Instant::now() < until
                && allowed() && !worker.load(Ordering::Acquire) && Instant::now() < until;
            let operation = (|| {
                if !live() { return Err("Removal review ended.".into()); }
                let (_, _, stage) = approval.stage(&paths, &original, &prefs, Instant::now(), |text| {
                    let desktop = std::env::current_exe().map_err(|e| e.to_string())?;
                    let helper = crate::view_input::pinned_helper(&paths.agent, &desktop, option_env!("PRESSENSE_HELPER_SHA256"))?;
                    native::with_profile(text, |file| {
                        helper.verify_unchanged()?;
                        if !live() { return Err("Removal review ended.".into()); }
                        crate::owner::run_bounded(native::command(helper.path()).arg("validate").arg(file), until, &worker)
                            .and_then(|output| output.status.success().then_some(())
                                .ok_or("The native validator rejected the profile without learned settings.".into()))
                    })
                })?;
                if !live() { return Err("Removal review ended.".into()); }
                let (allow, receipt) = mpsc::sync_channel(1);
                ready.try_send(allow).map_err(|_| "The removal owner is unavailable.")?;
                wake.request_repaint();
                if receipt.recv_timeout(until.saturating_duration_since(Instant::now()).min(Duration::from_millis(500))) != Ok(true) {
                    return Err("The owner did not authorize the final replacement.".into());
                }
                stage.commit_readback(live)
            })();
            let _ = done.try_send(operation);
            wake.request_repaint();
        }).map_err(|error| error.to_string())?;
        Ok(Self { scope, until, stop, request, result, granted: false })
    }

    pub(crate) fn revoke(&self) { self.stop.store(true, Ordering::Release); }

    fn current(&self, scope: Option<Scope>, quiet: Quiet) -> bool {
        scope == Some(self.scope) && quiet.permits() && Instant::now() < self.until
            && !self.stop.load(Ordering::Acquire)
    }

    /// A renderer disappearing revokes permission, not ownership of an
    /// admitted write. Keep polling while hidden or handling guarded Quit.
    pub(crate) fn poll(&mut self, scope: Option<Scope>, quiet: Quiet, fresh_owner: impl FnOnce() -> bool)
        -> Option<Result<String, Error>> {
        if !self.current(scope, quiet) { self.revoke(); }
        if let Ok(receipt) = self.request.try_recv() {
            if !self.granted && self.current(scope, quiet) && fresh_owner() && self.current(scope, quiet) {
                self.granted = receipt.try_send(true).is_ok();
            } else {
                let _ = receipt.try_send(false);
                self.revoke();
            }
        }
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Disconnected) if self.granted => Some(Err(Error::Unconfirmed)),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("Removal closed before the owner granted permission.".into())),
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}

impl Drop for Task { fn drop(&mut self) { self.revoke(); } }

#[derive(Default)]
pub(crate) struct OwnerSlot { task: Option<Task>, uncertain: bool }
impl OwnerSlot {
    #[cfg(test)]
    pub(crate) fn reserve_fixture(&mut self, scope: Scope) -> mpsc::SyncSender<Result<String, Error>> {
        let (done, result) = mpsc::sync_channel(1);
        let (_, request) = mpsc::sync_channel(1);
        assert!(self.adopt(Task { scope, until: Instant::now() + TTL, request, result,
            stop: Arc::default(), granted: true }).is_ok());
        done
    }

    pub(crate) fn busy(&self) -> bool { self.task.is_some() }
    pub(crate) fn uncertain(&self) -> bool { self.uncertain }
    pub(crate) fn fence(&mut self) { self.uncertain = true; }
    pub(crate) fn revoke(&self) { if let Some(task) = &self.task { task.revoke(); } }
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.task.as_ref().filter(|task| !task.stop.load(Ordering::Acquire)).map(|task| task.until)
    }
    pub(crate) fn adopt(&mut self, task: Task) -> Result<(), Task> {
        if self.busy() || self.uncertain { return Err(task); }
        self.task = Some(task);
        Ok(())
    }
    pub(crate) fn poll(&mut self, scope: Option<Scope>, quiet: Quiet, fresh_owner: impl FnOnce() -> bool)
        -> Option<(Scope, Result<String, Error>)> {
        let task = self.task.as_mut()?;
        let outcome = task.poll(scope, quiet, fresh_owner)?;
        let settled_scope = task.scope;
        self.task.take();
        self.uncertain |= matches!(outcome, Err(Error::Unconfirmed));
        Some((settled_scope, outcome))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAVED: &str = "# first\r\ncalibration_v1_approval=guided-holdout-v1 # keep\r\nreturn_ms=234\r\n";
    const REMOVED: &str = "# first\r\n# keep\r\nreturn_ms=234\r\n";
    const QUIET: Quiet = Quiet { monitor_stopped: true, work_retired: true, owner_clean: true, foreground: true, no_practice: true };
    fn facts() -> (Preferences, Scope) {
        let prefs = Preferences::default();
        let scope = Scope::new(FocusProof::fixture((1, 2), 3), (1, 4), 1, 1, SAVED, &prefs);
        (prefs, scope)
    }
    fn approval(prefs: &Preferences, scope: Scope) -> Approved {
        let now = Instant::now();
        Offer::open(1, scope, QUIET, SAVED, prefs, now).unwrap().confirm(1, scope, QUIET, true, now).unwrap()
    }
    fn scratch(prefs: &Preferences) -> (tempfile::TempDir, Paths) {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new(root.path().join("unused.exe"), root.path().into(), true);
        std::fs::write(&paths.profile, SAVED).unwrap();
        std::fs::write(&paths.prefs, serde_json::to_vec(prefs).unwrap()).unwrap();
        (root, paths)
    }
    #[test]
    fn remove_consent_requires_stopped_clean_scope_and_unexpired_explicit_yes() {
        let (prefs, scope) = facts();
        let now = Instant::now();
        let offer = || Offer::open(1, scope, QUIET, SAVED, &prefs, now).unwrap();
        assert!(Offer::open(1, scope, Quiet { monitor_stopped: false, ..QUIET }, SAVED, &prefs, now).is_none());
        assert!(Offer::open(1, scope, Quiet { no_practice: false, ..QUIET }, SAVED, &prefs, now).is_none());
        assert!(offer().confirm(1, scope, QUIET, false, now).is_none());
        assert!(offer().confirm(2, scope, QUIET, true, now).is_none());
        assert!(offer().confirm(1, Scope { page: (1, 5), ..scope }, QUIET, true, now).is_none());
        assert!(offer().confirm(1, scope, QUIET, true, now + TTL).is_none());
        assert!(offer().confirm(1, scope, QUIET, true, now).is_some());
    }
    #[test]
    fn remove_validate_and_pinned_profile_commit_preserve_bytes_and_prefs() {
        let (prefs, scope) = facts();
        let (_root, paths) = scratch(&prefs);
        assert!(approval(&prefs, scope).stage(&paths, SAVED, &prefs, Instant::now(), |_| Err("failed".into())).is_err());
        let (_, _, stage) = approval(&prefs, scope).stage(&paths, SAVED, &prefs, Instant::now(),
            |text| { assert_eq!(text, REMOVED); Ok(()) }).unwrap();
        assert!(std::fs::rename(&paths.profile, paths.root.join("backup")).is_err());
        let checks = std::cell::Cell::new(0);
        assert!(stage.commit(|| { checks.set(checks.get() + 1); checks.get() == 1 }).is_err());
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), SAVED);
        let (_, _, stage) = approval(&prefs, scope).stage(&paths, SAVED, &prefs, Instant::now(), |_| Ok(())).unwrap();
        assert_eq!(stage.commit_readback(|| true), Ok(REMOVED.into()));
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), REMOVED);
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), serde_json::to_vec(&prefs).unwrap());
    }
    #[test]
    fn remove_stage_rejects_other_material_and_stale_disk() {
        let (prefs, scope) = facts();
        let (_root, paths) = scratch(&prefs);
        let mut changed = prefs.clone(); changed.paused = true;
        assert!(approval(&prefs, scope).stage(&paths, SAVED, &changed, Instant::now(), |_| panic!()).is_err());
        std::fs::write(&paths.profile, "# changed").unwrap();
        assert!(approval(&prefs, scope).stage(&paths, SAVED, &prefs, Instant::now(), |_| Ok(())).is_err());
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), "# changed");
    }
    #[test]
    fn remove_owner_keeps_granted_write_on_close_and_fences_lost_result() {
        let (_, scope) = facts();
        let (send, request) = mpsc::sync_channel(1);
        let (finish, result) = mpsc::sync_channel(1);
        let mut owner = OwnerSlot::default();
        assert!(owner.adopt(Task { scope, until: Instant::now() + TTL, stop: Arc::default(),
            request, result, granted: false }).is_ok());
        let (answer, reply) = mpsc::sync_channel(1);
        send.try_send(answer).unwrap();
        assert!(owner.poll(Some(scope), QUIET, || true).is_none());
        assert_eq!(reply.try_recv(), Ok(true));
        assert!(owner.poll(None, Quiet::default(), || panic!()).is_none() && owner.busy());
        drop(finish);
        assert!(matches!(owner.poll(None, Quiet::default(), || panic!()), Some((original, Err(Error::Unconfirmed))) if original == scope));
        assert!(!owner.busy() && owner.uncertain());
    }

    #[test]
    fn remove_cancel_denies_queued_receipt_and_keeps_busy_until_worker_settles() {
        let (prefs, scope) = facts();
        let (send, request) = mpsc::sync_channel(1);
        let (finish, result) = mpsc::sync_channel(1);
        let mut owner = OwnerSlot::default();
        let until = Instant::now() + TTL;
        assert!(owner.adopt(Task { scope, until, stop: Arc::default(),
            request, result, granted: false }).is_ok());
        assert_eq!(owner.deadline(), Some(until));
        let (answer, reply) = mpsc::sync_channel(1);
        send.try_send(answer).unwrap();
        owner.revoke();
        assert!(owner.poll(Some(scope), QUIET, || panic!("cancel cannot grant")).is_none());
        assert_eq!(reply.try_recv(), Ok(false));
        assert!(owner.busy());
        assert_eq!(owner.deadline(), None);
        drop(finish);
        let (original, outcome) = owner.poll(None, Quiet::default(), || panic!()).unwrap();
        assert!(matches!(outcome, Err(Error::Rejected(_))));
        assert!(original.matches_material(SAVED, &prefs));
        assert!(!original.matches_material("# newer", &prefs));
        assert!(!owner.busy() && !owner.uncertain());
    }
}
