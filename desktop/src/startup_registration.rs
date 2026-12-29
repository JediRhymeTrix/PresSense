//! Private Background-pane startup registration. Only the resident can
//! resolve and mutate its default profile owner's named Windows Run value.
use super::{Desktop, ProfileEdit, check_preferences_revision};
use crate::{login_owner::{Commit, OwnerLogin, Pending, Registration}, view_process::FocusProof};
use crate::pinned_settings_file::{LeafMode, PinnedLocalFile};
use std::{path::PathBuf,
    sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Edit { Check, Prepare(bool), Confirm(u64), Cancel }

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Status { NotChecked, Disabled, Registered, DifferentEntry, Unavailable, Unconfirmed }
impl From<Registration> for Status {
    fn from(status: Registration) -> Self {
        match status {
            Registration::Disabled => Self::Disabled,
            Registration::RegisteredForThisOwner => Self::Registered,
            Registration::DifferentEntry => Self::DifferentEntry,
            Registration::Unavailable => Self::Unavailable,
        }
    }
}
impl Status {
    pub fn text(self) -> &'static str {
        match self {
            Self::NotChecked => "Check whether PresSense is registered to launch at Windows sign-in.",
            Self::Disabled => "PresSense is not registered to launch at sign-in.",
            Self::Registered => "This PresSense is registered. Windows Startup Apps controls whether it runs.",
            Self::DifferentEntry => "Another PresSense path is registered. This window won't change it.",
            Self::Unavailable => "Registration couldn't be checked for this installation.",
            Self::Unconfirmed => "The last change couldn't be confirmed. Check registration again before trying another change.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Outcome { Inspected, Review, Verified, Unchanged, Conflict, Unconfirmed, Rejected, Canceled }
impl Outcome {
    pub fn text(self) -> &'static str {
        match self {
            Self::Inspected | Self::Review | Self::Canceled => "",
            Self::Verified => "Windows registration updated.",
            Self::Unchanged => "Windows registration did not change.",
            Self::Conflict => "The owner or registration changed. Check it again.",
            Self::Unconfirmed => "Windows did not confirm the change. No second write was attempted.",
            Self::Rejected => "The registration request expired or this Settings pane is no longer current.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Projection {
    pub revision: [u8; 32],
    pub status: Status,
    pub offer: Option<(u64, bool)>,
    pub reply: Option<(u64, u64, Outcome)>,
    pub writable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    pub(super) focus: FocusProof,
    pub(super) page: (u64, u64),
    pub(super) exit: u64,
    pub(super) topology: u64,
    pub(super) revision: [u8; 32],
    pub(super) profile: [u8; 32],
}

const JOB_BUDGET: Duration = Duration::from_secs(3);
const RECEIPT_BUDGET: Duration = Duration::from_millis(500);

// Shared with the standard Desktop route and Quit. Only the resident clears
// this fence after it has drained and positively reaped the exact worker.
static BUSY: AtomicBool = AtomicBool::new(false);
static REVOKED: AtomicBool = AtomicBool::new(false);

pub(super) fn busy() -> bool { BUSY.load(Ordering::Acquire) }
pub(super) fn revoke() { REVOKED.store(true, Ordering::Release); }


struct Pins {
    owner: PinnedLocalFile,
    owner_digest: String,
    helper: PinnedLocalFile,
}
impl Pins {
    fn open(exe: &std::path::Path) -> Result<Self, ()> {
        let root = exe.parent().ok_or(())?;
        let mut owner = PinnedLocalFile::open(root, exe.file_name().ok_or(())?, LeafMode::ReadOnly)
            .map_err(|_| ())?;
        owner.pin_leaf().map_err(|_| ())?;
        let mut helper = PinnedLocalFile::open(root, std::ffi::OsStr::new("pressense.exe"), LeafMode::ReadOnly)
            .map_err(|_| ())?;
        helper.pin_leaf().map_err(|_| ())?;
        let owner_digest = owner.bounded_sha256().ok_or(())?;
        if !helper.matches_sha256(option_env!("PRESSENSE_HELPER_SHA256")) { return Err(()); }
        Ok(Self { owner, owner_digest, helper })
    }
    fn check_identity(&self) -> bool {
        self.owner.verify_unchanged().is_ok() && self.helper.verify_unchanged().is_ok()
    }
    fn check_bytes(&self) -> bool {
        self.check_identity() && self.owner.matches_sha256(Some(&self.owner_digest)) &&
            self.helper.matches_sha256(option_env!("PRESSENSE_HELPER_SHA256"))
    }
}

struct Review {
    id: u64,
    enable: bool,
    pins: Pins,
    pending: Pending,
    expires: Instant,
}
struct Inputs {
    executable: PathBuf,
    paths: super::native::Paths,
    saved: super::Preferences,
    profile: Option<String>,
}
impl Inputs {
    // This admission is pure owner state, never path or process I/O.
    fn capture(app: &Desktop) -> Option<Self> {
        if app.input_demo || app.split_stopped_fixture || app.paths.portable || app.closing ||
            super::native::simulation_active() ||
            option_env!("PRESSENSE_BUILD_ID").filter(|s| s.len() == 40 &&
                s.bytes().all(|c| c.is_ascii_hexdigit())).is_none() ||
            app.executable.file_name().and_then(|s| s.to_str())
                .is_none_or(|s| !s.eq_ignore_ascii_case("pressense-desktop.exe")) ||
            app.paths.agent != app.executable.with_file_name("pressense.exe") {
            return None;
        }
        Some(Self { executable: app.executable.clone(), paths: app.paths.clone(),
            saved: app.saved_prefs.clone(), profile: app.profile_source.clone() })
    }

    fn bind(&self) -> Result<OwnerLogin, ()> {
        let default = directories::ProjectDirs::from("", "", "PresSense").ok_or(())?;
        OwnerLogin::bind(&self.executable, &self.paths.root, default.config_dir(), false, false).map_err(|_| ())
    }

    fn still_current(&self) -> bool {
        check_preferences_revision(&self.paths.prefs, &self.saved).is_ok() &&
            (ProfileEdit { draft: "", expected: self.profile.as_deref() })
                .check_revision(&self.paths.profile).is_ok()
    }
}

enum JobEdit { Check, Prepare(bool), Confirm(Review) }
enum Event {
    // This sender is generated by the worker only after both files and disk
    // changes have been checked; renderer never sees or grants this receipt.
    Receipt(mpsc::SyncSender<()>, Instant),
    Done(Outcome, Option<Status>, Option<Review>),
}
struct Work {
    scope: Scope,
    request: crate::view_settings::Request,
    stop: Arc<AtomicBool>,
    deadline: Instant,
    rx: mpsc::Receiver<Event>,
    allowed_write: bool,
    reported_timeout: bool,
    // Retain this handle until finished, even if the view is gone or the
    // deadline elapsed. The owner does not join a live worker.
    join: std::thread::JoinHandle<()>,
}
impl Drop for Work { fn drop(&mut self) { self.stop.store(true, Ordering::Release); } }

#[derive(Default)]
pub(super) struct Startup {
    scope: Option<Scope>,
    observed: Option<Status>,
    review: Option<Review>,
    reply: Option<(u64, u64, Outcome)>,
    work: Option<Work>,
}
impl Startup {
    pub(super) fn maintain(&mut self, scope: Option<Scope>, now: Instant) -> Option<Instant> {
        if scope != self.scope || scope.is_none() {
            self.scope = scope;
            self.observed = None;
            self.review = None;
            self.reply = None;
            if let Some(work) = &self.work { work.stop.store(true, Ordering::Release); }
        }
        if self.review.as_ref().is_some_and(|r| now >= r.expires) {
            self.review = None;
        }
        if let Some(work) = &mut self.work {
            if now >= work.deadline {
                work.stop.store(true, Ordering::Release);
                if !work.reported_timeout && self.scope == Some(work.scope) {
                    work.reported_timeout = true;
                    let outcome = if work.allowed_write { Outcome::Unconfirmed } else { Outcome::Rejected };
                    self.reply = Some((work.request.id, work.request.focus_epoch, outcome));
                    if work.allowed_write { self.observed = Some(Status::Unconfirmed); }
                }
            }
        }
        self.review.as_ref().map(|r| r.expires).into_iter()
            .chain(self.work.as_ref().map(|w| w.deadline).filter(|&until| until > now)).min()
    }
    pub(super) fn project(&self, writable: bool) -> Option<Projection> {
        Some(Projection { revision: self.scope?.revision,
            status: self.observed.unwrap_or(Status::NotChecked),
            offer: self.review.as_ref().map(|r| (r.id,r.enable)),
            reply: self.reply, writable: writable && self.work.is_none() })
    }

    pub(super) fn dispatch(&mut self, app: &Desktop, request: crate::view_settings::Request,
                            edit: Edit, now: Instant, fresh: Option<crate::alerts::PreviewGuard>,
                            wake: eframe::egui::Context) {
        let offer = self.review.take();
        let result = (|| {
            let scope = self.scope.filter(|s| s.revision == request.expected_revision)?;
            let fresh = fresh.filter(|fresh| fresh())?;
            if self.work.is_some() { return None; }
            if edit == Edit::Cancel { return Some(Outcome::Canceled); }
            let inputs = Inputs::capture(app)?;
            let action = match edit {
                Edit::Check => JobEdit::Check,
                Edit::Prepare(value) => JobEdit::Prepare(value),
                Edit::Confirm(id) => JobEdit::Confirm(offer.filter(|r| r.id == id && now < r.expires)?),
                Edit::Cancel => return None,
            };
            let (tx,rx) = mpsc::sync_channel(2);
            let stop = Arc::new(AtomicBool::new(false));
            let cancel = stop.clone();
            let deadline = now + JOB_BUDGET;
            REVOKED.store(false, Ordering::Release);
            let join = std::thread::Builder::new().name("pressense-startup-registration".into())
                .spawn(move || {
                    let allowed = || !cancel.load(Ordering::Acquire) && !REVOKED.load(Ordering::Acquire)
                        && Instant::now() < deadline && fresh() && !REVOKED.load(Ordering::Acquire);
                    let done = run(action, request.id, &inputs, &tx, &wake, deadline, allowed);
                    let _ = tx.try_send(done);
                    // Poll may observe this just before the thread returns;
                    // it rearms one bounded wake rather than dropping Work.
                    wake.request_repaint();
                }).ok()?;
            BUSY.store(true, Ordering::Release);
            self.work = Some(Work { scope, request, stop, deadline, rx, join, allowed_write: false, reported_timeout: false });
            Some(Outcome::Review) // caller reply comes from the worker while this ID is in flight
        })();
        if self.work.as_ref().is_none_or(|w| w.request.id != request.id) {
            self.reply = Some((request.id, request.focus_epoch, result.unwrap_or(Outcome::Rejected)));
        }
    }

    // Resident-only, channel polling + owner snapshots. No file, helper or
    // registry I/O on this Win32 pump.
    pub(super) fn poll(&mut self, app: &mut Desktop, now: Instant, native_current: bool,
                        wake: &eframe::egui::Context) {
        let Some(work) = &mut self.work else { return; };
        let current = self.scope == Some(work.scope) && native_current && !app.closing;
        let mut answered = false;
        while let Ok(event) = work.rx.try_recv() {
            match event {
                Event::Receipt(reply, until) => {
                    if receipt_allowed(current, now, until, work.deadline, &work.stop) {
                        work.allowed_write = reply.try_send(()).is_ok();
                    }
                }
                Event::Done(outcome, status, review) => {
                    reconcile_owner(app, outcome, status, work.allowed_write, current);
                    if current {
                        self.observed = status.or(self.observed);
                        self.review = review;
                        self.reply = Some((work.request.id, work.request.focus_epoch, outcome));
                    }
                    answered = true;
                }
            }
        }
        if work.join.is_finished() {
            // A send can race the drain read; poll again before reaping.
            if !answered {
                match work.rx.try_recv() {
                    Ok(Event::Done(outcome, status, review)) => {
                        reconcile_owner(app, outcome, status, work.allowed_write, current);
                        if current {
                            self.observed = status.or(self.observed);
                            self.review = review;
                            self.reply = Some((work.request.id, work.request.focus_epoch, outcome));
                        }
                    }
                    _ => {
                        if work.allowed_write { app.startup_observed = Some(Status::Unconfirmed); }
                        if current && self.reply.is_none_or(|r| r.0 != work.request.id) {
                            self.reply = Some((work.request.id, work.request.focus_epoch,
                                if work.allowed_write { Outcome::Unconfirmed } else { Outcome::Rejected }));
                        }
                    }
                }
            }
            self.work = None;
            BUSY.store(false, Ordering::Release);
            wake.request_repaint();
        } else if answered || now >= work.deadline {
            // Completed report can precede true reap by a scheduler slice.
            // Do not spin if a registry/file operation itself stalled.
            if answered { wake.request_repaint_after(Duration::from_millis(10)); }
        }
    }
}

fn owner_observation(outcome: Outcome, status: Option<Status>, granted: bool, current: bool) -> Option<Status> {
    match outcome {
        Outcome::Verified | Outcome::Unchanged if granted => status,
        Outcome::Unconfirmed | Outcome::Conflict if granted => Some(Status::Unconfirmed),
        Outcome::Inspected if current => status,
        _ => None,
    }
}

fn reconcile_owner(app: &mut Desktop, outcome: Outcome, status: Option<Status>, granted: bool, current: bool) {
    if let Some(status) = owner_observation(outcome, status, granted, current) {
        app.startup_observed = Some(status);
        if matches!(status, Status::Registered | Status::Disabled) {
            app.login = status == Status::Registered;
        }
    }
}

fn receipt_allowed(current: bool, now: Instant, until: Instant, deadline: Instant, stop: &AtomicBool) -> bool {
    current && now < until && now < deadline && !stop.load(Ordering::Acquire)
}

fn run(action: JobEdit, request: u64, inputs: &Inputs, tx: &mpsc::SyncSender<Event>,
       wake: &eframe::egui::Context, deadline: Instant, allowed: impl Fn() -> bool) -> Event {
    let done = |outcome, status| Event::Done(outcome, status, None);
    if !allowed() { return done(Outcome::Rejected,None); }
    match action {
        JobEdit::Check | JobEdit::Prepare(_) => {
            let Ok(pins) = Pins::open(&inputs.executable) else {
                return done(Outcome::Rejected, Some(Status::Unavailable));
            };
            let Ok(mut login) = inputs.bind() else { return done(Outcome::Rejected,Some(Status::Unavailable)); };
            if !allowed() { return done(Outcome::Rejected,None); }
            if let JobEdit::Prepare(enable) = action {
                let now = Instant::now();
                match login.prepare(enable, now) {
                    Ok(pending) => Event::Done(Outcome::Review,None,Some(Review { id: request,
                        enable, pins, pending, expires: now + Duration::from_secs(29) })),
                    Err(status) => done(Outcome::Rejected, Some(status.into())),
                }
            } else { done(Outcome::Inspected, Some(login.status().into())) }
        }
        JobEdit::Confirm(offer) => {
            if Instant::now() >= offer.expires || !offer.pins.check_bytes() || !allowed() {
                return done(Outcome::Rejected,None);
            }
            let Ok(mut login) = inputs.bind() else { return done(Outcome::Rejected,Some(Status::Unavailable)); };
            let root = &inputs.paths.root;
            let pin = |path: &std::path::Path| -> Result<PinnedLocalFile, ()> {
                if path.parent() != Some(root.as_path()) { return Err(()); }
                let mut pin = PinnedLocalFile::open(root, path.file_name().ok_or(())?, LeafMode::ReadOnly)
                    .map_err(|_| ())?;
                pin.pin_leaf().map_err(|_| ())?;
                Ok(pin)
            };
            let (Ok(profile), Ok(prefs)) = (pin(&inputs.paths.profile), pin(&inputs.paths.prefs)) else {
                return done(Outcome::Conflict,Some(Status::Unconfirmed));
            };
            if profile.root() != prefs.root() { return done(Outcome::Conflict,None); }
            let scoped = super::native::Paths::new(inputs.paths.agent.clone(), profile.root().to_owned(), inputs.paths.portable);
            let Ok(_writer) = super::native::profile_writer_existing_plain(&scoped) else {
                return done(Outcome::Conflict,None);
            };
            if !inputs.still_current() || !allowed() { return done(Outcome::Conflict,Some(Status::Unconfirmed)); }
            let (grant, ready) = mpsc::sync_channel(1);
            let until = deadline.min(offer.expires).min(Instant::now() + RECEIPT_BUDGET);
            if tx.try_send(Event::Receipt(grant,until)).is_err() { return done(Outcome::Rejected,None); }
            wake.request_repaint();
            if ready.recv_timeout(until.saturating_duration_since(Instant::now())).is_err() ||
                Instant::now() >= until || !allowed() || !inputs.still_current() ||
                !offer.pins.check_identity() || profile.verify_unchanged().is_err() ||
                prefs.verify_unchanged().is_err() {
                return done(Outcome::Rejected,None);
            }
            // OwnerLogin reads the exact registry value, then calls this
            // native-only lease check immediately before the sole mutation.
            // No hash, profile I/O, renderer message, or retries after read.
            let fresh = || Instant::now() < until && allowed();
            match login.apply(offer.pending, Instant::now(), fresh) {
                Commit::Verified(value) => done(Outcome::Verified, Some(value.into())),
                Commit::Unchanged => done(Outcome::Unchanged, Some(login.status().into())),
                Commit::Conflict => done(Outcome::Conflict, Some(Status::Unconfirmed)),
                Commit::Unconfirmed => done(Outcome::Unconfirmed, Some(Status::Unconfirmed)),
                Commit::Denied | Commit::Expired => done(Outcome::Rejected,None),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn losing_pane_or_owner_identity_discards_visible_status_and_reply() {
        let mut app = Startup::default();
        let now = Instant::now();
        let base = Scope { focus: FocusProof::fixture((1,2),3), page: (1,1),
            exit: 1, topology: 4, revision: [5;32], profile: [6;32] };
        for changed in [
            Scope { focus: FocusProof::fixture((1,2),4), ..base },
            Scope { page:(2,1), ..base }, Scope { exit:2, ..base },
            Scope { topology:5, ..base }, Scope { revision:[7;32], ..base }, Scope { profile:[8;32], ..base },
        ] {
            app.maintain(Some(base), now);
            app.observed = Some(Status::Registered);
            app.reply = Some((1,2,Outcome::Inspected));
            app.maintain(Some(changed), now);
            let view = app.project(true).unwrap();
            assert_eq!(view.status, Status::NotChecked);
            assert!(view.reply.is_none() && view.offer.is_none());
        }
        app.maintain(None, now);
        assert!(app.project(true).is_none());
    }

    #[test]
    fn owner_receipt_expires_and_cannot_survive_cancellation_or_scope_loss() {
        let now = Instant::now();
        let expiry = now + RECEIPT_BUDGET;
        let stop = AtomicBool::new(false);
        assert!(receipt_allowed(true, now, expiry, expiry, &stop));
        assert!(!receipt_allowed(false, now, expiry, expiry, &stop));
        assert!(!receipt_allowed(true, expiry, expiry, expiry, &stop));
        stop.store(true, Ordering::Release);
        assert!(!receipt_allowed(true, now, expiry, expiry, &stop));
    }

    #[test]
    fn startup_reports_deadline_but_retains_busy_worker_and_distinguishes_unknown_write() {
        let now = Instant::now();
        let scope = Scope { focus: FocusProof::fixture((1, 2), 3), page: (1, 1),
            exit: 1, topology: 4, revision: [5; 32], profile: [6; 32] };
        for allowed_write in [false, true] {
            let mut startup = Startup::default();
            startup.scope = Some(scope);
            let (_send, rx) = mpsc::sync_channel(1);
            let (release, hold) = mpsc::sync_channel(1);
            let join = std::thread::spawn(move || { let _ = hold.recv(); });
            let request = crate::view_settings::Request { generation: 1, focus_epoch: 2, id: 8,
                expected_revision: scope.revision, edit: crate::view_settings::Edit::Startup(Edit::Confirm(7)) };
            startup.work = Some(Work { scope, request, stop: Arc::default(), deadline: now, rx,
                join, allowed_write, reported_timeout: false });
            assert!(startup.maintain(Some(scope), now).is_none());
            let projection = startup.project(true).unwrap();
            assert!(!projection.writable);
            assert_eq!(projection.reply, Some((8, 2, if allowed_write { Outcome::Unconfirmed } else { Outcome::Rejected })));
            assert!(startup.work.as_ref().unwrap().stop.load(Ordering::Acquire));
            release.send(()).unwrap();
            startup.work.take().unwrap().join.thread().unpark();
        }
    }

    #[test]
    fn startup_durable_readback_updates_owner_after_navigation_but_stale_inspect_does_not() {
        assert_eq!(owner_observation(Outcome::Verified, Some(Status::Registered), true, false), Some(Status::Registered));
        assert_eq!(owner_observation(Outcome::Unconfirmed, None, true, false), Some(Status::Unconfirmed));
        assert_eq!(owner_observation(Outcome::Inspected, Some(Status::Disabled), false, false), None);
        assert_eq!(owner_observation(Outcome::Inspected, Some(Status::Disabled), false, true), Some(Status::Disabled));
        assert_eq!(owner_observation(Outcome::Rejected, None, false, false), None);
    }

    #[test]
    fn startup_owner_consumes_real_receipt_shape_after_view_generation_changes() {
        let root = tempfile::tempdir().unwrap();
        let ctx = eframe::egui::Context::default();
        let paths = crate::native::Paths::new(root.path().join("unused-helper"), root.path().to_owned(), true);
        let mut app = Desktop::new_inner(&ctx, paths, PathBuf::new(), false, false, true);
        let now = Instant::now();
        let scope = Scope { focus: FocusProof::fixture((1, 2), 3), page: (1, 1),
            exit: 1, topology: 4, revision: [5; 32], profile: [6; 32] };
        let mut startup = Startup::default();
        startup.scope = Some(scope);
        let (tx, rx) = mpsc::sync_channel(2);
        let (release, hold) = mpsc::sync_channel(1);
        let join = std::thread::spawn(move || { let _ = hold.recv(); });
        let request = crate::view_settings::Request { generation: 1, focus_epoch: 2, id: 8,
            expected_revision: scope.revision, edit: crate::view_settings::Edit::Startup(Edit::Confirm(7)) };
        startup.work = Some(Work { scope, request, stop: Arc::default(), deadline: now + JOB_BUDGET, rx,
            join, allowed_write: true, reported_timeout: false });
        startup.maintain(Some(Scope { page: (2, 1), ..scope }), now);
        tx.try_send(Event::Done(Outcome::Verified, Some(Status::Registered), None)).ok().unwrap();
        startup.poll(&mut app, now, false, &ctx);
        assert!(app.login);
        assert_eq!(app.startup_observed, Some(Status::Registered));
        assert_eq!(startup.project(true).unwrap().reply, None, "old consent/receipt may not travel to the new view");
        release.send(()).unwrap();
    }

    #[test]
    fn wire_only_accepts_fixed_startup_intents() {
        let value = serde_json::to_string(&Edit::Confirm(42)).unwrap();
        assert_eq!(serde_json::from_str::<Edit>(&value).unwrap(), Edit::Confirm(42));
        for invalid in [r#"{"prepare":{"path":"foreign.exe"}}"#,
                        r#"{"confirm":{"id":42,"enable":true}}"#, r#"{"enable":true}"#] {
            assert!(serde_json::from_str::<Edit>(invalid).is_err());
        }
    }
}
