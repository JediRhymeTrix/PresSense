//! Stopped-only, consent-bound policy stage and typed presentation.
//! Selecting Sleep does not attest USB, grant Holdout, or start monitoring.

use super::{Affirmation, Choice, Confirmed, Current, FinalEvidence, Offer, Policy};
use crate::native::{Paths, Preferences};
use crate::view_tune_connection::apply::{Error, Prepared};
use sha2::{Digest, Sha256};
use crate::{pinned_settings_file::PinnedLocalFile, view_group_manifest::Snapshot};
use std::{path::Path, sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant}};

const MAX_PROFILE: usize = 8192;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status { #[default] Unavailable, Available, Confirm(u64), Saving, Saved, Rejected, Unconfirmed }

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Prepare { pub pane: u64 }

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Confirm { pub pane: u64, pub ticket: u64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Scope {
    native: Current,
    pane: u64,
    owner_view: Option<(crate::view_process::FocusProof, u64)>,
}

impl Scope {
    /// The owner supplies current native focus, close/exit and display epochs.
    /// No bridge witness, port, or physical continuity is needed here.
    pub(crate) fn new(native: Current, pane: u64) -> Option<Self> {
        (pane != 0 && native.policy == Policy::Other
            && native.continuity == super::SavedContinuity::NotConfirmedForBridge)
            .then_some(Self { native, pane, owner_view: None })
    }

    pub(crate) fn from_owner(focus: crate::view_process::FocusProof, pane: (u64, u64), exit: u64,
        topology: u64, profile: &str, prefs: &Preferences) -> Option<Self> {
        let (generation, foreground) = focus.scope();
        let (profile_hash, prefs_hash) = super::ReadScope::revisions(profile, prefs);
        let native = Current {
            scope: super::Scope { generation, foreground, exit, topology, profile: profile_hash, prefs: prefs_hash,
                saved_bridge_generation: None },
            foreground: true, quiescent: true, policy: Policy::Other,
            continuity: super::SavedContinuity::NotConfirmedForBridge, covered_outputs: true,
            checked_explicit_saved_bridge: false,
        };
        let mut stamp = Self::new(native, pane.0)?;
        stamp.owner_view = Some((focus, pane.1));
        Some(stamp)
    }

    pub(crate) fn admits_wire(self, request: crate::view_settings::Request) -> bool {
        use crate::view_settings::Edit;
        let Some((focus, _)) = self.owner_view else { return false; };
        if focus.scope() != (request.generation, request.focus_epoch) || self.native.scope.profile != request.expected_revision {
            return false;
        }
        match request.edit {
            Edit::PrepareSleep(intent) => intent.pane == self.pane,
            Edit::ConfirmSleep(intent) => intent.pane == self.pane && intent.ticket != 0,
            _ => false,
        }
    }

    pub(crate) fn supports_source(self, profile: &str, prefs: &Preferences) -> bool {
        self.matches_saved(profile, prefs) && prefs.overlay.is_empty() != prefs.groups.is_empty()
            && replacement(profile).is_some()
    }

    fn matches_saved(self, profile: &str, prefs: &Preferences) -> bool {
        let profile_hash: [u8; 32] = Sha256::digest(profile.as_bytes()).into();
        let prefs_hash: [u8; 32] = Sha256::digest(
            serde_json::to_vec(prefs).expect("fixed settings serialize")).into();
        self.native.scope.profile == profile_hash && self.native.scope.prefs == prefs_hash
    }
}

pub(crate) struct Proposal { stamp: Scope, offer: Offer, ticket: u64, until: Instant }
pub(crate) struct Reviewed {
    stamp: Scope,
    approval: Confirmed,
    until: Instant,
    #[cfg(test)]
    fixture_owner_roundtrip: bool,
}

impl Proposal {
    pub(crate) fn open(ticket: u64, stamp: Scope, profile: &str, prefs: &Preferences,
        now: Instant) -> Option<Self> {
        if !stamp.matches_saved(profile, prefs) || replacement(profile).is_none() { return None; }
        let offer = Offer::open(ticket, Choice::SelectSleep, stamp.native, now)?;
        Some(Self { stamp, offer, ticket, until: now + Duration::from_secs(15) })
    }

    pub(crate) fn deadline(&self) -> Instant { self.until }
    pub(crate) fn ticket(&self, current: Scope, now: Instant) -> Option<u64> {
        self.current(current, now).then_some(self.ticket)
    }

    pub(crate) fn current(&self, current: Scope, now: Instant) -> bool {
        self.stamp == current && now < self.until
    }

    pub(crate) fn confirm(self, ticket: u64, current: Scope, now: Instant) -> Option<Reviewed> {
        if self.stamp != current || now >= self.until { return None; }
        let approval = self.offer.confirm(ticket, Affirmation::ChooseSleep, current.native, now)?;
        Some(Reviewed {
            stamp: self.stamp, approval, until: self.until,
            #[cfg(test)]
            fixture_owner_roundtrip: false,
        })
    }
}

/// Deliberately limited to a saved, plain OS-idle assignment. Refuse a
/// dormant historical Wake route or a managed model rather than implicitly
/// reactivating or invalidating its previously saved authority.
fn replacement(original: &str) -> Option<String> {
    if original.len() > MAX_PROFILE || crate::posture_holdout::has_saved_fields(original) { return None; }
    let mut out = String::with_capacity(original.len());
    let mut found = false;
    let mut blank_wake_seen = false;
    for line in original.split_inclusive('\n') {
        let uncommented = line.split_once('#').map_or(line, |(before, _)| before);
        let Some((key, value)) = uncommented.split_once('=') else {
            out.push_str(line);
            continue;
        };
        match key.trim() {
            "wake_route_port" => {
                if blank_wake_seen || !value.trim().is_empty() { return None; }
                blank_wake_seen = true;
                out.push_str(line);
            }
            "away_action" => {
                if found || value.trim() != "os_idle" { return None; }
                found = true;
                let start = key.len() + 1 + (value.len() - value.trim_start().len());
                out.push_str(&line[..start]);
                out.push_str("sleep");
                out.push_str(&line[start + "os_idle".len()..]);
            }
            _ => out.push_str(line),
        }
    }
    if !found { return None; }
    crate::posture_holdout::protect_ordinary_save(Some(original), &out).ok()?;
    Some(out)
}

/// Stage accepts a single owner-selected explicit output or the exact
/// content-addressed, global-only group generated in this profile directory.
/// The validator receives only the immutable helper-facing copy, never
/// arbitrary profile dependencies or an input path from the renderer.
pub(crate) struct Staged {
    review: Reviewed,
    file: Prepared,
    coverage: crate::view_topology::Proof,
    pinned_group: Option<PinnedLocalFile>,
}

type Topology = crate::view_topology::DisplayPaths;

impl Reviewed {
    pub(crate) fn stage(self, paths: &Paths, original: &str, prefs: &Preferences,
        mut capture: impl FnMut() -> Option<Topology>,
        validate: impl FnOnce(&str, Option<&Path>) -> Result<Vec<String>, String>) -> Result<Staged, Error> {
        if Instant::now() >= self.until || !self.stamp.matches_saved(original, prefs)
            || prefs.overlay.is_empty() == prefs.groups.is_empty() {
            return Err("Choose the active displays in Settings before selecting Sleep & wake.".into());
        }
        let text = replacement(original).ok_or("The saved policy is not eligible for this change.")?;
        let group = if !prefs.groups.is_empty() {
            let path = Path::new(&prefs.groups);
            if path.parent() != Some(paths.root.as_path()) { return Err("Use the owner-generated display group.".into()); }
            Some(Snapshot::capture(path)?)
        } else { None };
        let selected = match &group {
            Some(group) => group.generated_ids()?,
            None => vec![prefs.overlay.clone()],
        };
        let before = capture().ok_or("Cannot verify the active display.")?;
        if !before.covers_ids(&selected) { return Err("Saved targets do not match every active display.".into()); }
        let checked = if let Some(group) = &group {
            group.compiled_with(|copy| validate(&text, Some(copy)))?
        } else {
            validate(&text, None)?
        };
        if !before.covers_ids(&checked) { return Err("The canonical plans and saved display route differ.".into()); }
        let observed = Instant::now();
        let after = capture().ok_or("Cannot verify the active display.")?;
        if !after.covers_ids(&selected) || !after.covers_ids(&checked) {
            return Err("The saved displays do not match the active topology.".into());
        }
        let coverage = crate::view_topology::Proof::match_reads(before, after, observed)
            .ok_or("The current display route changed.")?;
        // Only the synthetic asynchronous roundtrip models a stable display
        // observation. Other tests and all shipped requests retain its real age.
        #[cfg(test)]
        let coverage = if self.fixture_owner_roundtrip {
            crate::view_topology::Proof::fixture_age(Duration::ZERO)
        } else { coverage };
        if !coverage.recent(Instant::now()) || Instant::now() >= self.until {
            return Err("The display check expired.".into());
        }
        let pinned_group = group.as_ref().map(Snapshot::repin_for_commit).transpose()?;
        let file = Prepared::stage(paths, Some(original), prefs, text)?;
        Ok(Staged { review: self, file, coverage, pinned_group })
    }
}

impl Staged {
    fn coverage_deadline(&self) -> Instant {
        // Synthetic topology is stable for this one fixture; the normal worker
        // cutoff and the fixture's four-second completion bound still apply.
        #[cfg(test)]
        if self.review.fixture_owner_roundtrip { return self.review.until; }
        self.coverage.deadline()
    }

    /// Integration must retain the owner reservation through the result,
    /// supply the exact currently visible pane + scope at both checks, and
    /// use the existing common write/start uncertainty fence on Unconfirmed.
    pub(crate) fn commit(self, still_current: impl Fn() -> Option<Scope>) -> Result<String, Error> {
        let now = Instant::now();
        let current = still_current().ok_or("Sleep & wake review ended.")?;
        let Staged { review, file, coverage, pinned_group } = self;
        if current != review.stamp || now >= review.until || !coverage.recent(now) {
            return Err("Sleep & wake review or display check expired.".into());
        }
        let permit = review.approval.authorize_replace(current.native, FinalEvidence {
            checked_current_native_coverage: true, pinned_current_profile_and_prefs: true,
            exact_saved_usb_route_still_present: false,
        }, now).ok_or("Sleep & wake review ended.")?;
        if permit.choice() != Choice::SelectSleep { return Err("Wrong reviewed field family.".into()); }
        file.commit_readback(|| pinned_group.as_ref().is_none_or(|pin| pin.verify_unchanged().is_ok())
            && still_current() == Some(current) && Instant::now() < review.until
            && coverage.recent(Instant::now()))
    }
}

/// The exact paired binary dispatches these fixed commands solely to
/// read_config or the global-only display group parser. No live/device argv.
fn policy_validate_command(helper: &Path, profile: &Path, group: Option<&Path>) -> std::process::Command {
    let mut command = crate::native::command(helper);
    if let Some(group) = group {
        command.arg("display-plan").arg(profile).arg(group).arg("--global-only");
    } else {
        command.arg("validate").arg(profile);
    }
    command
}

type Completion = Result<String, Error>;

struct Grant {
    decision: mpsc::SyncSender<bool>,
    until: Instant,
    // Worker supplies a clone of the trusted native epoch/page guard, not a
    // renderer fact. It is checked independently at grant and replacement.
    native_current: crate::alerts::PreviewGuard,
}

struct Pending {
    stamp: Scope,
    until: Instant,
    grant: mpsc::Receiver<Grant>,
    done: mpsc::Receiver<Completion>,
    stop: Arc<AtomicBool>,
    fence: super::WriteFence,
}

impl Drop for Pending {
    fn drop(&mut self) { self.stop.store(true, Ordering::Release); }
}

/// Resident-owned reservation. Keeping this slot alive on pane loss/Quit
/// preserves even a completed-but-not-yet-consumed write and unknown result.
#[derive(Default)]
pub(crate) struct OwnerSlot { pending: Option<Pending>, unknown: bool }

impl OwnerSlot {
    pub(crate) fn busy(&self) -> bool { self.pending.is_some() }
    pub(crate) fn uncertain(&self) -> bool { self.unknown }
    pub(crate) fn revoke(&self) {
        if let Some(job) = &self.pending { job.stop.store(true, Ordering::Release); }
    }
    #[cfg(test)]
    pub(crate) fn reserve_fixture(&mut self, stamp: Scope) -> mpsc::SyncSender<Completion> {
        assert!(!self.busy() && !self.uncertain());
        let (_, grant) = mpsc::sync_channel(1);
        let (send, done) = mpsc::sync_channel(1);
        self.pending = Some(Pending { stamp, until: Instant::now() + Duration::from_secs(1),
            grant, done, stop: Arc::default(), fence: Default::default() });
        send
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.pending.as_ref().filter(|job| !job.stop.load(Ordering::Acquire)).map(|job| job.until)
    }

    /// Fixed, pinned non-actuating validator must be supplied by the owner
    /// adapter before binding. Tests supply only synthetic captures/metadata.
    pub(crate) fn start_checked(&mut self, review: Reviewed, paths: Paths, original: String, prefs: Preferences,
        native_current: crate::alerts::PreviewGuard, wake: eframe::egui::Context) -> Result<(), String> {
        if review.stamp.owner_view.is_none() { return Err("The current native Settings pane could not be verified.".into()); }
        let agent = paths.agent.clone();
        let single = prefs.overlay.clone();
        self.start(review, paths, original, prefs, crate::view_topology::bounded_capture,
            move |text, group, until, stop| {
                let desktop = std::env::current_exe().map_err(|error| error.to_string())?;
                let helper = crate::view_input::pinned_helper(&agent, &desktop, option_env!("PRESSENSE_HELPER_SHA256"))?;
                PinnedLocalFile::with_immutable_input(std::ffi::OsStr::new("presence.conf"),
                    text.as_bytes(), MAX_PROFILE, |file| {
                    helper.verify_unchanged()?;
                    let mut command = policy_validate_command(helper.path(), file, group);
                    let output = crate::owner::run_bounded(&mut command, until, stop)?;
                    if group.is_some() {
                        let plan = std::str::from_utf8(&output.stdout).map_err(|_| "Cannot read the checked display plan.")?;
                        crate::app::Desktop::group_ids_from_plan(plan)
                    } else if output.stdout.is_empty() {
                        Ok(vec![single])
                    } else { Err("Unexpected result from the policy check.".into()) }
                })
            }, native_current, wake)
    }

    fn start(&mut self, review: Reviewed, paths: Paths, original: String, prefs: Preferences,
        mut capture: impl FnMut(Instant) -> Option<Topology> + Send + 'static,
        validate: impl FnOnce(&str, Option<&Path>, Instant, &AtomicBool) -> Result<Vec<String>, String> + Send + 'static,
        native_current: crate::alerts::PreviewGuard, wake: eframe::egui::Context) -> Result<(), String> {
        if self.busy() || self.uncertain() { return Err("Finish or resolve the current settings save.".into()); }
        if !review.stamp.matches_saved(&original, &prefs) { return Err("The reviewed settings changed.".into()); }
        let stamp = review.stamp;
        let until = review.until.min(Instant::now() + Duration::from_secs(4));
        let (ask, grant) = mpsc::sync_channel(1);
        let (send, done) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let canceled = stop.clone();
        std::thread::Builder::new().name("presense-checked-sleep-policy".into()).spawn(move || {
            let live = || Instant::now() < until && !canceled.load(Ordering::Acquire)
                && native_current() && !canceled.load(Ordering::Acquire) && Instant::now() < until;
            let result = (|| {
                if !live() { return Err("Sleep & wake review ended.".into()); }
                let stage = review.stage(&paths, &original, &prefs,
                    || live().then(|| capture(until.min(Instant::now() + Duration::from_millis(100)))).flatten(),
                    |text, group| {
                        if !live() { return Err("Sleep & wake review ended.".into()); }
                        validate(text, group, until, &canceled)
                    })?;
                if !live() { return Err("Sleep & wake review ended.".into()); }
                let (decision, receipt) = mpsc::sync_channel(1);
                let grant_until = until.min(stage.coverage_deadline());
                ask.try_send(Grant { decision, until: grant_until, native_current: native_current.clone() })
                    .map_err(|_| "The local Settings owner is unavailable.")?;
                wake.request_repaint();
                if receipt.recv_timeout(grant_until.saturating_duration_since(Instant::now())) != Ok(true) {
                    return Err("Sleep & wake review ended.".into());
                }
                stage.commit(|| live().then_some(stamp))
            })();
            let _ = send.try_send(result);
            wake.request_repaint();
        }).map_err(|error| error.to_string())?;
        self.pending = Some(Pending { stamp, until, grant, done, stop, fence: Default::default() });
        Ok(())
    }

    /// Consume after the worker finishes. A closed pane denies new authority,
    /// but an already-committed result still has to reconcile the exact
    /// original owner material. The caller applies success in this same turn.
    pub(crate) fn poll(&mut self, current: Option<Scope>, original: Option<&str>, prefs: &Preferences,
        owner_current: impl FnOnce() -> bool) -> Option<(Scope, Completion)> {
        let job = self.pending.as_mut()?;
        let baseline = original.is_some_and(|old| job.stamp.matches_saved(old, prefs));
        let matches = current == Some(job.stamp) && baseline;
        if !matches || Instant::now() >= job.until { job.stop.store(true, Ordering::Release); }
        if let Ok(grant) = job.grant.try_recv() {
            let deadline = grant.until.min(job.until);
            let allowed = matches && !job.stop.load(Ordering::Acquire) && Instant::now() < deadline
                && owner_current() && (grant.native_current)()
                && !job.stop.load(Ordering::Acquire) && Instant::now() < deadline;
            job.fence.settle_receipt(grant.decision, allowed);
        }
        let result = match job.done.try_recv() {
            Ok(Ok(_)) if !baseline => Err(Error::Unconfirmed),
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err(job.fence.lost_result()),
        };
        let stamp = job.stamp;
        self.pending.take();
        self.unknown |= matches!(result, Err(Error::Unconfirmed));
        Some((stamp, result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SOURCE: &str = "# keep\r\n  away_action = os_idle  # policy\r\nreturn_ms=480\r\n";
    #[test]
    fn policy_select_changes_only_one_saved_assignment_and_never_creates_wake() {
        let selected = replacement(SOURCE).unwrap();
        assert_eq!(selected, "# keep\r\n  away_action = sleep  # policy\r\nreturn_ms=480\r\n");
        assert!(!selected.contains("wake_route_port"));
        for prior in ["", "away_action=sleep\n", "away_action=os_idle\naway_action=os_idle\n",
            "away_action=os_idle\nwake_route_port=COM8\n",
            "away_action=os_idle\ncalibration_v1_approval=guided-holdout-v1\n"] {
            assert!(replacement(prior).is_none(), "{prior:?}");
        }
    }

    #[test]
    fn policy_select_stock_explicit_blank_does_not_attest_or_reformat() {
        let stock = crate::native::DEFAULT_PROFILE;
        assert_eq!(stock.matches("wake_route_port=").count(), 1);
        assert!(stock.lines().any(|line| line == "wake_route_port="));
        // The bundled template itself already selects Sleep. Model the
        // ordinary saved profile after switching only that policy to OS idle.
        assert!(stock.lines().any(|line| line == "away_action=sleep"));
        assert!(replacement(stock).is_none());
        let switched_to_idle = stock.replacen("away_action=sleep", "away_action=os_idle", 1);
        assert_eq!(replacement(&switched_to_idle).unwrap(), stock);

        let spaced = "away_action=os_idle\r\n  wake_route_port  =   # untouched\r\n";
        assert_eq!(replacement(spaced).unwrap(),
            "away_action=sleep\r\n  wake_route_port  =   # untouched\r\n");
        assert!(replacement(&format!("{spaced}wake_route_port=\r\n")).is_none());
        assert!(replacement(&format!("{spaced}wake_route_port=COM8\r\n")).is_none());
        assert!(replacement("away_action=os_idle\nwake_route_port=COM8 # stale\n").is_none());
    }

    fn scope(prefs: &Preferences) -> Scope {
        let native = super::super::Current {
            scope: super::super::Scope { generation: 1, foreground: 2, exit: 1, topology: 4,
                profile: Sha256::digest(SOURCE.as_bytes()).into(),
                prefs: Sha256::digest(serde_json::to_vec(prefs).unwrap()).into(), saved_bridge_generation: None },
            foreground: true, quiescent: true, policy: Policy::Other,
            continuity: super::super::SavedContinuity::NotConfirmedForBridge,
            covered_outputs: true, checked_explicit_saved_bridge: false,
        };
        Scope::new(native, 8).unwrap()
    }

    #[test]
    fn policy_select_receipt_requires_exact_material_and_same_pane() {
        let prefs = Preferences::default();
        let stamp = scope(&prefs);
        let now = Instant::now();
        let open = || Proposal::open(11, stamp, SOURCE, &prefs, now).unwrap();
        assert!(Proposal::open(11, stamp, "# other", &prefs, now).is_none());
        assert!(open().confirm(12, stamp, now).is_none());
        assert!(open().confirm(11, Scope { pane: 9, ..stamp }, now).is_none());
        assert!(open().confirm(11, stamp, now + Duration::from_secs(15)).is_none());
        assert!(open().confirm(11, stamp, now).is_some(), "Sleep selection is not a bridge attestation");
    }

    #[test]
    fn policy_select_requires_same_exact_active_display_and_final_owner_scope() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new(root.path().join("unused"), root.path().into(), true);
        let prefs = Preferences { overlay: "display-a".into(), ..Default::default() };
        std::fs::write(&paths.profile, SOURCE).unwrap();
        let pref_bytes = serde_json::to_vec(&prefs).unwrap();
        std::fs::write(&paths.prefs, &pref_bytes).unwrap();
        let stamp = scope(&prefs);
        let review = || {
            let now = Instant::now();
            Proposal::open(11, stamp, SOURCE, &prefs, now).unwrap()
                .confirm(11, stamp, now).unwrap()
        };
        let mut calls = 0;
        let changed = review().stage(&paths, SOURCE, &prefs, || {
            calls += 1;
            Some(crate::view_topology::DisplayPaths::fixture_single(if calls == 1 { "display-a" } else { "display-b" }))
        }, |_, _| Ok(vec!["display-a".into()]));
        assert!(changed.is_err());
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), SOURCE);
        let capture = || Some(crate::view_topology::DisplayPaths::fixture_single("display-a"));
        let staged = review().stage(&paths, SOURCE, &prefs, capture, |text, group| {
            assert!(group.is_none());
            assert_eq!(text, replacement(SOURCE).unwrap());
            Ok(vec!["display-a".into()])
        }).unwrap();
        assert!(staged.commit(|| Some(Scope { pane: 9, ..stamp })).is_err());
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), SOURCE);
        let staged = review().stage(&paths, SOURCE, &prefs, capture, |_, _| Ok(vec!["display-a".into()])).unwrap();
        let committed = staged.commit(|| Some(stamp)).unwrap();
        assert_eq!(committed, replacement(SOURCE).unwrap());
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), pref_bytes);
    }

    #[test]
    fn policy_select_generated_dual_proof_is_exact_and_keeps_manifest_pinned() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new(root.path().join("unused"), root.path().into(), true);
        let bytes = b"display \"display-a\" \"-\" \"-\"\ndisplay \"display-b\" \"-\" \"-\"\n";
        let group = root.path().join(format!("displays-{}.groups", hex::encode(Sha256::digest(bytes))));
        let prefs = Preferences { groups: group.to_str().unwrap().into(), ..Default::default() };
        std::fs::write(&group, bytes).unwrap();
        std::fs::write(&paths.profile, SOURCE).unwrap();
        std::fs::write(&paths.prefs, serde_json::to_vec(&prefs).unwrap()).unwrap();
        let stamp = scope(&prefs);
        let review = || {
            let now = Instant::now();
            Proposal::open(11, stamp, SOURCE, &prefs, now).unwrap()
                .confirm(11, stamp, now).unwrap()
        };
        let exact = || Some(Topology::fixture_routes(&[(1, "display-a"), (2, "display-b")]));
        let reversed = || Ok(vec!["DISPLAY-B".into(), "display-a".into()]);
        for plan in [
            vec!["display-a".into(), "display-a".into()],
            vec!["display-a".into(), "display-c".into()],
            vec!["display-a".into()],
        ] {
            assert!(review().stage(&paths, SOURCE, &prefs, exact, |_, _| Ok(plan)).is_err());
        }
        let changed = [exact(), Some(Topology::fixture_routes(&[(1, "display-a"), (2, "display-c")]))];
        let mut changed = changed.into_iter();
        assert!(review().stage(&paths, SOURCE, &prefs, || changed.next().flatten(), |_, _| reversed()).is_err());

        let tmp = group.with_extension("old");
        let substituted = review().stage(&paths, SOURCE, &prefs, exact, |_, immutable| {
            assert_eq!(std::fs::read(immutable.unwrap()).unwrap(), bytes);
            std::fs::rename(&group, &tmp).unwrap();
            std::fs::write(&group, bytes).unwrap();
            reversed()
        });
        assert!(substituted.is_err(), "same bytes, different manifest identity");
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), SOURCE);

        let staged = review().stage(&paths, SOURCE, &prefs, exact, |candidate, immutable| {
            assert_eq!(std::fs::read(immutable.unwrap()).unwrap(), bytes);
            assert!(!candidate.contains("wake_route_port") && !crate::posture_holdout::has_saved_fields(candidate));
            reversed()
        }).unwrap();
        let next = staged.commit(|| {
            assert!(std::fs::write(&group, b"foreign").is_err(), "group pinned through actual guarded replace");
            Some(stamp)
        }).unwrap();
        assert_eq!(next, replacement(SOURCE).unwrap());
        assert_eq!(std::fs::read(&group).unwrap(), bytes);
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), serde_json::to_vec(&prefs).unwrap());

        let parts = b"display \"display-a\" \"-\" \"other.conf\"\ndisplay \"display-b\" \"-\" \"-\"\n";
        let arbitrary = root.path().join(format!("displays-{}.groups", hex::encode(Sha256::digest(parts))));
        std::fs::write(&arbitrary, parts).unwrap();
        let prefs = Preferences { groups: arbitrary.to_str().unwrap().into(), ..Default::default() };
        let stamp = scope(&prefs);
        let now = Instant::now();
        let attempt = Proposal::open(11, stamp, SOURCE, &prefs, now).unwrap().confirm(11, stamp, now).unwrap();
        assert!(attempt.stage(&paths, SOURCE, &prefs, exact, |_, _| panic!("never compile external dependencies")).is_err());
    }

    fn pending_fixture(owner: &mut OwnerSlot, stamp: Scope)
        -> (mpsc::SyncSender<Grant>, mpsc::SyncSender<Completion>) {
        let (ask, grant) = mpsc::sync_channel(1);
        let (send, done) = mpsc::sync_channel(1);
        assert!(!owner.busy() && !owner.uncertain());
        owner.pending = Some(Pending { stamp, until: Instant::now() + Duration::from_secs(1),
            grant, done, stop: Arc::default(), fence: Default::default() });
        (ask, send)
    }

    #[test]
    fn policy_select_owner_keeps_settlement_after_pane_loss_and_fences_ambiguity() {
        let prefs = Preferences::default();
        let stamp = scope(&prefs);
        let mut owner = OwnerSlot::default();
        let (ask, finish) = pending_fixture(&mut owner, stamp);
        let (decision, receipt) = mpsc::sync_channel(1);
        assert!(ask.try_send(Grant { decision, until: Instant::now() + Duration::from_secs(1), native_current: Arc::new(|| true) }).is_ok());
        assert!(owner.poll(Some(stamp), Some(SOURCE), &prefs, || true).is_none());
        assert_eq!(receipt.try_recv(), Ok(true));
        assert!(owner.poll(None, Some(SOURCE), &prefs, || panic!()).is_none() && owner.busy());
        finish.send(Ok(replacement(SOURCE).unwrap())).unwrap();
        assert!(matches!(owner.poll(None, Some(SOURCE), &prefs, || panic!()),
            Some((original, Ok(_))) if original == stamp));
        assert!(!owner.busy() && !owner.uncertain());

        let (ask, finish) = pending_fixture(&mut owner, stamp);
        let (decision, receipt) = mpsc::sync_channel(1);
        assert!(ask.try_send(Grant { decision, until: Instant::now() + Duration::from_secs(1), native_current: Arc::new(|| false) }).is_ok());
        owner.revoke();
        assert!(owner.poll(Some(stamp), Some(SOURCE), &prefs, || panic!("revoked")).is_none() && owner.busy());
        assert_eq!(receipt.try_recv(), Ok(false));
        drop(finish);
        assert!(matches!(owner.poll(None, Some(SOURCE), &prefs, || panic!()), Some((_, Err(Error::Rejected(_))))));
        assert!(!owner.uncertain());

        let (ask, finish) = pending_fixture(&mut owner, stamp);
        let (decision, receipt) = mpsc::sync_channel(1);
        assert!(ask.try_send(Grant { decision, until: Instant::now() + Duration::from_secs(1), native_current: Arc::new(|| true) }).is_ok());
        assert!(owner.poll(Some(stamp), Some(SOURCE), &prefs, || true).is_none());
        assert_eq!(receipt.try_recv(), Ok(true));
        finish.send(Ok(replacement(SOURCE).unwrap())).unwrap();
        assert!(matches!(owner.poll(None, Some("# newer owner bytes"), &prefs, || panic!()),
            Some((_, Err(Error::Unconfirmed)))));
        assert!(!owner.busy() && owner.uncertain());
    }

    #[test]
    fn policy_select_typed_two_click_wire_preserves_original_visible_pane_and_never_attests() {
        use crate::view_settings::{Edit, Request};
        let prefs = Preferences::default();
        let focus = crate::view_process::FocusProof::fixture((4, 5), 6);
        let current = Scope::from_owner(focus, (7, 1), 1, 2, SOURCE, &prefs).unwrap();
        let request = |id, edit| Request { generation: 4, focus_epoch: 5, id,
            expected_revision: Sha256::digest(SOURCE.as_bytes()).into(), edit };
        let decode = |message: Request| {
            let mut bytes = Vec::new();
            message.write(&mut bytes).unwrap();
            Request::read(&bytes[..]).unwrap()
        };
        let now = Instant::now();
        let prepare = decode(request(8, Edit::PrepareSleep(Prepare { pane: 7 })));
        assert!(current.admits_wire(prepare));
        let open = || Proposal::open(prepare.id, current, SOURCE, &prefs, now).unwrap();
        let confirm = decode(request(9, Edit::ConfirmSleep(Confirm { pane: 7, ticket: 8 })));
        assert!(current.admits_wire(confirm));
        let reentry = Scope::from_owner(focus, (8, 1), 1, 2, SOURCE, &prefs).unwrap();
        assert!(!reentry.admits_wire(confirm));
        assert!(open().confirm(8, reentry, now).is_none());
        let native_reentry = Scope::from_owner(crate::view_process::FocusProof::fixture((4, 5), 7),
            (7, 1), 1, 2, SOURCE, &prefs).unwrap();
        assert!(open().confirm(8, native_reentry, now).is_none());
        assert!(!current.admits_wire(request(9, Edit::ConfirmWakeContinuity { pane: 7, ticket: 8, personal_check: true })));
        assert!(!current.admits_wire(Request { expected_revision: [0; 32], ..confirm }));
        assert!(serde_json::from_str::<Edit>(r#"{"confirm_sleep":{"pane":7,"ticket":8,"personal_check":true}}"#).is_err());
        let reviewed = open().confirm(8, current, now).unwrap();
        let permit = reviewed.approval.authorize_replace(current.native, FinalEvidence {
            checked_current_native_coverage: true, pinned_current_profile_and_prefs: true,
            exact_saved_usb_route_still_present: false,
        }, now).unwrap();
        assert_eq!(permit.choice(), Choice::SelectSleep);
    }

    #[test]
    fn policy_select_fixed_helper_argv_has_no_live_or_device_verbs() {
        let helper = Path::new("paired.exe");
        let profile = Path::new("policy.conf");
        let route = Path::new("immutable.groups");
        let args = |group| policy_validate_command(helper, profile, group)
            .get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(args(None), ["validate", "policy.conf"]);
        assert_eq!(args(Some(route)), ["display-plan", "policy.conf", "immutable.groups", "--global-only"]);
    }

    #[test]
    fn policy_select_expired_topology_grant_cannot_become_ambiguous() {
        let prefs = Preferences::default();
        let stamp = scope(&prefs);
        let mut owner = OwnerSlot::default();
        let (ask, finish) = pending_fixture(&mut owner, stamp);
        let (decision, reply) = mpsc::sync_channel(1);
        assert!(ask.try_send(Grant {
            decision, until: Instant::now(), native_current: Arc::new(|| panic!("expired grant")),
        }).is_ok());
        assert!(owner.poll(Some(stamp), Some(SOURCE), &prefs, || panic!("expired topology")).is_none());
        assert_eq!(reply.try_recv(), Ok(false));
        drop(finish);
        assert!(matches!(owner.poll(None, Some(SOURCE), &prefs, || panic!()), Some((_, Err(Error::Rejected(_))))));
        assert!(!owner.uncertain());
    }

    #[test]
    fn policy_select_typed_worker_roundtrip_writes_only_the_disposable_policy() {
        use crate::view_settings::{Edit, Request};
        // No real helper, serial, display, power or GUI: only synthetic
        // topology+validator injected into the same owner work and CAS.
        let folder = tempfile::tempdir().unwrap();
        let paths = Paths::new(folder.path().join("never-launched.exe"), folder.path().into(), true);
        let old = "away_action=os_idle\r\nwake_route_port= # unchanged\r\n";
        let expected = "away_action=sleep\r\nwake_route_port= # unchanged\r\n";
        let prefs = Preferences { overlay: "display-a".into(), ..Default::default() };
        let prefs_bytes = serde_json::to_vec(&prefs).unwrap();
        std::fs::write(&paths.profile, old).unwrap();
        std::fs::write(&paths.prefs, &prefs_bytes).unwrap();
        let focus = crate::view_process::FocusProof::fixture((4, 5), 6);
        let stamp = Scope::from_owner(focus, (7, 1), 1, 2, old, &prefs).unwrap();
        let packet = |id, edit| {
            let req = Request { generation: 4, focus_epoch: 5, id,
                expected_revision: Sha256::digest(old.as_bytes()).into(), edit };
            let mut bytes = Vec::new();
            req.write(&mut bytes).unwrap();
            Request::read(&bytes[..]).unwrap()
        };
        let prepare = packet(8, Edit::PrepareSleep(Prepare { pane: 7 }));
        assert!(stamp.admits_wire(prepare));
        let offer = Proposal::open(prepare.id, stamp, old, &prefs, Instant::now()).unwrap();
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), old);
        let confirmed = packet(9, Edit::ConfirmSleep(Confirm { pane: 7, ticket: 8 }));
        assert!(stamp.admits_wire(confirmed));
        let Edit::ConfirmSleep(intent) = confirmed.edit else { panic!("not a scoped policy confirmation") };
        let mut review = offer.confirm(intent.ticket, stamp, Instant::now()).unwrap();
        review.fixture_owner_roundtrip = true;
        let mut slot = OwnerSlot::default();
        slot.start(review, paths.clone(), old.into(), prefs.clone(),
            |_| Some(Topology::fixture_single("display-a")),
            move |text, group, _, _| {
                assert_eq!(text, expected);
                assert!(group.is_none());
                Ok(vec!["display-a".into()])
            },
            Arc::new(|| true), eframe::egui::Context::default()).unwrap();
        let until = Instant::now() + Duration::from_secs(4);
        let result = loop {
            if let Some(result) = slot.poll(Some(stamp), Some(old), &prefs, || {
                // A scheduled fixture can pause longer than the 100ms native
                // proof window during the owner/worker handoff.
                std::thread::sleep(Duration::from_millis(125));
                true
            }) { break result; }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(matches!(result, (original, Ok(ref next)) if original == stamp && next == expected),
                "unexpected scoped settings result: {:?}", result.1);
        assert!(!slot.busy() && !slot.uncertain());
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), expected);
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), prefs_bytes);
    }
}
