//! Pure resident-side model for reviewed Sleep & wake settings.
//! Unattached by default: there is no native operation, file mutation, renderer
//! command handler, defaults change, or new Holdout/Apply authority in this file.
//! The resident supplies facts from trusted owner state, not renderer messages.

#![allow(dead_code)]

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SavedStatus {
    #[default]
    OtherPolicy,
    NeedsCheckedBridge,
    NoSavedConfirmation,
    SavedForCheckedBridge,
}

pub(crate) fn saved_status(policy: &str, checked_explicit_port: Option<&str>,
    saved_confirmation: &str, current_confirmation: &str) -> SavedStatus {
    if policy != "sleep" { return SavedStatus::OtherPolicy; }
    let Some(port) = checked_explicit_port.filter(|port| !port.is_empty() && *port != "auto") else {
        return SavedStatus::NeedsCheckedBridge;
    };
    if port == saved_confirmation && saved_confirmation == current_confirmation {
        SavedStatus::SavedForCheckedBridge
    } else { SavedStatus::NoSavedConfirmation }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PrepareStatus { #[default] Unavailable, Ready, Checking, Confirm(u64), Saving, NotVerified, Unconfirmed }

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ReadScope {
    pub focus: crate::view_process::FocusProof,
    pub pane: (u64, u64),
    pub exit: u64,
    pub topology: u64,
    pub profile: [u8; 32],
    pub prefs: [u8; 32],
    pub witness: crate::view_tune_connection::Witness,
}

impl ReadScope {
    pub(crate) fn revisions(profile: &str, prefs: &crate::native::Preferences) -> ([u8; 32], [u8; 32]) {
        use sha2::{Digest, Sha256};
        (Sha256::digest(profile.as_bytes()).into(),
            Sha256::digest(serde_json::to_vec(prefs).expect("fixed local preferences serialize")).into())
    }

    pub(crate) fn matches_material(&self, profile: &str, prefs: &crate::native::Preferences) -> bool {
        (self.profile, self.prefs) == Self::revisions(profile, prefs)
    }
}

pub(crate) struct Observation { stamp: ReadScope, checked_at: Instant }

pub(crate) struct Prepare {
    pub(crate) until: Instant,
    result: std::sync::mpsc::Receiver<Option<Observation>>,
}

impl Prepare {
    pub(crate) fn start(
        stamp: ReadScope,
        source: crate::setup_health_peer::SavedTuneSource,
        prefs: crate::native::Preferences,
        paths: crate::native::Paths,
        expected_profile: String,
        allowed: crate::alerts::PreviewGuard,
        wake: eframe::egui::Context,
    ) -> Option<Self> {
        use crate::{native::LearnedDisplayRoute, setup_health_peer::CatalogWatch,
            view_group_manifest::Snapshot, view_topology::{bounded_capture, Proof},
            wizard::setup_usb_windows::Catalog};
        if !allowed() || source.port() != prefs.port || source.connection_witness() != stamp.witness
            || !stamp.matches_material(&expected_profile, &prefs) { return None; }
        let until = Instant::now() + Duration::from_secs(3);
        let (send, result) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new().name("presense-wake-prepare".into()).spawn(move || {
            let valid = || Instant::now() < until && allowed();
            let inspect = || -> Option<()> {
                if !valid() { return None; }
                let watch = CatalogWatch::open(until).ok()?;
                let capture = || bounded_capture(until.min(Instant::now() + Duration::from_millis(250)));
                let before = capture()?;
                let route = LearnedDisplayRoute::from_preferences(&prefs).ok()?;
                let (selected, groups) = match route {
                    LearnedDisplayRoute::Display(target) => (vec![target], None),
                    LearnedDisplayRoute::Groups(path) => {
                        let path = std::path::Path::new(&path);
                        if path.parent() != Some(paths.root.as_path()) { return None; }
                        let group = Snapshot::capture(path).ok()?;
                        (group.generated_ids().ok()?, Some(group))
                    }
                };
                if !valid() || !watch.current() { return None; }
                let seen = Catalog::capture().ok()?;
                source.grant(seen.selected(source.port())?)?;
                if !valid() || !watch.current() { return None; }
                let observed = Instant::now();
                let after = capture()?;
                if !after.covers_ids(&selected) { return None; }
                let proof = Proof::match_reads(before, after, observed)?;
                let _group = groups.as_ref().map(Snapshot::repin_for_commit).transpose().ok()?;
                let (_profile_file, _prefs_file) = pin_saved_route(&paths, &prefs, &expected_profile)?;
                (valid() && watch.current() && proof.recent(Instant::now())).then_some(())
            };
            let observed = inspect().map(|_| Observation { stamp, checked_at: Instant::now() });
            let _ = send.try_send(observed);
            wake.request_repaint();
        }).ok()?;
        Some(Self { until, result })
    }

    pub(crate) fn poll(&self) -> Option<Option<Observation>> {
        match self.result.try_recv() {
            Ok(result) => Some(result.filter(|_| Instant::now() < self.until)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
        }
    }
}

fn pin_saved_route(paths: &crate::native::Paths, prefs: &crate::native::Preferences,
    expected_profile: &str) -> Option<(crate::pinned_settings_file::PinnedLocalFile, crate::pinned_settings_file::PinnedLocalFile)> {
    use crate::pinned_settings_file::{LeafMode, PinnedLocalFile};
    let pin = |path: &std::path::Path| -> Option<PinnedLocalFile> {
        if path.parent() != Some(paths.root.as_path()) { return None; }
        let mut pin = PinnedLocalFile::open(&paths.root, path.file_name()?, LeafMode::ReadOnly).ok()?;
        pin.pin_leaf().ok()?;
        pin.verify_unchanged().ok()?;
        Some(pin)
    };
    let profile_file = pin(&paths.profile)?;
    let prefs_file = pin(&paths.prefs)?;
    let profile_bytes = profile_file.read().ok()??;
    let prefs_bytes = prefs_file.read().ok()??;
    if profile_bytes != expected_profile.as_bytes()
        || serde_json::from_slice::<crate::native::Preferences>(&prefs_bytes).ok()? != *prefs {
        return None;
    }
    profile_file.verify_unchanged().ok()?;
    prefs_file.verify_unchanged().ok()?;
    Some((profile_file, prefs_file))
}

// Wake continuity changes a single profile field, never preferences or policy.
// Keep every unrelated byte (including CRLF, comments, and key order) intact.
fn replacement(original: &str, port: &str) -> Option<String> {
    let number = port.strip_prefix("COM")?;
    if number.is_empty() || number.len() > 5 || !number.bytes().all(|b| b.is_ascii_digit())
        || number.parse::<u16>().ok()? == 0 || crate::profile_fields::value(original, "away_action") != "sleep" {
        return None;
    }
    let mut out = String::with_capacity(original.len() + 24);
    let mut seen = false;
    for line in original.split_inclusive('\n') {
        let key = line.split_once('=').map(|(key, _)| key.trim());
        if key != Some("wake_route_port") { out.push_str(line); continue; }
        if seen { return None; }
        seen = true;
        let (lhs, rhs) = line.split_once('=')?;
        let end = rhs.find(['#', '\r', '\n']).unwrap_or(rhs.len());
        let editable = &rhs[..end];
        let first = editable.len() - editable.trim_start().len();
        let last = editable.trim_end().len().max(first);
        out.push_str(lhs);
        out.push('=');
        out.push_str(&rhs[..first]);
        out.push_str(port);
        out.push_str(&rhs[last..]);
    }
    if !seen {
        let newline = if original.contains("\r\n") { "\r\n" } else { "\n" };
        if !out.is_empty() && !out.ends_with('\n') { out.push_str(newline); }
        out.push_str("wake_route_port=");
        out.push_str(port);
        out.push_str(newline);
    }
    crate::posture_holdout::protect_ordinary_save(Some(original), &out).ok()?;
    Some(out)
}

type DiskError = crate::view_tune_connection::apply::Error;

pub(crate) struct StagedContinuity {
    file: crate::view_tune_connection::apply::Prepared,
}

impl StagedContinuity {
    pub(crate) fn stage(paths: &crate::native::Paths, original: &str, prefs: &crate::native::Preferences,
        exact_port: &str) -> Result<Self, DiskError> {
        if prefs.port != exact_port {
            return Err("The checked saved bridge changed.".into());
        }
        let text = replacement(original, exact_port).ok_or("Sleep policy or its saved wake route is invalid.")?;
        let file = crate::view_tune_connection::apply::Prepared::stage(paths, Some(original), prefs, text)?;
        Ok(Self { file })
    }

    pub(crate) fn commit(self, permit: OwnerEdit, last_scope: impl Fn() -> bool) -> Result<String, DiskError> {
        if permit.choice() != Choice::ReviewContinuity {
            return Err("USB continuity was not explicitly confirmed.".into());
        }
        // Prepared checks exact no-follow profile and prefs before and after
        // the first permission check, holding both through the last one.
        // The caller retains native source/topology proof through both checks.
        self.file.commit(last_scope)
    }
}

#[derive(Default)]
pub(crate) struct WriteFence { granted: bool }

impl WriteFence {
    // A failed send cannot grant the worker authority. Once positively
    // delivered, a lost result is ambiguous and must fence the stale owner.
    pub(crate) fn settle_receipt(&mut self, receipt: std::sync::mpsc::SyncSender<bool>, allowed: bool) {
        if allowed && !self.granted {
            if receipt.try_send(true).is_ok() { self.granted = true; }
        } else {
            let _ = receipt.try_send(false);
        }
    }

    pub(crate) fn lost_result(&self) -> DiskError {
        if self.granted { DiskError::Unconfirmed }
        else { DiskError::Rejected("The wake save closed before owner approval.".into()) }
    }
}

struct ReadyGrant {
    decision: std::sync::mpsc::SyncSender<bool>,
    native_current: crate::alerts::PreviewGuard,
}

pub(crate) struct WriteTask {
    stamp: ReadScope,
    pub(crate) until: Instant,
    receipt: std::sync::mpsc::Receiver<ReadyGrant>,
    done: std::sync::mpsc::Receiver<Result<String, DiskError>>,
    fence: WriteFence,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl WriteTask {
    pub(crate) fn poll(&mut self, owner_current: impl FnOnce() -> bool) -> Option<Result<String, DiskError>> {
        use std::sync::mpsc::TryRecvError;
        if Instant::now() >= self.until { self.cancel(); }
        if let Ok(receipt) = self.receipt.try_recv() {
            use std::sync::atomic::Ordering;
            // Owner poll and cancel are serialized by the resident. Recheck
            // after the callback too: it can invalidate the checked scope.
            let allowed = !self.stop.load(Ordering::Acquire) && Instant::now() < self.until
                && owner_current() && (receipt.native_current)()
                && Instant::now() < self.until && !self.stop.load(Ordering::Acquire);
            self.fence.settle_receipt(receipt.decision, allowed);
            if !allowed { self.cancel(); }
        }
        match self.done.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Disconnected) => Some(Err(self.fence.lost_result())),
            Err(TryRecvError::Empty) => None,
        }
    }

    pub(crate) fn cancel(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
    }

    pub(crate) fn start(
        approval: ApprovedReceipt,
        source: crate::setup_health_peer::SavedTuneSource,
        prefs: crate::native::Preferences, paths: crate::native::Paths, original: String,
        still_current: crate::alerts::PreviewGuard, repaint: eframe::egui::Context,
    ) -> Result<Self, String> {
        use crate::{native::LearnedDisplayRoute, setup_health_peer::CatalogWatch,
            view_group_manifest::Snapshot, view_topology::{bounded_capture, Proof},
            wizard::setup_usb_windows::Catalog};
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc};
        unsafe extern "C" { fn ps_view_topology_epoch() -> u64; }
        if !approval.matches_input(&original, &prefs, &source.connection_witness()) || source.port() != prefs.port {
            return Err("The reviewed source or settings changed.".into());
        }
        let ApprovedReceipt { stamp, affirmative } = approval;
        let model = PreparedReceipt::model(&stamp, affirmative.0.ticket);
        let topology_epoch = stamp.topology;
        let topology_current = move || unsafe { ps_view_topology_epoch() } == topology_epoch;
        if !topology_current() || affirmative.0.choice != Choice::ReviewContinuity
            || !affirmative.0.admits(model, Instant::now()) || !still_current() {
            return Err("The confirmed USB route is no longer current.".into());
        }
        let until = (Instant::now() + Duration::from_secs(4)).min(affirmative.0.opened + OFFER_LIFETIME);
        let stop = Arc::new(AtomicBool::new(false));
        let canceled = stop.clone();
        let (ready, receipt) = mpsc::sync_channel(1);
        let (send, done) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("presense-confirm-wake-route".into()).spawn(move || {
            let live = || !canceled.load(Ordering::Acquire) && Instant::now() < until
                && topology_current() && still_current() && !canceled.load(Ordering::Acquire);
            let fail = || DiskError::Rejected("The USB or display route changed. No continuity setting was saved.".into());
            let complete = (|| {
                if !live() { return Err(fail()); }
                let watch = Arc::new(CatalogWatch::open(until).map_err(|_| fail())?);
                let catalog = Catalog::capture().map_err(|_| fail())?;
                let row = catalog.selected(source.port()).ok_or_else(fail)?;
                source.grant(row).ok_or_else(fail)?;
                if !live() || !watch.current() { return Err(fail()); }
                let capture = || bounded_capture(until.min(Instant::now() + Duration::from_millis(250))).ok_or_else(fail);
                let before = capture()?;
                let route = LearnedDisplayRoute::from_preferences(&prefs).map_err(DiskError::from)?;
                let replacement = replacement(&original, source.port()).ok_or_else(fail)?;
                let desktop = std::env::current_exe().map_err(|_| fail())?;
                let helper = crate::view_input::pinned_helper(&paths.agent, &desktop, option_env!("PRESSENSE_HELPER_SHA256"))?;
                let groups = match route {
                    LearnedDisplayRoute::Display(id) => {
                        helper.verify_unchanged()?;
                        let ids = crate::app::Desktop::native_tune_group_plan(helper.path().to_owned(), replacement,
                            prefs.clone(), until, &canceled)?;
                        if !before.covers_ids(&[id]) || !before.covers_ids(&ids) { return Err(fail()); }
                        None
                    }
                    LearnedDisplayRoute::Groups(path) => {
                        let path = std::path::Path::new(&path);
                        if path.parent() != Some(paths.root.as_path()) { return Err(fail()); }
                        let group = Snapshot::capture(path)?;
                        let selected = group.generated_ids()?;
                        if !before.covers_ids(&selected) { return Err(fail()); }
                        group.compiled_with(|copy| {
                            let mut checked = prefs.clone();
                            checked.groups = copy.to_str().ok_or("Invalid checked display route.")?.into();
                            helper.verify_unchanged()?;
                            let ids = crate::app::Desktop::native_tune_group_plan(helper.path().to_owned(), replacement,
                                checked, until, &canceled)?;
                            if !before.covers_ids(&ids) { return Err("The native plan does not cover these outputs.".into()); }
                            Ok(())
                        })?;
                        Some(group)
                    }
                };
                if !live() || !watch.current() { return Err(fail()); }
                let observed = Instant::now();
                let after = bounded_capture(until.min(observed + Duration::from_millis(100))).ok_or_else(fail)?;
                let topology = Proof::match_reads(before, after, observed).ok_or_else(fail)?;
                let held_group = groups.as_ref().map(Snapshot::repin_for_commit).transpose()?;
                let stage = StagedContinuity::stage(&paths, &original, &prefs, source.port())?;
                let gate = || live() && topology.recent(Instant::now()) && watch.current()
                    && held_group.as_ref().is_none_or(|pin| pin.verify_unchanged().is_ok())
                    && topology.recent(Instant::now()) && live() && watch.current();
                if !gate() { return Err(fail()); }
                let (ack, decision) = mpsc::sync_channel(1);
                let owner_watch = watch.clone();
                let guard = still_current.clone();
                let owner_stop = canceled.clone();
                let grant_by = until.min(observed + Duration::from_millis(100));
                ready.try_send(ReadyGrant { decision: ack, native_current: Arc::new(move ||
                    !owner_stop.load(Ordering::Acquire) && Instant::now() < grant_by
                    && topology_current() && guard() && owner_watch.current()) }).map_err(|_| fail())?;
                repaint.request_repaint();
                if decision.recv_timeout(until.min(observed + Duration::from_millis(100))
                    .saturating_duration_since(Instant::now())) != Ok(true) || !gate()
                { return Err(fail()); }
                let permit = affirmative.authorize_replace(model, FinalEvidence {
                    checked_current_native_coverage: true, pinned_current_profile_and_prefs: true,
                    exact_saved_usb_route_still_present: true,
                }, Instant::now()).ok_or_else(fail)?;
                let saved = stage.commit(permit, gate)?;
                // Detect a known intervening disk write before notifying the
                // owner. The owner separately checks its original baseline,
                // and cannot blindly rebase any newer local save.
                if crate::native::read(&paths.profile, 8192).ok().flatten().as_deref() != Some(saved.as_bytes()) {
                    return Err(DiskError::Unconfirmed);
                }
                Ok(saved)
            })();
            let _ = send.try_send(complete);
            repaint.request_repaint();
        }).map_err(|error| error.to_string())?;
        Ok(Self { stamp, until, receipt, done, stop, fence: WriteFence::default() })
    }
}

impl Drop for WriteTask { fn drop(&mut self) { self.cancel(); } }

/// Lives with the resident, not the renderer. Even a revoked writer stays
/// tracked until its completion is observed; callers must reconcile durable
/// success and fence uncertainty whether or not the originating view exists.
#[derive(Default)]
pub(crate) struct OwnerWriter {
    job: Option<WriteTask>,
    blocked: bool,
}

impl OwnerWriter {
    pub(crate) fn busy(&self) -> bool { self.job.is_some() }
    pub(crate) fn uncertain(&self) -> bool { self.blocked }
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.job.as_ref().map(|task| task.until).filter(|until| *until > Instant::now())
    }
    pub(crate) fn fence(&mut self) { self.blocked = true; }

    #[cfg(test)]
    pub(crate) fn reserve_fixture(&mut self, stamp: ReadScope) -> std::sync::mpsc::SyncSender<Result<String, DiskError>> {
        let (_ask, receipt) = std::sync::mpsc::sync_channel(1);
        let (complete, done) = std::sync::mpsc::sync_channel(1);
        let task = WriteTask { stamp, until: Instant::now() + Duration::from_secs(3), receipt, done,
            fence: WriteFence::default(), stop: std::sync::Arc::default() };
        assert!(self.adopt(task).is_ok());
        complete
    }

    pub(crate) fn adopt(&mut self, task: WriteTask) -> Result<(), WriteTask> {
        if self.busy() || self.blocked { return Err(task); }
        self.job = Some(task);
        Ok(())
    }

    pub(crate) fn revoke(&self) {
        if let Some(task) = &self.job { task.cancel(); }
    }

    pub(crate) fn poll(&mut self, current: Option<&ReadScope>, owner_allows: impl FnOnce() -> bool)
        -> Option<(ReadScope, Result<String, DiskError>)> {
        let task = self.job.as_mut()?;
        let matches = current == Some(&task.stamp);
        if !matches { task.cancel(); }
        let settled = task.poll(|| matches && owner_allows())?;
        let stamp = task.stamp.clone();
        self.job.take();
        self.blocked |= matches!(settled, Err(DiskError::Unconfirmed));
        Some((stamp, settled))
    }
}

/// Consumed by the writer; callers cannot substitute a parallel stamp/model.
pub(crate) struct ApprovedReceipt { stamp: ReadScope, affirmative: Confirmed }

impl ApprovedReceipt {
    fn matches_input(&self, original: &str, prefs: &crate::native::Preferences,
        witness: &crate::view_tune_connection::Witness) -> bool {
        self.stamp.matches_material(original, prefs) && &self.stamp.witness == witness
    }
}

pub(crate) struct PreparedReceipt {
    stamp: ReadScope,
    ticket: u64,
    offer: Offer,
    until: Instant,
}

impl PreparedReceipt {
    pub(crate) fn new(observation: Observation, ticket: u64, now: Instant) -> Option<Self> {
        // A sealed result from the native worker is a prerequisite for the
        // separate affirmative action; no renderer data constructs it.
        let Observation { stamp, checked_at } = observation;
        if now.checked_duration_since(checked_at)? >= OFFER_LIFETIME { return None; }
        let model = Self::model(&stamp, ticket);
        let offer = Offer::open(ticket, Choice::ReviewContinuity, model, checked_at)?;
        Some(Self { stamp, ticket, offer, until: checked_at + OFFER_LIFETIME })
    }

    fn model(stamp: &ReadScope, ticket: u64) -> Current {
        let (generation, foreground) = stamp.focus.scope();
        Current {
            scope: Scope { generation, foreground, exit: stamp.exit, profile: stamp.profile, prefs: stamp.prefs,
                topology: stamp.topology, saved_bridge_generation: Some(ticket) },
            foreground: true,
            quiescent: true,
            policy: Policy::Sleep,
            continuity: SavedContinuity::NotConfirmedForBridge,
            covered_outputs: true,
            checked_explicit_saved_bridge: true,
        }
    }

    pub(crate) fn ticket(&self, current: &ReadScope, now: Instant) -> Option<u64> {
        (&self.stamp == current && now < self.until).then_some(self.ticket)
    }

    pub(crate) fn deadline(&self) -> Instant { self.until }

    pub(crate) fn affirm(self, ticket: u64, current: &ReadScope, personal_check: bool, now: Instant)
        -> Option<ApprovedReceipt> {
        if !personal_check || self.ticket(current, now) != Some(ticket) { return None; }
        let model = Self::model(current, self.ticket);
        let yes = self.offer.confirm(ticket, Affirmation::PersonallyCheckedUsbWhileDisplaySlept, model, now)?;
        Some(ApprovedReceipt { stamp: self.stamp, affirmative: yes })
    }
}

const OFFER_LIFETIME: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Policy { Sleep, Other }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SavedContinuity { NotConfirmedForBridge, ConfirmedForBridge }

/// Read-only facts. Assembling this value cannot persist either setting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct View {
    pub(crate) policy: Policy,
    pub(crate) saved_continuity: SavedContinuity,
    pub(crate) can_select_sleep: bool,
    pub(crate) can_offer_continuity_review: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Scope {
    pub(crate) generation: u64,
    pub(crate) foreground: u64,
    pub(crate) exit: u64,
    pub(crate) profile: [u8; 32],
    pub(crate) prefs: [u8; 32],
    pub(crate) topology: u64,
    // Opaque owner generation of the saved physical Setup witness. No COM
    // alias, USB identifier, connector path or arbitrary preference value.
    pub(crate) saved_bridge_generation: Option<u64>,
}

impl Scope {
    fn valid(self) -> bool {
        self.generation != 0 && self.foreground != 0 && self.topology != 0
            && self.saved_bridge_generation != Some(0)
    }
}

/// Supply from the resident's exact saved profile/prefs and current view. A
/// fresh catalog Row and coverage must still be verified before replacing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Current {
    pub(crate) scope: Scope,
    pub(crate) foreground: bool,
    pub(crate) quiescent: bool,
    pub(crate) policy: Policy,
    pub(crate) continuity: SavedContinuity,
    pub(crate) covered_outputs: bool,
    pub(crate) checked_explicit_saved_bridge: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Choice { SelectSleep, ReviewContinuity }

impl Current {
    fn permits(self, choice: Choice) -> bool {
        if !self.scope.valid() || !self.foreground || !self.quiescent || !self.covered_outputs {
            return false;
        }
        match choice {
            Choice::SelectSleep => self.policy != Policy::Sleep,
            Choice::ReviewContinuity => self.policy == Policy::Sleep
                && self.continuity == SavedContinuity::NotConfirmedForBridge
                && self.checked_explicit_saved_bridge && self.scope.saved_bridge_generation.is_some(),
        }
    }

    pub(crate) fn view(self) -> View {
        View {
            policy: self.policy, saved_continuity: self.continuity,
            can_select_sleep: self.permits(Choice::SelectSleep),
            can_offer_continuity_review: self.permits(Choice::ReviewContinuity),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Affirmation {
    ChooseSleep,
    // Never inferred from a present bridge, prior Setup Health, wake from
    // ordinary input, or a display state change. Must be explicit in UI.
    PersonallyCheckedUsbWhileDisplaySlept,
}

pub(crate) struct Offer { ticket: u64, choice: Choice, initial: Current, opened: Instant }

// Not serializable or constructible by a renderer. Bound to one consumed offer.
pub(crate) struct Confirmed(Offer);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct OwnerEdit(Choice);

impl OwnerEdit {
    /// Opaque permit: the actual editor cannot manufacture an authorization by
    /// directly constructing a policy/continuity variant after showing it.
    pub(crate) fn choice(&self) -> Choice { self.0 }
}

impl Offer {
    pub(crate) fn open(ticket: u64, choice: Choice, current: Current, now: Instant) -> Option<Self> {
        (ticket != 0 && current.permits(choice)).then_some(Self { ticket, choice, initial: current, opened: now })
    }

    fn admits(&self, current: Current, now: Instant) -> bool {
        current == self.initial && current.permits(self.choice)
            && now.checked_duration_since(self.opened).is_some_and(|age| age < OFFER_LIFETIME)
    }

    /// Explicit affirmative click after the user sees the action; consumes
    /// this exact ticket even on denial. Displaying the View never issues it.
    pub(crate) fn confirm(self, ticket: u64, affirmative: Affirmation, current: Current, now: Instant) -> Option<Confirmed> {
        let explicit = matches!((self.choice, affirmative),
            (Choice::SelectSleep, Affirmation::ChooseSleep)
            | (Choice::ReviewContinuity, Affirmation::PersonallyCheckedUsbWhileDisplaySlept));
        (self.ticket == ticket && explicit && self.admits(current, now)).then_some(Confirmed(self))
    }
}

/// Trusted final verification from owner-side worker, not a serialized input.
/// The actual save must retain the group/profile/prefs pins and owner lock,
/// recheck identities and authorization before their final replacement.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FinalEvidence {
    pub(crate) checked_current_native_coverage: bool,
    pub(crate) pinned_current_profile_and_prefs: bool,
    // True only if the scope's saved witness equals a fresh immutable Row,
    // class watcher held through CAS. Required for continuity, not policy alone.
    pub(crate) exact_saved_usb_route_still_present: bool,
}

impl Confirmed {
    /// Returns only the field family permitted. Does not set a saved bit,
    /// initiate sleep, clear another route, or grant Holdout/Apply.
    pub(crate) fn authorize_replace(self, current: Current, evidence: FinalEvidence, now: Instant) -> Option<OwnerEdit> {
        if !self.0.admits(current, now) || !evidence.checked_current_native_coverage
            || !evidence.pinned_current_profile_and_prefs { return None; }
        match self.0.choice {
            Choice::SelectSleep => Some(OwnerEdit(Choice::SelectSleep)),
            Choice::ReviewContinuity if evidence.exact_saved_usb_route_still_present =>
                Some(OwnerEdit(Choice::ReviewContinuity)),
            Choice::ReviewContinuity => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Current {
        Current {
            scope: Scope { generation: 3, foreground: 4, exit: 0, profile: [7; 32], prefs: [8; 32],
                topology: 5, saved_bridge_generation: Some(6) },
            foreground: true, quiescent: true, covered_outputs: true, checked_explicit_saved_bridge: true,
            policy: Policy::Other, continuity: SavedContinuity::NotConfirmedForBridge,
        }
    }

    #[test]
    fn saved_status_cannot_infer_confirmation_from_auto_or_an_old_port() {
        assert_eq!(saved_status("os_idle", Some("COM8"), "COM8", "COM8"), SavedStatus::OtherPolicy);
        assert_eq!(saved_status("sleep", None, "COM8", "COM8"), SavedStatus::NeedsCheckedBridge);
        assert_eq!(saved_status("sleep", Some("auto"), "auto", "auto"), SavedStatus::NeedsCheckedBridge);
        assert_eq!(saved_status("sleep", Some("COM9"), "COM8", "COM8"), SavedStatus::NoSavedConfirmation);
        assert_eq!(saved_status("sleep", Some("COM8"), "COM8", ""), SavedStatus::NoSavedConfirmation);
        assert_eq!(saved_status("sleep", Some("COM8"), "COM8", "COM8"), SavedStatus::SavedForCheckedBridge);
    }

    #[test]
    fn prepare_scope_changes_on_same_port_usb_replacement() {
        use crate::{validation::Source, view_tune_connection::Witness, wizard::setup_usb_windows::Row};
        let witness = |serial| Witness {
            source: Source { port: "COM7".into(), verified: Some(("esp32s3".into(), "0.2.0-alpha.18".into())) },
            device: Row::fixture_identity("COM7", serial),
        };
        let previous = ReadScope { focus: crate::view_process::FocusProof::fixture((1, 2), 3), pane: (4, 1),
            exit: 1, topology: 4, profile: [5; 32], prefs: [6; 32], witness: witness("SERIAL-ONE") };
        let mut replacement = previous.clone();
        replacement.witness = witness("SERIAL-TWO");
        assert!(previous != replacement);
    }

    #[test]
    fn prepare_pins_both_saved_files_and_refuses_changed_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new(dir.path().join("unused.exe"), dir.path().into(), true);
        let prefs = crate::native::Preferences::default();
        std::fs::write(&paths.profile, b"away_action=sleep\r\n").unwrap();
        std::fs::write(&paths.prefs, serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert!(pin_saved_route(&paths, &prefs, "away_action=os_idle\r\n").is_none());
        {
            let pins = pin_saved_route(&paths, &prefs, "away_action=sleep\r\n").unwrap();
            assert!(std::fs::rename(&paths.prefs, paths.root.join("swapped.json")).is_err());
            drop(pins);
        }
        let mut changed = prefs.clone();
        changed.port = "COM7".into();
        std::fs::write(&paths.prefs, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert!(pin_saved_route(&paths, &prefs, "away_action=sleep\r\n").is_none());
    }

    #[test]
    fn real_profile_stage_refuses_late_revocation_and_preserves_unrelated_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new(dir.path().join("unused.exe"), dir.path().into(), true);
        let mut prefs = crate::native::Preferences::default();
        prefs.port = "COM8".into();
        let original = "# preserve order\r\naway_action=sleep\r\nabsence_ms=8000\r\n";
        let target = format!("{original}wake_route_port=COM8\r\n");
        let preference_bytes = serde_json::to_vec(&prefs).unwrap();
        std::fs::write(&paths.profile, original).unwrap();
        std::fs::write(&paths.prefs, &preference_bytes).unwrap();
        let current = Current { policy: Policy::Sleep, ..state() };
        let permit = || {
            let now = Instant::now();
            Offer::open(9, Choice::ReviewContinuity, current, now).unwrap()
                .confirm(9, Affirmation::PersonallyCheckedUsbWhileDisplaySlept, current, now).unwrap()
                .authorize_replace(current, PROVED, now).unwrap()
        };
        assert!(StagedContinuity::stage(&paths, original, &prefs, "COM9").is_err());
        let stage = StagedContinuity::stage(&paths, original, &prefs, "COM8").unwrap();
        assert!(std::fs::rename(&paths.profile, paths.root.join("substitute")).is_err());
        let checks = std::cell::Cell::new(0);
        let got = stage.commit(permit(), || { checks.set(checks.get() + 1); checks.get() == 1 });
        assert!(matches!(got, Err(DiskError::Rejected(_))));
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), original);
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), preference_bytes);
        let stage = StagedContinuity::stage(&paths, original, &prefs, "COM8").unwrap();
        assert_eq!(stage.commit(permit(), || true), Ok(target.clone()));
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), target);
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), preference_bytes);
    }

    #[test]
    fn wake_replacement_is_fixed_field_only_and_rejects_duplicates_or_other_policy() {
        assert!(replacement("away_action=os_idle\n", "COM8").is_none());
        assert!(replacement("away_action=sleep\n", "COM8\naway_action=os_idle").is_none());
        assert!(replacement("away_action=sleep\nwake_route_port=COM1\nwake_route_port=COM2", "COM8").is_none());
        assert_eq!(replacement("away_action=sleep\nwake_route_port=COM1\n# keep\n", "COM8").as_deref(),
            Some("away_action=sleep\nwake_route_port=COM8\n# keep\n"));
        assert_eq!(replacement("away_action=sleep\r\n  wake_route_port = COM1  # keep comment\r\n", "COM8").as_deref(),
            Some("away_action=sleep\r\n  wake_route_port = COM8  # keep comment\r\n"));
    }

    #[test]
    fn prepared_receipt_requires_personal_affirmation_and_exact_current_review() {
        use crate::{validation::Source, view_tune_connection::Witness, wizard::setup_usb_windows::Row};
        let witness = Witness { source: Source { port: "COM7".into(), verified: None },
            device: Row::fixture_identity("COM7", "SYNTHETIC-SERIAL") };
        let stamp = ReadScope { focus: crate::view_process::FocusProof::fixture((1, 2), 3), pane: (4, 1),
            exit: 1, topology: 4, profile: [5; 32], prefs: [6; 32], witness };
        let now = Instant::now();
        let offer = || PreparedReceipt::new(Observation { stamp: stamp.clone(), checked_at: now }, 7, now).unwrap();
        assert!(offer().affirm(7, &stamp, false, now).is_none());
        assert!(offer().affirm(8, &stamp, true, now).is_none());
        assert!(offer().affirm(7, &stamp, true, now + OFFER_LIFETIME).is_none());
        let mut newer = stamp.clone();
        newer.exit += 1;
        assert!(offer().affirm(7, &newer, true, now).is_none());
        let mut reentered = stamp.clone();
        reentered.pane.0 += 2; // same native focus, leave and reenter
        assert!(offer().affirm(7, &reentered, true, now).is_none());
        assert!(offer().affirm(7, &stamp, true, now).is_some());
    }

    #[test]
    fn owner_fences_lost_worker_result_only_after_receipt_delivery() {
        let mut fence = WriteFence::default();
        let (send, dropped) = std::sync::mpsc::sync_channel(1);
        drop(dropped);
        fence.settle_receipt(send, true);
        assert!(matches!(fence.lost_result(), DiskError::Rejected(_)));
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        fence.settle_receipt(send, true);
        assert_eq!(receive.try_recv(), Ok(true));
        assert_eq!(fence.lost_result(), DiskError::Unconfirmed);
        let (send, replay) = std::sync::mpsc::sync_channel(1);
        fence.settle_receipt(send, true);
        assert_eq!(replay.try_recv(), Ok(false));
    }

    #[test]
    fn owner_writer_retains_granted_job_on_close_and_flags_lost_committed_result() {
        use crate::{validation::Source, view_tune_connection::Witness, wizard::setup_usb_windows::Row};
        let stamp = ReadScope { focus: crate::view_process::FocusProof::fixture((1, 2), 3), pane: (4, 1), exit: 1,
            topology: 4, profile: [5; 32], prefs: [6; 32],
            witness: Witness { source: Source::default(), device: Row::fixture_identity("COM7", "FAKE-DEVICE") } };
        let (ask, receipt) = std::sync::mpsc::sync_channel(1);
        let (finish, done) = std::sync::mpsc::sync_channel(1);
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let task = WriteTask { stamp: stamp.clone(), until: Instant::now() + Duration::from_secs(3), receipt, done,
            fence: WriteFence::default(), stop: stop.clone() };
        let mut owner = OwnerWriter::default();
        assert!(owner.adopt(task).is_ok());
        let (ack, response) = std::sync::mpsc::sync_channel(1);
        assert!(ask.try_send(ReadyGrant { decision: ack, native_current: std::sync::Arc::new(|| true) }).is_ok());
        assert!(owner.poll(Some(&stamp), || true).is_none());
        assert_eq!(response.try_recv(), Ok(true));
        assert!(owner.poll(None, || true).is_none());
        assert!(owner.busy() && stop.load(std::sync::atomic::Ordering::Acquire));
        drop(finish);
        assert_eq!(owner.poll(None, || true).map(|(_, result)| result), Some(Err(DiskError::Unconfirmed)));
        assert!(!owner.busy() && owner.uncertain());
    }

    #[test]
    fn approved_receipt_rejects_substituted_profile_prefs_and_same_port_witness() {
        use crate::{validation::Source, view_tune_connection::Witness, wizard::setup_usb_windows::Row};
        let original = "away_action=sleep\n";
        let prefs = crate::native::Preferences { port: "COM7".into(), ..Default::default() };
        let (profile, prefs_revision) = ReadScope::revisions(original, &prefs);
        let witness = |serial| Witness {
            source: Source { port: prefs.port.clone(), verified: Some(("esp32s3".into(), "0.2.0-alpha.18".into())) },
            device: Row::fixture_identity("COM7", serial),
        };
        let current = ReadScope { focus: crate::view_process::FocusProof::fixture((1, 2), 3), pane: (4, 1),
            exit: 1, topology: 4, profile, prefs: prefs_revision, witness: witness("APPROVED") };
        let now = Instant::now();
        let approved = PreparedReceipt::new(Observation { stamp: current.clone(), checked_at: now }, 1, now)
            .unwrap().affirm(1, &current, true, now).unwrap();
        assert!(approved.matches_input(original, &prefs, &current.witness));
        assert!(!approved.matches_input("away_action=sleep\nabsence_ms=2500\n", &prefs, &current.witness));
        let mut newer = prefs.clone();
        newer.paused = !newer.paused;
        assert!(!approved.matches_input(original, &newer, &current.witness));
        assert!(!approved.matches_input(original, &prefs, &witness("REPLACED")));
    }

    #[test]
    fn canceled_writer_denies_an_already_queued_or_concurrently_revoked_receipt() {
        use crate::{validation::Source, view_tune_connection::Witness, wizard::setup_usb_windows::Row};
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc};
        for (cancel_before_poll, valid_native) in [(false, true), (true, true), (false, false)] {
            let (ask, receipt) = mpsc::sync_channel(1);
            let (_finish, done) = mpsc::sync_channel(1);
            let stop = Arc::new(AtomicBool::new(false));
            let stamp = ReadScope { focus: crate::view_process::FocusProof::fixture((1, 2), 3), pane: (4, 1),
                exit: 1, topology: 4, profile: [5; 32], prefs: [6; 32], witness: Witness {
                    source: Source::default(), device: Row::fixture_identity("COM7", "SYNTHETIC"),
                } };
            let mut task = WriteTask { stamp, until: Instant::now() + Duration::from_secs(3), receipt, done,
                fence: WriteFence::default(), stop: stop.clone() };
            let (receipt, decision) = mpsc::sync_channel(1);
            assert!(ask.try_send(ReadyGrant { decision: receipt, native_current: Arc::new(move || valid_native) }).is_ok());
            if cancel_before_poll { task.cancel(); }
            assert!(task.poll(|| {
                assert!(!cancel_before_poll, "a previously canceled task must not request owner approval");
                if valid_native { stop.store(true, Ordering::Release); }
                true
            }).is_none());
            assert_eq!(decision.try_recv(), Ok(false));
            assert!(matches!(task.fence.lost_result(), DiskError::Rejected(_)));
        }
    }

    const PROVED: FinalEvidence = FinalEvidence { checked_current_native_coverage: true,
        pinned_current_profile_and_prefs: true, exact_saved_usb_route_still_present: true };

    #[test]
    fn projection_and_policy_selection_do_not_affirm_continuity() {
        let now = Instant::now();
        let baseline = state();
        assert_eq!(baseline.view().saved_continuity, SavedContinuity::NotConfirmedForBridge);
        assert!(baseline.view().can_select_sleep && !baseline.view().can_offer_continuity_review);
        assert!(Offer::open(7, Choice::ReviewContinuity, baseline, now).is_none());
        assert!(Offer::open(7, Choice::SelectSleep, baseline, now).unwrap()
            .confirm(7, Affirmation::PersonallyCheckedUsbWhileDisplaySlept, baseline, now).is_none());
        let pending = Offer::open(7, Choice::SelectSleep, baseline, now).unwrap()
            .confirm(7, Affirmation::ChooseSleep, baseline, now).unwrap();
        assert_eq!(pending.authorize_replace(baseline, FinalEvidence {
            exact_saved_usb_route_still_present: false, ..PROVED
        }, now), Some(OwnerEdit(Choice::SelectSleep)));
        assert_eq!(baseline.view().saved_continuity, SavedContinuity::NotConfirmedForBridge);
    }

    #[test]
    fn affirmative_continuity_needs_exact_witness_and_stable_foreground_at_commit() {
        let now = Instant::now();
        let baseline = Current { policy: Policy::Sleep, ..state() };
        assert!(baseline.view().can_offer_continuity_review);
        let confirmed = || Offer::open(8, Choice::ReviewContinuity, baseline, now).unwrap()
            .confirm(8, Affirmation::PersonallyCheckedUsbWhileDisplaySlept, baseline, now).unwrap();
        assert_eq!(confirmed().authorize_replace(baseline, PROVED, now),
            Some(OwnerEdit(Choice::ReviewContinuity)));
        for stale in [Current { foreground: false, ..baseline }, Current { quiescent: false, ..baseline },
            Current { covered_outputs: false, ..baseline },
            Current { scope: Scope { generation: 9, ..baseline.scope }, ..baseline },
            Current { scope: Scope { foreground: 9, ..baseline.scope }, ..baseline },
            Current { scope: Scope { exit: 1, ..baseline.scope }, ..baseline },
            Current { scope: Scope { saved_bridge_generation: Some(9), ..baseline.scope }, ..baseline },
            Current { scope: Scope { profile: [1; 32], ..baseline.scope }, ..baseline },
            Current { scope: Scope { prefs: [1; 32], ..baseline.scope }, ..baseline },
            Current { scope: Scope { topology: 9, ..baseline.scope }, ..baseline }] {
            assert!(confirmed().authorize_replace(stale, PROVED, now).is_none());
        }
        for missing in [FinalEvidence { exact_saved_usb_route_still_present: false, ..PROVED },
            FinalEvidence { checked_current_native_coverage: false, ..PROVED },
            FinalEvidence { pinned_current_profile_and_prefs: false, ..PROVED }] {
            assert!(confirmed().authorize_replace(baseline, missing, now).is_none());
        }
    }

    #[test]
    fn stale_wrong_ticket_and_missing_bridge_never_affirm() {
        let now = Instant::now();
        let baseline = Current { policy: Policy::Sleep, ..state() };
        let open = || Offer::open(4, Choice::ReviewContinuity, baseline, now).unwrap();
        let affirmative = Affirmation::PersonallyCheckedUsbWhileDisplaySlept;
        assert!(Offer::open(0, Choice::ReviewContinuity, baseline, now).is_none());
        assert!(Offer::open(4, Choice::ReviewContinuity,
            Current { checked_explicit_saved_bridge: false, ..baseline }, now).is_none());
        assert!(open().confirm(5, affirmative, baseline, now).is_none());
        assert!(open().confirm(4, affirmative, baseline, now + OFFER_LIFETIME).is_none());
        let pending = open().confirm(4, affirmative, baseline, now).unwrap();
        assert!(pending.authorize_replace(baseline, PROVED, now + OFFER_LIFETIME).is_none());
    }
}

#[path = "view_sleep_policy.rs"]
pub(crate) mod sleep_policy;
