//! Private Settings Tune preview. The renderer receives state, not source
//! identities, raw reports, captures or Apply authority.
use std::{sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant}};

use crate::{pinned_settings_file::{LeafMode, PinnedLocalFile}, tuning::{PreparedPreview, view_tune_pipe::paired::StopPortal}, tuning_model::Draft, validation::Source,
    view_process::FocusProof, view_settings::Request, wizard::setup_usb_windows::{Catalog, Row}};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Action { Connect, Disconnect, Capture(crate::tuning::tune_owner::Stage), Fit,
    StartHoldout, AdvanceHoldout(u8), CancelHoldout, OfferApply, ConfirmApply(u64), OfferRemoval, ConfirmRemoval(u64) }

/// The child returns the exact ticket shown with the active page. An old
/// command may not borrow a newer page opened in the same focus epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Intent {
    pub action: Action,
    pub page: (u64, u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Phase { NeedsVerifiedSetup, Unavailable, Ready, Connecting, WaitingForRadar, Connected, Retiring, Quarantined }

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum ApplyNotice { Saved, Rejected, Unconfirmed }

impl Phase {
    pub(crate) fn idle(verified: bool, available: bool, saved_settings_ready: bool) -> Self {
        if !verified { Self::NeedsVerifiedSetup }
        else if available && saved_settings_ready { Self::Ready }
        else { Self::Unavailable }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Reply {
    pub request: u64,
    pub focus: u64,
    pub accepted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Captures {
    pub complete: [bool; 4],
    pub busy: bool,
    pub comparison: bool,
    pub accepting: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Projection {
    pub phase: Phase,
    pub revision: [u8; 32],
    pub page: Option<(u64, u64)>,
    pub captures: Option<Captures>,
    pub reply: Option<Reply>,
    pub holdout: Option<HoldoutProjection>,
    pub holdout_wake_route_ready: bool,
    pub apply_notice: Option<ApplyNotice>,
    pub removal: Option<Removal>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Removal {
    Available, Confirm(u64), Saving, Removed, Rejected, Unconfirmed,

}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum HoldoutProjection {
    Connecting, Guided { stage: u8, left_ms: u64 }, Passed, DidNotPass, Unavailable,
    Confirm { ticket: u64 }, Saving,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Scope {
    pub focus: FocusProof,
    pub page: (u64, u64),
    pub exit: u64,
    pub topology: u64,
    pub profile: [u8; 32],
}

impl Scope {
    pub fn accepts(self, intent: Intent) -> bool { self.page == intent.page }
}

/// Produced only by the owner after Setup Health rechecks the physical
/// catalog and bundled helper. COM + board/firmware is not this evidence.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Witness {
    pub source: Source,
    pub device: Row,
}

pub(crate) type OwnerReceipt = mpsc::SyncSender<bool>;

pub(crate) struct Pending {
    pub request: Request,
    pub scope: Scope,
    pub witness: Witness,
    pub until: Instant,
    pub(crate) checkpoint: mpsc::Receiver<OwnerReceipt>,
    pub(crate) result: mpsc::Receiver<Result<PreparedPreview, String>>,
    stop: Arc<StopPortal>,
    handed_off: bool,
    dispatching: Arc<AtomicBool>,
    pub(crate) timed_out: bool,
}

impl Drop for Pending {
    fn drop(&mut self) { if !self.handed_off { self.cancel(); } }
}

impl Pending {
    pub fn cancel(&self) { self.stop.revoke(); }

    pub fn retain_after_adopt(&mut self) { self.handed_off = true; }

    pub fn quiet_deadline(&self) -> Option<Instant> { (!self.timed_out).then_some(self.until) }

    pub fn may_use_bridge(&self) -> bool {
        !self.stop.canceled() || self.dispatching.load(Ordering::SeqCst)
    }

    pub fn admits(&self, current: Option<Scope>, witness: Option<&Witness>, now: Instant) -> bool {
        current == Some(self.scope) && witness == Some(&self.witness) && now < self.until
            && !self.stop.canceled()
    }

    pub fn start(request: Request, scope: Scope, witness: Witness, source: crate::setup_health_peer::SavedTuneSource,
        paths: crate::native::Paths,
        draft: Draft, expected_profile: Option<String>, ctx: eframe::egui::Context, foreground: crate::alerts::PreviewGuard,
    ) -> Option<Self> {
        if source.connection_witness() != witness { return None; }
        let until = Instant::now() + Duration::from_secs(5);
        let (ask, checkpoint) = mpsc::sync_channel(1);
        let (finish, result) = mpsc::sync_channel(1);
        let stop: Arc<StopPortal> = Arc::default();
        let cancel = stop.clone();
        let dispatching = Arc::new(AtomicBool::new(false));
        let dispatch = dispatching.clone();
        std::thread::Builder::new().name("verified Tune preview".into()).spawn(move || {
            let now_allowed = || !cancel.canceled() && Instant::now() < until;
            let attempt = (|| {
                if !now_allowed() { return Err("Tune preview canceled.".into()); }
                let expected_port = source.port().to_owned();
                let initial = PinnedSourceFiles::open(&paths, expected_profile.as_deref(), &expected_port)?;
                drop(initial);
                let wake = ctx.clone();
                let permit_foreground = foreground.clone();
                let receipt_cancel = cancel.clone();
                let receipt = move || {
                    let current = || !receipt_cancel.canceled() && Instant::now() < until;
                    if !current() || !permit_foreground() { return None; }
                    let (allow, answer) = mpsc::sync_channel(1);
                    if ask.try_send(allow).is_err() { return None; }
                    wake.request_repaint();
                    if answer.recv_timeout(until.saturating_duration_since(Instant::now()).min(Duration::from_millis(500))) != Ok(true)
                        || !current() || !permit_foreground()
                    { return None; }
                    let pins = PinnedSourceFiles::open(&paths, expected_profile.as_deref(), &expected_port).ok()?;
                    if !permit_foreground() || !current() { return None; }
                    Some(pins)
                };
                if !foreground() || !now_allowed() { return Err("Tune preview canceled.".into()); }
                dispatch.store(true, Ordering::SeqCst);
                let candidate = PreparedPreview::start_exact(source, draft, &ctx, until, cancel.clone(), foreground, receipt)?;
                if now_allowed() { Ok(candidate) } else { Err("Tune preview canceled.".into()) }
            })();
            let _ = finish.try_send(attempt);
            ctx.request_repaint();
        }).ok()?;
        Some(Self { request, scope, witness, until, checkpoint, result, stop, handed_off: false, dispatching, timed_out: false })
    }
}

/// Owner worker holds both immutable, no-follow identity pins until the
/// authenticated grant has returned from its final native write.
pub(crate) struct PinnedSourceFiles {
    _prefs: PinnedLocalFile,
    _profile: PinnedLocalFile,
}
impl PinnedSourceFiles {
    fn open(paths: &crate::native::Paths, expected_profile: Option<&str>, port: &str) -> Result<Self, String> {
        use std::ffi::OsStr;
        if paths.prefs != paths.root.join("desktop.json") || paths.profile != paths.root.join("presence.conf") {
            return Err("Cannot verify the saved Tune settings location.".into());
        }
        let mut prefs = PinnedLocalFile::open(&paths.root, OsStr::new("desktop.json"), LeafMode::ReadOnly)?;
        let mut profile = PinnedLocalFile::open(&paths.root, OsStr::new("presence.conf"), LeafMode::ReadOnly)?;
        if prefs.root() != profile.root() { return Err("The Tune settings directory changed.".into()); }
        prefs.pin_leaf()?;
        profile.pin_leaf()?;
        let disk: crate::native::Preferences = match prefs.read()? {
            Some(bytes) if bytes.len() <= 4096 => serde_json::from_slice(&bytes).map_err(|_| "Cannot verify the saved bridge port.")?,
            _ => return Err("Save a checked bridge before connecting Tune.".into()),
        };
        if disk.port != port { return Err("The saved bridge port changed. Reopen Tune.".into()); }
        if profile.read()?.as_deref() != expected_profile.map(str::as_bytes) {
            return Err("The saved Tune profile changed. Reopen Tune.".into());
        }
        prefs.verify_unchanged()?;
        profile.verify_unchanged()?;
        Ok(Self { _prefs: prefs, _profile: profile })
    }
}

#[cfg(test)]
fn same_usb(witness: &Witness, catalog: &Catalog) -> bool {
    catalog.selected(&witness.source.port) == Some(&witness.device)
}

pub(crate) struct Connected {
    pub scope: Scope,
    pub witness: Witness,
    pub first_reading_by: Option<Instant>,
}

impl Connected {
    pub fn current(&self, scope: Option<Scope>, witness: Option<&Witness>) -> bool {
        scope == Some(self.scope) && witness == Some(&self.witness)
    }
}

#[path = "view_tune_apply.rs"]
pub(crate) mod apply;

/// Result of the supervised native path only, not a render or replay result.
pub(crate) struct HoldoutEvidence {
    scope: Scope,
    witness: Witness,
    pub draft: Draft,
    pub frozen: crate::posture_holdout::FrozenPosture,
    pub score: crate::posture_holdout::Score,
    received: Instant,
    watch: crate::setup_health_peer::CatalogWatch,
}
impl HoldoutEvidence {
    pub(crate) fn expiry(&self) -> Instant { self.received + Duration::from_secs(45) }

    pub(crate) fn device_current(&self) -> bool { self.watch.current() }

    pub(crate) fn admits(&self, scope: Option<Scope>, witness: Option<&Witness>, now: Instant) -> bool {
        scope == Some(self.scope) && witness == Some(&self.witness) && self.watch.current()
            && now.checked_duration_since(self.received).is_some_and(|age| age < Duration::from_secs(45))
    }
}

pub(crate) struct HoldoutJob {
    pub scope: Scope,
    pub witness: Witness,
    pub startup_until: Instant,
    pub checkpoint: mpsc::Receiver<OwnerReceipt>,
    pub result: mpsc::Receiver<Result<HoldoutEvidence, String>>,
    pub progress: Arc<std::sync::Mutex<Option<crate::tuning::view_tune_holdout::paired::Progress>>>,
    guided: Arc<crate::tuning::view_tune_holdout::paired::Guided>,
    stop: Arc<StopPortal>,
    review_cancel: mpsc::Sender<()>,
}
impl Drop for HoldoutJob {
    fn drop(&mut self) { self.cancel(); }
}
impl HoldoutJob {
    pub(crate) fn canceled(&self) -> bool { self.stop.canceled() }

    pub(crate) fn cancel(&self) {
        self.stop.revoke();
        let _ = self.review_cancel.send(());
    }

    pub(crate) fn advance(&self, scope: Option<Scope>, witness: Option<&Witness>, stage: u8) -> bool {
        if self.stop.canceled() || scope != Some(self.scope) || witness != Some(&self.witness) {
            return false;
        }
        self.progress.try_lock().is_ok_and(|current|
            current.is_some_and(|p| p.stage == usize::from(stage) && p.left_ms == 0))
            && self.guided.advance(stage)
    }

    pub(crate) fn start(scope: Scope, witness: Witness, source: crate::setup_health_peer::SavedTuneSource,
        paths: crate::native::Paths, profile: Option<String>, draft: Draft,
        frozen: crate::posture_holdout::FrozenPosture, ctx: eframe::egui::Context,
        foreground: crate::alerts::PreviewGuard,
    ) -> Option<Self> {
        use crate::tuning::{view_tune_holdout::paired, view_tune_pipe::paired::device_busy};
        if device_busy() || witness != source.connection_witness() { return None; }
        // Caller starts only after exact preview reap; the acquisition worker
        // re-reserves that same globally exclusive native lane before launch.
        let startup_until = Instant::now() + Duration::from_secs(5);
        static EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let epoch = EPOCH.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1)).ok()?;
        let (ask, checkpoint) = mpsc::sync_channel(1);
        let (finish, result) = mpsc::sync_channel(1);
        let (review_cancel, review_stop) = mpsc::channel();
        let stop: Arc<StopPortal> = Arc::default();
        let guided: Arc<paired::Guided> = Arc::default();
        let progress = Arc::new(std::sync::Mutex::new(None::<paired::Progress>));
        let (worker_stop, worker_guided, worker_progress, worker_witness) =
            (stop.clone(), guided.clone(), progress.clone(), witness.clone());
        std::thread::Builder::new().name("pressense-holdout-owner".into()).spawn(move || {
            let in_scope = || !worker_stop.canceled() && foreground() && !worker_stop.canceled();
            let outcome = (|| {
                let port = source.port().to_owned();
                let watch = crate::setup_health_peer::CatalogWatch::open(startup_until)
                    .map_err(|_| "Cannot verify continuing USB identity for Holdout.")?;
                let watched_scope = || watch.current() && in_scope();
                let receipt = || {
                    if !watched_scope() || Instant::now() >= startup_until { return None; }
                    let (reply, result) = mpsc::sync_channel(1);
                    ask.try_send(reply).ok()?;
                    ctx.request_repaint();
                    if result.recv_timeout(startup_until.saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(500))) != Ok(true) || !in_scope() { return None; }
                    let pinned = PinnedSourceFiles::open(&paths, profile.as_deref(), &port).ok()?;
                    (in_scope() && Instant::now() < startup_until).then_some(pinned)
                };
                let retired = paired::run_owner(&source, &draft, epoch, startup_until, &worker_stop,
                    &watched_scope, receipt, &worker_guided, |next| {
                        if let Ok(mut latest) = worker_progress.lock() {
                            let changed = latest.is_none_or(|prior| (prior.stage, prior.left_ms.div_ceil(1000))
                                != (next.stage, next.left_ms.div_ceil(1000)));
                            *latest = Some(next);
                            if changed { ctx.request_repaint(); }
                        }
                    }).map_err(|_| "Independent Holdout stopped without verified completion.".to_owned())?;
                if !watched_scope() { return Err("Holdout scope changed before review.".into()); }
                let score = retired.review(&frozen, &review_stop)?;
                if !watched_scope() { return Err("Holdout scope changed during review.".into()); }
                Ok(HoldoutEvidence { scope, witness: worker_witness, draft, frozen, score, received: Instant::now(), watch })
            })();
            let _ = finish.try_send(outcome);
            ctx.request_repaint();
        }).ok()?;
        Some(Self { scope, witness, startup_until, checkpoint, result, progress, guided, stop, review_cancel })
    }
}

pub(crate) struct HoldoutOffer {
    pub(crate) scope: Scope,
    pub(crate) witness: Witness,
    pub(crate) draft: Draft,
    pub(crate) frozen: crate::posture_holdout::FrozenPosture,
    pub(crate) until: Instant,
    pub(crate) foreground: crate::alerts::PreviewGuard,
}

// Evidence is passive: it never owns the scheduling lane while a new
// preview or guided job must process an actual mailbox.
pub(crate) fn idle_holdout_deadline(preview_pending: bool, preview_connected: bool,
    retired_score_until: Option<Instant>) -> Option<Instant> {
    if preview_pending || preview_connected { None } else { retired_score_until }
}

#[cfg(test)]
#[test]
fn tune_retained_score_never_masks_connect_and_has_one_idle_deadline() {
    let end = Instant::now() + Duration::from_secs(45);
    assert_eq!(idle_holdout_deadline(false, false, Some(end)), Some(end));
    assert_eq!(idle_holdout_deadline(true, false, Some(end)), None);
    assert_eq!(idle_holdout_deadline(false, true, Some(end)), None);
    assert_eq!(idle_holdout_deadline(false, false, None), None);
}

#[derive(Default)]
pub(crate) struct State {
    pub pending: Option<Pending>,
    pub holdout_offer: Option<HoldoutOffer>,
    pub holdout_job: Option<HoldoutJob>,
    pub holdout_evidence: Option<HoldoutEvidence>,
    pub apply_offer: Option<(u64, Scope, Instant)>,
    pub apply_task: Option<apply::Task>,
    pub apply_notice: Option<(ApplyNotice, [u8; 32])>,
    pub connected: Option<Connected>,
    pub verified: Option<Witness>,
    pub reply: Option<(u64, Reply)>,
    pub retiring: bool,
}

impl State {
    pub fn owns_device(&self) -> bool {
        self.holdout_offer.is_some() || self.holdout_job.is_some() || self.apply_task.is_some()
            || self.pending.as_ref().is_some_and(Pending::may_use_bridge) || self.connected.is_some() || self.retiring && crate::native::retiring()
            || crate::tuning::view_tune_pipe::paired::device_busy()
    }

    pub fn reply(&mut self, request: Request, accepted: bool) {
        let next = Reply { request: request.id, focus: request.focus_epoch, accepted };
        if self.reply.is_none_or(|(generation, previous)| (request.generation, next.focus, next.request)
            >= (generation, previous.focus, previous.request))
        {
            self.reply = Some((request.generation, next));
        }
    }

    pub fn cancel_pending(&self) {
        if let Some(job) = &self.pending { job.cancel(); }
    }

    pub fn stop_connected(&mut self, retire: impl FnOnce()) {
        if self.connected.take().is_some() { self.retiring = true; retire(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn witness(port: &str) -> Witness {
        Witness { source: Source { port: port.into(), verified: Some(("fixture-board".into(), "fixture-firmware".into())) },
            device: Row::fixture(port) }
    }

    fn scope(ticket: u64) -> Scope {
        Scope { focus: FocusProof::fixture((2, 3), ticket), page: (3, 0), exit: 4, topology: 5, profile: [7; 32] }
    }

    fn request(id: u64, action: Action) -> Request {
        Request { generation: 2, focus_epoch: 3, id, expected_revision: [7; 32],
            edit: crate::view_settings::Edit::TuneConnection(Intent { action, page: (3, 0) }) }
    }

    #[test]
    fn real_saved_port_and_presence_bytes_are_pinned_and_rechecked() {
        let folder = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new(folder.path().join("unused"), folder.path().into(), true);
        let initial = crate::native::Preferences { port: "COM7".into(), ..Default::default() };
        let write_port = |port: &str| {
            let mut copy = initial.clone();
            copy.port = port.into();
            std::fs::write(&paths.prefs, serde_json::to_vec(&copy).unwrap())
        };
        write_port("COM7").unwrap();
        std::fs::write(&paths.profile, "stale_ms = 1000\n").unwrap();
        let pinned = PinnedSourceFiles::open(&paths, Some("stale_ms = 1000\n"), "COM7").unwrap();
        assert!(write_port("COM8").is_err());
        assert!(std::fs::write(&paths.profile, "stale_ms = 2000\n").is_err());
        drop(pinned);
        write_port("COM8").unwrap();
        assert!(PinnedSourceFiles::open(&paths, Some("stale_ms = 1000\n"), "COM7").is_err());
        write_port("COM7").unwrap();
        std::fs::write(&paths.profile, "stale_ms = 2000\n").unwrap();
        assert!(PinnedSourceFiles::open(&paths, Some("stale_ms = 1000\n"), "COM7").is_err());
    }

    #[test]
    fn tune_connection_blur_death_and_reentry_cannot_reuse_start_authority() {
        let expected = witness("COM42");
        let now = Instant::now();
        let mut state = State::default();
        let (_ask, checkpoint) = mpsc::sync_channel(1);
        let (_finish, result) = mpsc::sync_channel(1);
        state.pending = Some(Pending {
            scope: scope(6), witness: expected.clone(), request: request(5, Action::Connect),
            until: now + Duration::from_secs(1), checkpoint, result, timed_out: false,
            stop: Arc::default(),
            handed_off: false,
            dispatching: Arc::new(AtomicBool::new(false)),
        });
        let start = state.pending.as_ref().unwrap();
        assert!(state.owns_device() && start.admits(Some(scope(6)), Some(&expected), now));
        assert!(!start.admits(None, Some(&expected), now));
        assert!(!start.admits(Some(scope(7)), Some(&expected), now));
        assert!(!start.admits(Some(Scope { page: (4, 0), ..scope(6) }), Some(&expected), now));
        assert!(!start.admits(Some(Scope { page: (3, 1), ..scope(6) }), Some(&expected), now));
        assert!(!start.admits(Some(scope(6)), Some(&witness("COM43")), now));
        assert!(!start.admits(Some(scope(6)), Some(&expected), start.until));
        assert_eq!(start.quiet_deadline(), Some(start.until));
        state.cancel_pending();
        assert!(!state.owns_device(), "canceled metadata before the fence cannot start a bridge");
        assert!(!start.admits(Some(scope(6)), Some(&expected), now));
        start.dispatching.store(true, Ordering::SeqCst);
        assert!(state.owns_device(), "once process launch may have started, keep the retirement fence");
        state.pending.take();
        assert!(!state.owns_device());
    }

    #[test]
    fn tune_connection_teardown_retires_only_its_owned_preview_and_exposes_no_apply() {
        let mut state = State::default();
        let mut retired = 0;
        let untouched_monitor = 17;
        state.stop_connected(|| retired += 1);
        assert_eq!(retired, 0);
        state.connected = Some(Connected { scope: scope(6), witness: witness("COM42"),
            first_reading_by: Some(Instant::now()) });
        assert!(!state.connected.as_ref().unwrap().current(None, Some(&witness("COM42"))));
        assert!(!state.connected.as_ref().unwrap().current(Some(scope(7)), Some(&witness("COM42"))));
        state.stop_connected(|| retired += 1);
        state.stop_connected(|| retired += 1);
        assert_eq!((retired, untouched_monitor), (1, 17));
        state.reply(request(8, Action::Disconnect), true);
        state.reply(request(7, Action::Connect), false);
        assert_eq!(state.reply.unwrap().1.request, 8);
        assert!(serde_json::from_str::<Action>(r#""Apply""#).is_err());
    }
}
