//! Rust half of the explicitly provisioned managed launcher bridge.
//! No discovery, environment selector, named system endpoint or normal startup hook.
use crate::{
    app_update_artifact_stage::Delivery,
    app_update_policy::{Channel, Job, ManagedHandoff, ManagedInstallRequest, ManagedInstallScope, Owner, Target},
};
use sha2::{Digest, Sha256};
use std::{ffi::c_void, ptr::NonNull};

const ROLE_NAMES: [&str; 4] = ["pressense-launcher.exe", "pressense-desktop.exe",
    "pressensectl.exe", "pressense.exe"];

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct EnrollmentGrant {
    pub(crate) install: [u8; 32],
    pub(crate) enrolled_generation: u64,
    pub(crate) profile_revision: u64,
    pub(crate) consent_generation: u64,
    pub(crate) focus_epoch: u64,
    pub(crate) expires_tick: u64,
}

impl EnrollmentGrant {
    fn current(self, tick: u64) -> bool {
        self.install != [0; 32] && self.enrolled_generation != 0 && self.profile_revision != 0
            && self.consent_generation != 0 && self.focus_epoch != 0 && tick < self.expires_tick
    }
}

// In-process ABI only, not the native enrollment wire and not persisted.
// The native endpoint independently corroborates every field against its
// already enrolled process plus the held staging catalogue and original cutoff.
#[repr(C)]
pub(crate) struct InstallFrame {
    pub(crate) abi_size: u32,
    pub(crate) protocol: u32,
    pub(crate) enrollment: EnrollmentGrant,
    pub(crate) repository_id: u64,
    pub(crate) release_id: u64,
    pub(crate) artifact_size: u64,
    pub(crate) catalog_sha256: [u8; 32],
    pub(crate) artifact_sha256: [u8; 32],
    pub(crate) source_commit: [u8; 20],
    pub(crate) tag: [u8; 64],
    pub(crate) track: u8,
    pub(crate) flavor: u8,
    pub(crate) reserved: [u8; 6],
}

unsafe extern "C" {
    fn ps_update_desktop_validate_frame(frame: *const InstallFrame) -> bool;
    fn ps_update_desktop_submit_held(endpoint: *mut c_void, frame: *const InstallFrame,
        borrowed: *const [std::os::windows::io::RawHandle; 5]) -> u32;
}

pub(crate) struct NativeManagedRoute {
    endpoint: NonNull<c_void>,
    send: unsafe extern "C" fn(*mut c_void, *const InstallFrame, *const [std::os::windows::io::RawHandle; 5]) -> u32,
    release: unsafe extern "C" fn(*mut c_void),
    grant: EnrollmentGrant,
    original: Option<crate::alerts::PreviewGuard>,
    used: bool,
}

// Exclusive endpoint and no simultaneous calls. The native factory must
// provide callbacks safe to move to one bounded worker.
unsafe impl Send for NativeManagedRoute {}

unsafe extern "system" { fn GetTickCount64() -> u64; }
pub(crate) fn tick() -> u64 { unsafe { GetTickCount64() } }

impl NativeManagedRoute {
    /// The concrete native endpoint, when minted by protected startup, owns
    /// the authenticated preceding Desktop and exact staged slot identities.
    /// The caller must pass an owned DesktopHeldSubmit allocation plus its
    /// matching release routine. No independently selected send callback.
    pub(crate) unsafe fn from_held_endpoint(endpoint: NonNull<c_void>,
        release: unsafe extern "C" fn(*mut c_void), grant: EnrollmentGrant) -> Self {
        unsafe { Self::from_authenticated_endpoint(endpoint, ps_update_desktop_submit_held, release, grant) }
    }
    /// Only the independently authenticated native launch factory may supply
    /// these values. Native endpoint ownership moves here once. Function table
    /// cannot be read from user settings, portable files, CLI or renderer.
    pub(crate) unsafe fn from_authenticated_endpoint(
        endpoint: NonNull<c_void>,
        send: unsafe extern "C" fn(*mut c_void, *const InstallFrame, *const [std::os::windows::io::RawHandle; 5]) -> u32,
        release: unsafe extern "C" fn(*mut c_void),
        grant: EnrollmentGrant,
    ) -> Self {
        Self { endpoint, send, release, grant, original: None, used: false }
    }

    // This consumes the only authorization-bearing submission. Caller must
    // run it in the bounded owner worker, not the UI/event pump.
    fn submit_once(&mut self, request: ManagedInstallRequest, native_tick: impl Fn() -> u64) -> Delivery {
        if self.used || !self.grant.current(native_tick())
            || !self.original.as_ref().is_some_and(|guard| guard())
            || !self.grant.current(native_tick()) { return Delivery::NotSent; }
        request.submit_once(&native_tick, |scope, _local_path, inventory, handles| {
            let Some(frame) = frame(self.grant, &scope, inventory) else { return Delivery::NotSent; };
            if !unsafe { ps_update_desktop_validate_frame(&frame) }
                || !self.original.as_ref().is_some_and(|guard| guard())
                || !frame.enrollment.current(native_tick()) { return Delivery::NotSent; }
            self.used = true;
            // Only native can report authenticated terminal acceptance.
            // An unknown result is never retried and keeps recovery evidence.
            match unsafe { (self.send)(self.endpoint.as_ptr(), &frame, &handles) } {
                0 => Delivery::NotSent,
                1 => Delivery::Rejected,
                3 => Delivery::Accepted,
                _ => Delivery::Uncertain,
            }
        })
    }
}

impl Drop for NativeManagedRoute {
    fn drop(&mut self) { unsafe { (self.release)(self.endpoint.as_ptr()); } }
}

#[derive(Default)]
pub(crate) struct ManagedLauncher {
    endpoint: Option<NativeManagedRoute>,
    completion: Option<std::sync::mpsc::Receiver<Delivery>>,
    quit: Option<std::sync::mpsc::Receiver<crate::app_update_policy::ManagedRetirement>>,
    quit_owner: Option<(u64, crate::alerts::PreviewGuard)>,
    quit_armed: bool,
    used: bool,
}

impl ManagedLauncher {
    pub(crate) fn attach_once(&mut self, endpoint: NativeManagedRoute) -> bool {
        if self.used || self.endpoint.is_some() || !endpoint.grant.current(tick()) { return false; }
        self.endpoint = Some(endpoint);
        true
    }

    pub(crate) fn available(&self) -> bool {
        !self.used && self.endpoint.as_ref().is_some_and(|route| route.grant.current(tick()))
    }
    pub(crate) fn take_retirement(&mut self) -> Option<crate::app_update_policy::ManagedRetirement> {
        // No timer/worker in the owner. The exact native bounded waiter
        // wakes the normal owner pump after emitting a single request.
        if !self.quit_armed { return None; }
        let request = self.quit.as_ref()?.try_recv().ok()?;
        self.quit = None;
        let (cutoff, original) = self.quit_owner.take()?;
        request.retained_by(cutoff, original)
    }


    pub(crate) fn dispatch(&mut self, request: ManagedInstallRequest, wake: impl FnOnce() + Send + 'static) -> bool {
        if !self.available() { return false; }
        let mut remote = self.endpoint.take().expect("exact admitted endpoint");
        self.used = true;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if std::thread::Builder::new().name("PresSense managed update handoff".into()).spawn(move || {
            let result = remote.submit_once(request, tick);
            drop(remote);
            let _ = tx.send(result);
            wake();
        }).is_err() { return false; }
        self.completion = Some(rx);
        true
    }

    pub(crate) fn dispatch_reviewed(&mut self, handoff: ManagedHandoff, parent: std::path::PathBuf,
        wake: impl FnOnce() + Send + 'static) -> bool {
        if !self.available() { return false; }
        let mut remote = self.endpoint.take().expect("exact admitted endpoint");
        self.used = true;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if std::thread::Builder::new().name("PresSense managed update handoff".into()).spawn(move || {
            let delivery = match handoff.prepare_launcher_request(&parent, tick) {
                Ok(request) => remote.submit_once(request, tick),
                Err(_) => Delivery::NotSent,
            };
            drop(remote);
            let _ = tx.send(delivery);
            wake();
        }).is_err() { return false; }
        self.completion = Some(rx);
        true
    }

    pub(crate) fn completed(&mut self) -> Option<Delivery> {
        use std::sync::mpsc::TryRecvError;
        let result = match self.completion.as_ref()?.try_recv() {
            Ok(result) => {
                self.quit_armed = matches!(result, Delivery::Uncertain | Delivery::Accepted);
                result
            }
            Err(TryRecvError::Disconnected) => Delivery::Uncertain,
            Err(TryRecvError::Empty) => return None,
        };
        if !self.quit_armed { self.quit = None; self.quit_owner = None; }
        self.completion = None;
        Some(result)
    }
}

pub(crate) struct ManagedCheckScope {
    allowed: crate::alerts::PreviewGuard,
    deadline: std::time::Instant,
}

impl ManagedCheckScope {
    pub(crate) fn deadline(&self) -> std::time::Instant { self.deadline }
    #[cfg(test)]
    pub(crate) fn fixture(allowed: crate::alerts::PreviewGuard, deadline: std::time::Instant) -> Self {
        Self { allowed, deadline }
    }
    pub(crate) fn current(&self) -> bool {
        std::time::Instant::now() < self.deadline && (self.allowed)()
            && std::time::Instant::now() < self.deadline
    }
    pub(crate) fn guard(&self) -> crate::alerts::PreviewGuard {
        let deadline = self.deadline;
        let allowed = self.allowed.clone();
        std::sync::Arc::new(move || std::time::Instant::now() < deadline
            && allowed() && std::time::Instant::now() < deadline)
    }
}

pub(crate) enum ManagedCheckResult { Current, ListedOnly, Failed, Ready(ManagedReviewPane) }

pub(crate) type RunCheck = Box<dyn FnOnce(ManagedCheckScope) -> ManagedCheckResult + Send>;
pub(crate) type CheckFactory = Box<dyn FnMut(Channel) -> Option<(crate::alerts::PreviewGuard, RunCheck)> + Send>;

// The native startup adapter supplies a single owner-bound package. No
// unrelated verifier callback can be bound separately to an install endpoint.
pub(crate) struct ManagedOwnerAdmission {
    route: NativeManagedRoute,
    check: CheckFactory,
    original: crate::alerts::PreviewGuard,
    startup_binding: Option<EnabledStartupBinding>,
    quit: Option<std::sync::mpsc::Receiver<crate::app_update_policy::ManagedRetirement>>,
}

impl ManagedOwnerAdmission {
    /// Only the process-bound factory may associate these two capabilities;
    /// its original guard must revoke on lease loss and match the route.
    #[cfg(test)]
    pub(crate) unsafe fn from_protected_startup(
        route: NativeManagedRoute, check: CheckFactory, original: crate::alerts::PreviewGuard,
    ) -> Self {
        Self { route, check, original, startup_binding: None, quit: None }
    }

    /// The native provider supplies the canonical pinned profile path and the
    /// exact role/installation/transaction scope from the same held owner as
    /// this endpoint and its Check factory. Its guard retains the native pins.
    pub(crate) unsafe fn from_protected_startup_bound(
        route: NativeManagedRoute, original: crate::alerts::PreviewGuard,
        canonical_profile: std::path::PathBuf, startup_scope: EnabledStartupScope,
        quit: std::sync::mpsc::Receiver<crate::app_update_policy::ManagedRetirement>,
        installed: semver::Version, protected_parent: std::path::PathBuf,
        companions: impl FnMut(Channel) -> Option<(crate::alerts::PreviewGuard,
            Box<dyn crate::app_update_policy::enrolled_check::CompanionSet + Send>)> + Send + 'static,
    ) -> Option<Self> {
        if !protected_parent.is_absolute() { return None; }
        // Use the same guarded Check implementation as the enrolled owner.
        // An arbitrary CheckFactory (or listing-only transport) must not be
        // supplied as independent evidence at the protected startup boundary.
        let check = crate::app_update_policy::enrolled_check::owner_check_factory(
            installed, startup_scope.install, protected_parent, companions);
        Self::bind_startup(route, check, original, canonical_profile, startup_scope, quit)
    }

    fn bind_startup(
        route: NativeManagedRoute, check: CheckFactory, original: crate::alerts::PreviewGuard,
        canonical_profile: std::path::PathBuf, startup_scope: EnabledStartupScope,
        quit: std::sync::mpsc::Receiver<crate::app_update_policy::ManagedRetirement>,
    ) -> Option<Self> {
        if !canonical_profile.is_absolute() || route.grant.install != startup_scope.install {
            return None;
        }
        Some(Self { route, check, original, startup_binding: Some(EnabledStartupBinding {
            canonical_profile, scope: startup_scope,
        }), quit: Some(quit) })
    }

    fn matches_startup(&self, profile: &std::path::Path, exact: &EnabledStartupScope) -> bool {
        let grant = self.route.grant;
        self.startup_binding.as_ref().is_some_and(|bound| bound.matches(profile, exact))
            && exact.install == grant.install && exact.consent == grant.consent_generation
            && self.quit.is_some() && grant.current(tick())
    }

    fn attach(self, launch: &mut ManagedLauncher, checks: &mut ManagedChecks) -> bool {
        if launch.used || launch.endpoint.is_some() || launch.completion.is_some()
            || checks.factory.is_some() || checks.active.is_some()
            || !self.route.grant.current(tick()) || !(self.original)()
            || !self.route.grant.current(tick()) { return false; }
        let Self { mut route, mut check, original, startup_binding: _, quit } = self;
        let quit_owner = quit.as_ref().map(|_| (route.grant.expires_tick, original.clone()));
        route.original = Some(original.clone());
        checks.factory = Some(Box::new(move |channel| {
            if !original() { return None; }
            let (scoped, actual) = check(channel)?;
            if !original() { return None; }
            let original = original.clone();
            let combined: crate::alerts::PreviewGuard = std::sync::Arc::new(move ||
                original() && scoped() && original());
            Some((combined, actual))
        }));
        launch.endpoint = Some(route);
        launch.quit = quit;
        launch.quit_owner = quit_owner;
        true
    }
}
struct ActiveManagedCheck {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    original: crate::alerts::PreviewGuard,
    end: std::sync::mpsc::Receiver<ManagedCheckResult>,
}

#[derive(Default)]
pub(crate) struct ManagedChecks {
    factory: Option<CheckFactory>,
    active: Option<ActiveManagedCheck>,
}

impl ManagedChecks {
    // Only the locally enrolled owner can attach a check producer. Its
    // result must use the verified Owner and held stage, not listing metadata.
    pub(crate) fn attach_once(&mut self, factory: CheckFactory) -> bool {
        if self.factory.is_some() || self.active.is_some() { return false; }
        self.factory = Some(factory);
        true
    }

    pub(crate) fn available(&self) -> bool { self.factory.is_some() }
    pub(crate) fn busy(&self) -> bool { self.active.is_some() }

    pub(crate) fn cancel(&mut self) {
        if let Some(active) = &self.active {
            active.stop.store(true, std::sync::atomic::Ordering::Release);
        }
    }

    pub(crate) fn begin(&mut self, channel: Channel, wake: impl FnOnce() + Send + 'static) -> bool {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        if self.active.is_some() { return false; }
        let Some((native_scope, work)) = self.factory.as_mut().and_then(|factory| factory(channel)) else { return false; };
        if !native_scope() { return false; }
        let stop = Arc::new(AtomicBool::new(false));
        let allowed = {
            let stop = stop.clone();
            Arc::new(move || !stop.load(Ordering::Acquire) && native_scope() && !stop.load(Ordering::Acquire))
        };
        // One checkout deadline covers discovery/authentication/artifact
        // verification; its future staged review has its separately signed
        // shorter original owner/offer deadline, never a renewed request.
        let scope = ManagedCheckScope { allowed: allowed.clone(),
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(120) };
        let original = scope.guard();
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        if std::thread::Builder::new().name("PresSense verified update check".into()).spawn(move || {
            let result = if scope.current() { work(scope) } else { ManagedCheckResult::Failed };
            let _ = send.send(result);
            wake();
        }).is_err() { return false; }
        self.active = Some(ActiveManagedCheck { stop, original, end: receive });
        true
    }

    pub(crate) fn take(&mut self) -> Option<ManagedCheckResult> {
        use std::sync::mpsc::TryRecvError;
        let active = self.active.as_ref()?;
        let result = match active.end.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => ManagedCheckResult::Failed,
            Err(TryRecvError::Empty) => return None,
        };
        let live = (active.original)();
        self.active = None;
        live.then_some(result)
    }
}

impl Drop for ManagedChecks {
    fn drop(&mut self) { self.cancel(); }
}

pub(crate) struct ManagedReviewPane {
    owner: Owner,
    staged: Job,
    enrolled_parent: std::path::PathBuf,
    guard: crate::alerts::PreviewGuard,
    details_open: bool,
}

impl ManagedReviewPane {
    pub(crate) fn new(owner: Owner, staged: Job, enrolled_parent: std::path::PathBuf,
        guard: crate::alerts::PreviewGuard) -> Option<Self> {
        if !guard() || owner.managed_review_release(&staged, tick()).is_none() { return None; }
        Some(Self { owner, staged, enrolled_parent, guard, details_open: false })
    }

    pub(crate) fn current(&self) -> bool {
        (self.guard)() && self.owner.managed_review_release(&self.staged, tick()).is_some()
    }

    pub(crate) fn draw(&mut self, ui: &mut eframe::egui::Ui)
        -> Option<(ManagedHandoff, std::path::PathBuf)> {
        if !self.current() { return None; }
        let exact = self.owner.managed_review_release(&self.staged, tick())?.clone();
        ui.label(format!("Verified managed package: {}", exact.version));
        crate::app_update_view::exact_release_link(ui,Some(&exact.version.to_string()));
        if !self.details_open {
            self.details_open = ui.button("Review update").clicked();
            return None;
        }
        ui.label("PresSense will close, finish restoring its effects, and restart only after the launcher verifies the replacement. Your profile stays in place.");
        let mut confirmed = false;
        ui.horizontal_wrapped(|ui| {
            if ui.button("Cancel").clicked() { self.details_open = false; }
            if ui.button("Install and restart").clicked() { confirmed = true; }
        });
        if !confirmed || !self.details_open || !(self.guard)() { return None; }
        self.owner.consume_managed_review(&self.staged, tick(), self.guard.clone(), |visible| *visible == exact)
            .map(|handoff| (handoff, self.enrolled_parent.clone()))
    }
}

fn frame(grant: EnrollmentGrant, scope: &ManagedInstallScope<'_>, inventory: &[(&str, [u8; 32])])
    -> Option<InstallFrame> {
    if scope.install != grant.install || !scope.channel.allows(&scope.release.version)
        || scope.repository_id == 0 || scope.release_id == 0
        || scope.release.target != Target::WindowsX64ManagedV1 || scope.release.size == 0
        || !scope.release.version.build.is_empty() || inventory.len() != ROLE_NAMES.len()
        || scope.release.asset != scope.release.target.asset(&scope.release.version)
    { return None; }
    // Preserve the original independent native grant exactly. The verified
    // offer (same GetTickCount64 clock) must cover its entire lifetime.
    if grant.expires_tick > scope.until_ms { return None; }
    let mut catalog = Sha256::new();
    catalog.update(b"PS-MANAGED-CATALOG-v1\0");
    for role in ROLE_NAMES {
        let mut rows = inventory.iter().filter(|(name, _)| *name == role);
        let (_, digest) = rows.next()?;
        if rows.next().is_some() || *digest == [0; 32] { return None; }
        catalog.update(digest);
    }
    let canonical = format!("v{}", scope.release.version);
    if canonical.len() >= 64 { return None; }
    let mut tag = [0; 64];
    tag[..canonical.len()].copy_from_slice(canonical.as_bytes());
    Some(InstallFrame {
        abi_size: u32::try_from(std::mem::size_of::<InstallFrame>()).ok()?,
        protocol: 1, enrollment: grant, repository_id: scope.repository_id, release_id: scope.release_id,
        artifact_size: scope.release.size, catalog_sha256: catalog.finalize().into(),
        artifact_sha256: hex::decode(&scope.release.sha256).ok()?.try_into().ok()?,
        source_commit: hex::decode(scope.source_commit).ok()?.try_into().ok()?, tag,
        track: match scope.channel { Channel::Stable => 0, Channel::Beta => 1, Channel::Alpha => 2 },
        flavor: 1, reserved: [0; 6],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_update_policy::Release;

    #[test]
    fn app_update_managed_check_cancel_keeps_exact_worker_reserved_until_retirement() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc};
        use std::time::{Duration, Instant};
        let stop_scope = Arc::new(AtomicBool::new(true));
        let (entered, active) = mpsc::sync_channel(0);
        let (finish, release) = mpsc::sync_channel(0);
        let (woken, done) = mpsc::sync_channel(1);
        let mut lane = ManagedChecks::default();
        assert!(!lane.available() && !lane.begin(Channel::Beta, || panic!("default must not start")));
        let scope = stop_scope.clone();
        let mut work = Some(Box::new(move |proof: ManagedCheckScope| {
            entered.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(3)).unwrap();
            assert!(!proof.current());
            ManagedCheckResult::ListedOnly
        }) as RunCheck);
        assert!(lane.attach_once(Box::new(move |requested| {
            assert_eq!(requested, Channel::Beta);
            let scope = scope.clone();
            Some((Arc::new(move || scope.load(Ordering::Acquire)), work.take()?))
        })));
        assert!(lane.begin(Channel::Beta, move || { let _ = woken.send(()); }));
        active.recv_timeout(Duration::from_secs(3)).unwrap();
        stop_scope.store(false, Ordering::Release);
        lane.cancel();
        stop_scope.store(true, Ordering::Release);
        assert!(lane.busy() && !lane.begin(Channel::Stable, || panic!("old worker retained")));
        finish.send(()).unwrap();
        done.recv_timeout(Duration::from_secs(3)).unwrap();
        let until = Instant::now() + Duration::from_secs(1);
        while lane.busy() && Instant::now() < until {
            assert!(lane.take().is_none());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!lane.busy());
    }

    #[test]
    fn app_update_managed_native_frame_exact_no_paths_no_fallback() {
        let grant = EnrollmentGrant { install: [7; 32], enrolled_generation: 2, profile_revision: 3,
            consent_generation: 4, focus_epoch: 5, expires_tick: 650 };
        let target = Target::WindowsX64ManagedV1;
        let version = "0.2.0-beta.1".parse().unwrap();
        let release = Release { asset: target.asset(&version), version, target, size: 123, sha256: "ab".repeat(32) };
        let mut scope = ManagedInstallScope { install: [7; 32], repository_id: 1480203745, release_id: 9,
            channel: Channel::Beta, until_ms: 650, release: &release, source_commit: "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1" };
        let mut images = ROLE_NAMES.map(|n| (n, [1; 32]));
        let packed = frame(grant, &scope, &images).unwrap();
        assert!(!ManagedLauncher::default().available());
        assert_eq!(packed.abi_size, 264);
        assert!(unsafe { ps_update_desktop_validate_frame(&packed) });
        let mut bad = packed;
        bad.reserved[5] = 1;
        assert!(!unsafe { ps_update_desktop_validate_frame(&bad) });
        let packed = frame(grant, &scope, &images).unwrap();
        assert_eq!(packed.artifact_sha256, [0xab; 32]);
        assert_eq!(packed.release_id, 9);
        assert_eq!(packed.source_commit, [0xa1; 20]);
        assert_eq!(&packed.tag[..13], b"v0.2.0-beta.1");
        assert!(grant.current(649) && !grant.current(650));
        scope.until_ms = 649;
        assert!(frame(grant, &scope, &images).is_none());
        scope.until_ms = 650;
        scope.channel = Channel::Stable;
        assert!(frame(grant, &scope, &images).is_none());
        scope.channel = Channel::Beta;
        images[0] = images[1];
        assert!(frame(grant, &scope, &images).is_none());
    }
}

#[cfg(test)]
#[test]
fn app_update_protected_startup_attaches_only_one_complete_owner_pair() {
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    unsafe extern "C" fn send(_: *mut c_void, _: *const InstallFrame, _: *const [std::os::windows::io::RawHandle; 5]) -> u32 { 0 }
    unsafe extern "C" fn release(_: *mut c_void) {}
    let live = Arc::new(AtomicBool::new(false));
    let admission = || {
        let original = live.clone();
        let grant = EnrollmentGrant {
            install: [1; 32], enrolled_generation: 2, profile_revision: 3,
            consent_generation: 4, focus_epoch: 5, expires_tick: tick() + 10_000,
        };
        let route = unsafe { NativeManagedRoute::from_authenticated_endpoint(
            NonNull::dangling(), send, release, grant) };
        let check: CheckFactory = Box::new(|_| {
            let current: crate::alerts::PreviewGuard = Arc::new(|| true);
            Some((current, Box::new(|_| ManagedCheckResult::Current)))
        });
        unsafe { ManagedOwnerAdmission::from_protected_startup(route, check,
            Arc::new(move || original.load(Ordering::Acquire))) }
    };
    let mut launcher = ManagedLauncher::default();
    let mut checks = ManagedChecks::default();
    assert!(!admission().attach(&mut launcher, &mut checks));
    assert!(!launcher.available() && !checks.available());
    live.store(true, Ordering::Release);
    assert!(admission().attach(&mut launcher, &mut checks));
    assert!(launcher.available() && checks.available());
    assert!(!admission().attach(&mut launcher, &mut checks));
    live.store(false, Ordering::Release);
    assert!(!checks.begin(Channel::Beta, || {}));
}

// Outer startup receipt exists only after the inherited, exact managed owner
// is positively enabled. A parked candidate must NOT call the regular owner.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct EnabledStartupScope {
    install: [u8; 32],
    slot: [u8; 32],
    build: [u8; 32],
    profile: [u8; 32],
    consent: u64,
}

struct EnabledStartupBinding {
    canonical_profile: std::path::PathBuf,
    scope: EnabledStartupScope,
}

impl EnabledStartupBinding {
    fn matches(&self, profile: &std::path::Path, exact: &EnabledStartupScope) -> bool {
        self.canonical_profile == profile && self.scope == *exact
    }
}

// Private consumer of the native one-use holder ABI. The token is never
// exposed or shared across threads, and the view cannot construct a holder.
mod native_owner {
    use super::{tick, EnabledStartupScope, NonNull, c_void};
    use std::{ffi::OsString, marker::PhantomData, os::windows::ffi::OsStringExt, path::PathBuf, rc::Rc};

    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct OwnerView {
        ready: EnabledStartupScope,
        enrolled_generation: u64,
        original_cutoff: u64,
    }
    const _: () = assert!(std::mem::size_of::<OwnerView>() == 152);
    const _: () = assert!(std::mem::offset_of!(OwnerView, enrolled_generation) == 136);

    unsafe extern "C" {
        fn ps_update_desktop_acquire_owner() -> *mut c_void;
        fn ps_update_desktop_release_owner(owner: *mut c_void);
        fn ps_update_desktop_owner_read(owner: *mut c_void, view: *mut OwnerView) -> bool;
        fn ps_update_desktop_owner_current(owner: *mut c_void) -> bool;
        fn ps_update_desktop_owner_profile(owner: *mut c_void, out: *mut u16, capacity: u32) -> u32;
    }

    struct Owner {
        native: NonNull<c_void>,
        startup_thread_only: PhantomData<Rc<()>>,
    }
    impl Drop for Owner {
        fn drop(&mut self) {
            unsafe { ps_update_desktop_release_owner(self.native.as_ptr()); }
        }
    }

    impl Owner {
        fn view(&self) -> Option<OwnerView> {
            let mut out = std::mem::MaybeUninit::uninit();
            if !unsafe { ps_update_desktop_owner_read(self.native.as_ptr(), out.as_mut_ptr()) } {
                return None;
            }
            Some(unsafe { out.assume_init() })
        }

        fn inspect(&self) -> Option<(OwnerView, PathBuf)> {
            let first = self.view()?;
            let fresh = || tick() < first.original_cutoff
                && unsafe { ps_update_desktop_owner_current(self.native.as_ptr()) }
                && tick() < first.original_cutoff;
            if first.enrolled_generation == 0 || first.ready.install == [0;32]
                || first.ready.slot == [0;32] || first.ready.build == [0;32]
                || first.ready.profile == [0;32] || first.ready.consent == 0 || !fresh() {
                return None;
            }
            let mut wide = vec![0u16; 32768];
            let len = unsafe {
                ps_update_desktop_owner_profile(self.native.as_ptr(), wide.as_mut_ptr(), wide.len() as u32)
            };
            let profile = decode_profile(&wide, len)?;
            (fresh() && self.view() == Some(first) && fresh()).then_some((first, profile))
        }
    }

    fn decode_profile(wide: &[u16], len: u32) -> Option<PathBuf> {
        let length = usize::try_from(len).ok()?;
        if length == 0 || wide.len() > 32768 || wide.get(length) != Some(&0) { return None; }
        let units = wide.get(..length)?;
        if units.contains(&0) { return None; }
        let path = PathBuf::from(OsString::from_wide(units));
        path.is_absolute().then_some(path)
    }

    pub(super) enum Ingress { Absent, Refused }

    pub(super) fn take_before_startup() -> Ingress {
        let Some(native) = NonNull::new(unsafe { ps_update_desktop_acquire_owner() }) else {
            return Ingress::Absent;
        };
        let owner = Owner { native, startup_thread_only: PhantomData };
        if owner.inspect().is_none() { return Ingress::Refused; }
        // A live holder and its view are not enough. This ABI cannot export
        // an authorized staged Submit factory or the same owner's actual
        // commissioned Check route, so refuse and release before Enable.
        // Do not import or consume Enable/Ack while these are absent.
        Ingress::Refused
    }

    #[test]
    fn app_update_native_holder_profile_projection_is_bounded_absolute_and_terminated() {
        let encode = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<_>>();
        let path = encode(r"C:\held-profile");
        assert!(decode_profile(&path, path.len() as u32 - 1).is_some());
        assert!(decode_profile(&path, path.len() as u32).is_none());
        assert!(decode_profile(&path, 0).is_none());
        assert!(decode_profile(&path, 2).is_none());
        let relative = encode("relative");
        assert!(decode_profile(&relative, relative.len() as u32 - 1).is_none());
        let embedded = encode("C:\\canonical\0spoof");
        assert!(decode_profile(&embedded, embedded.len() as u32 - 1).is_none());
    }
}

type EnableCurrent = unsafe extern "C" fn(*mut c_void) -> bool;
unsafe extern "C" {
    fn ps_update_desktop_consume_enable(proof: *mut c_void, exact: *const EnabledStartupScope,
        current: Option<EnableCurrent>, context: *mut c_void) -> bool;
}
const _: () = assert!(std::mem::size_of::<EnabledStartupScope>() == 136);
pub(crate) struct ManagedOwnerStartup {
    profile: std::path::PathBuf,
    admission: ManagedOwnerAdmission,
}

#[derive(Default)]
struct ProtectedStartupSlot(std::sync::OnceLock<std::sync::Mutex<Option<ManagedOwnerStartup>>>);

impl ProtectedStartupSlot {
    fn publish(&self, startup: ManagedOwnerStartup) -> bool {
        startup.current() && self.0.set(std::sync::Mutex::new(Some(startup))).is_ok()
    }

    fn take(&self) -> Option<ManagedOwnerStartup> {
        // An unprovisioned startup is terminal; no later arrival can acquire
        // this same Desktop process.
        let selected = self.0.get_or_init(|| std::sync::Mutex::new(None)).lock().ok()?.take()?;
        selected.current().then_some(selected)
    }
}

static PROTECTED_STARTUP: ProtectedStartupSlot =
    ProtectedStartupSlot(std::sync::OnceLock::new());

// Private startup-thread receiver. The original admission guard retains
// the native context, proof, image pins and exact writer lease throughout.
pub(crate) struct ProtectedDesktopIngress {
    native: NonNull<c_void>,
    exact: EnabledStartupScope,
    current: EnableCurrent,
    context: *mut c_void,
    profile: std::path::PathBuf,
    admission: ManagedOwnerAdmission,
}

std::thread_local! {
    static DESKTOP_INGRESS: std::cell::RefCell<Option<Option<ProtectedDesktopIngress>>> =
        const { std::cell::RefCell::new(None) };
}

impl ProtectedDesktopIngress {
    /// Only the authenticated native receiver may furnish this receipt.
    /// The admission must own the proof and context through its guard;
    /// Check, Quit and the profile must come from that same native owner.
    pub(crate) unsafe fn offer_once(
        native: NonNull<c_void>, exact: EnabledStartupScope, current: EnableCurrent,
        context: *mut c_void, profile: std::path::PathBuf, admission: ManagedOwnerAdmission,
    ) -> bool {
        // Pure validation only. Calling the external guard here would let
        // a duplicate or terminal offer reenter before checking this slot.
        if !admission.matches_startup(&profile, &exact) { return false; }
        DESKTOP_INGRESS.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.is_some() { return false; }
            *slot = Some(Some(Self { native, exact, current, context, profile, admission }));
            true
        })
    }

    fn publish_before_acquire() {
        // Reserve terminal state before entering any native callback.
        let offered = DESKTOP_INGRESS.with(|slot| slot.replace(Some(None)).flatten());
        let Some(Self { native, exact, current, context, profile, admission }) = offered else { return; };
        if let Some(startup) = unsafe {
            ManagedOwnerStartup::from_enabled_native(native, &exact, current, context, profile, admission)
        } {
            startup.publish_for_protected_entry();
        }
    }
}

impl ManagedOwnerStartup {
    pub(crate) fn enter_protected() -> Option<Self> {
        // A peek/receipt is never a fallback authority. Both native denial
        // states are terminal until the protected same-holder service
        // factory can construct a complete Rust startup offer.
        match native_owner::take_before_startup() {
            native_owner::Ingress::Absent | native_owner::Ingress::Refused => {
                DESKTOP_INGRESS.with(|slot| drop(slot.replace(Some(None))));
                None
            }
        }
    }
    /// Called only by the compiled protected startup provider. It must
    /// retain the exact native issuer/owner/profile writer pins while
    /// transferring the private proof and verify the absolute profile
    /// path against the same held identity before acquiring this bundle.
    unsafe fn from_enabled_native(
        native: NonNull<c_void>, exact: &EnabledStartupScope, current: EnableCurrent,
        context: *mut c_void, profile: std::path::PathBuf, admission: ManagedOwnerAdmission,
    ) -> Option<Self> {
        if !admission.matches_startup(&profile, exact) || !(admission.original)()
            || !admission.matches_startup(&profile, exact) { return None; }
        if !unsafe { ps_update_desktop_consume_enable(native.as_ptr(), exact, Some(current), context) }
            || !(admission.original)() { return None; }
        let startup = Self { profile, admission };
        startup.current().then_some(startup)
    }

    // Only an already constructed native-enabled and paired startup bundle
    // may enter. Invocation mode/environment/paths are never authority.
    fn publish_for_protected_entry(self) -> bool {
        PROTECTED_STARTUP.publish(self)
    }

    pub(crate) fn acquire() -> Option<Self> {
        PROTECTED_STARTUP.take()
    }

    pub(crate) fn profile(&self) -> &std::path::Path { &self.profile }

    pub(crate) fn attach_owner(self, launch: &mut ManagedLauncher, checks: &mut ManagedChecks) -> bool {
        self.current() && self.admission.attach(launch, checks)
    }

    pub(crate) fn current(&self) -> bool {
        self.profile.is_absolute() && self.admission.route.grant.current(tick())
            && (self.admission.original)() && self.admission.route.grant.current(tick())
    }
}

#[cfg(test)]
#[test]
fn app_update_linked_native_submit_refuses_unowned_endpoint_and_handles() {
    // Calls the real production-linked C++ bridge, not a fake Rust callback.
    assert_eq!(unsafe { ps_update_desktop_submit_held(
        std::ptr::null_mut(), std::ptr::null(), std::ptr::null(),
    ) }, 0);
}

#[cfg(test)]
#[test]
fn app_update_linked_native_enable_requires_exact_owned_proof() {
    assert!(!unsafe { ps_update_desktop_consume_enable(
        std::ptr::null_mut(), std::ptr::null(), None, std::ptr::null_mut(),
    ) });
}

#[cfg(test)]
#[test]
fn app_update_managed_startup_binds_every_enable_field_and_profile_path() {
    use std::path::{Path, PathBuf};
    let exact = EnabledStartupScope {
        install: [1; 32], slot: [2; 32], build: [3; 32], profile: [4; 32], consent: 5,
    };
    let binding = EnabledStartupBinding {
        canonical_profile: PathBuf::from(r"C:\bound-profile"), scope: exact,
    };
    assert!(binding.matches(Path::new(r"C:\bound-profile"), &exact));
    assert!(!binding.matches(Path::new(r"C:\another-profile"), &exact));
    for changed in [
        EnabledStartupScope { install: [9; 32], ..exact },
        EnabledStartupScope { slot: [9; 32], ..exact },
        EnabledStartupScope { build: [9; 32], ..exact },
        EnabledStartupScope { profile: [9; 32], ..exact },
        EnabledStartupScope { consent: 9, ..exact },
    ] {
        assert!(!binding.matches(Path::new(r"C:\bound-profile"), &changed));
    }
}

#[cfg(test)]
#[test]
fn app_update_native_quit_feed_never_renews_original_expiry() {
    use crate::app_update_policy::ManagedRetirement;
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc};
    let live = Arc::new(AtomicBool::new(true));
    let observed = live.clone();
    let guard: crate::alerts::PreviewGuard = Arc::new(move || observed.load(Ordering::Acquire));
    assert!(unsafe { ManagedRetirement::from_native_request(tick(), guard.clone(), || {}) }.is_none());
    let cutoff = tick() + 2_000;
    let valid = unsafe { ManagedRetirement::from_native_request(cutoff, guard.clone(), || {}) }
        .expect("test fixture retains original deadline");
    let (send, receive) = mpsc::sync_channel(1);
    send.send(valid).unwrap();
    let mut launcher = ManagedLauncher { quit: Some(receive), quit_owner: Some((cutoff, guard)),
        ..ManagedLauncher::default() };
    assert!(launcher.take_retirement().is_none());
    launcher.used = true;
    assert!(launcher.take_retirement().is_none()); // Starting a worker is not enough.
    let (send, receive) = mpsc::sync_channel(1);
    send.send(Delivery::Uncertain).unwrap();
    launcher.completion = Some(receive);
    assert_eq!(launcher.completed(), Some(Delivery::Uncertain));
    live.store(false, Ordering::Release);
    assert!(launcher.take_retirement().is_none());
    assert!(launcher.quit.is_none());
}

#[cfg(test)]
#[test]
fn app_update_protected_entry_is_single_use_and_cannot_revive() {
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    unsafe extern "C" fn send(_: *mut c_void, _: *const InstallFrame,
        _: *const [std::os::windows::io::RawHandle; 5]) -> u32 { 0 }
    unsafe extern "C" fn release(_: *mut c_void) {}
    let active = Arc::new(AtomicBool::new(true));
    let fixture = || {
        let grant = EnrollmentGrant {
            install: [1; 32], enrolled_generation: 2, profile_revision: 3,
            consent_generation: 4, focus_epoch: 5, expires_tick: tick() + 10_000,
        };
        let route = unsafe { NativeManagedRoute::from_authenticated_endpoint(
            NonNull::dangling(), send, release, grant) };
        let signal = active.clone();
        ManagedOwnerStartup {
            profile: std::path::PathBuf::from(r"C:\isolated-owner-fixture"),
            admission: unsafe { ManagedOwnerAdmission::from_protected_startup(
                route, Box::new(|_| None), Arc::new(move || signal.load(Ordering::Acquire)),
            ) },
        }
    };
    let unprovisioned = ProtectedStartupSlot::default();
    assert!(unprovisioned.take().is_none());
    assert!(!unprovisioned.publish(fixture()));
    let provisioned = ProtectedStartupSlot::default();
    assert!(provisioned.publish(fixture()));
    assert!(!provisioned.publish(fixture()));
    assert!(provisioned.take().is_some());
    assert!(provisioned.take().is_none());
    let revoked = ProtectedStartupSlot::default();
    assert!(revoked.publish(fixture()));
    active.store(false, Ordering::Release);
    assert!(revoked.take().is_none());
    active.store(true, Ordering::Release);
    assert!(revoked.take().is_none());
}

#[cfg(test)]
pub(crate) fn fixture_draw_managed_acceptance(pane: &mut ManagedReviewPane)
    -> (ManagedHandoff, std::path::PathBuf) {
    use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput, Rect};
    let ctx = egui::Context::default();
    let mut render = |events| {
        let mut accepted = None;
        let paint = ctx.run(RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(640., 400.))),
            events, ..Default::default()
        }, |ctx| { egui::CentralPanel::default().show(ctx, |ui| accepted = pane.draw(ui)); });
        (paint, accepted)
    };
    let mut accepted = None;
    for label in ["Review update", "Install and restart"] {
        let (frame, before) = render(vec![]);
        assert!(before.is_none());
        let click = frame.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label =>
                Some(text.pos + text.galley.size() * 0.5),
            _ => None,
        }).expect("rendered exact managed review action");
        render(vec![Event::PointerMoved(click)]);
        for pressed in [true, false] {
            let (_, result) = render(vec![Event::PointerMoved(click), Event::PointerButton {
                pos: click, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }]);
            accepted = result.or(accepted);
        }
    }
    accepted.expect("actual Review and explicit Install confirmation")
}

#[cfg(test)]
pub(crate) fn fixture_launcher_quit_endpoint()
    -> (ManagedLauncher, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use crate::app_update_policy::ManagedRetirement;
    use std::sync::{Arc, mpsc, atomic::{AtomicUsize, Ordering}};
    struct DisposableEndpoint {
        quit: mpsc::SyncSender<ManagedRetirement>,
        acknowledged: Arc<AtomicUsize>,
    }
    unsafe extern "C" fn send(raw: *mut c_void, frame: *const InstallFrame,
        handles: *const [std::os::windows::io::RawHandle; 5]) -> u32 {
        let (Some(endpoint), Some(exact), Some(files)) = (unsafe {
            (raw.cast::<DisposableEndpoint>().as_ref(), frame.as_ref(), handles.as_ref())
        }) else { return 0; };
        // Synthetic delivery/ACK in this fixture only. The five actual held
        // objects must have crossed the same production Rust callback shape.
        if exact.release_id != 42 || exact.enrollment.install != [1;32]
            || files.iter().any(|handle| handle.is_null()) { return 0; }
        let acknowledged = endpoint.acknowledged.clone();
        let Some(request) = (unsafe { ManagedRetirement::from_native_request(
            exact.enrollment.expires_tick, Arc::new(|| true), move || {
                acknowledged.fetch_add(1, Ordering::Release);
            },
        ) }) else { return 0; };
        if endpoint.quit.try_send(request).is_err() { return 0; }
        2 // Test preserves uncertain delivery, never claims installation.
    }
    unsafe extern "C" fn release(raw: *mut c_void) {
        if !raw.is_null() { unsafe { drop(Box::from_raw(raw.cast::<DisposableEndpoint>())) } }
    }
    let (send_quit, quit) = mpsc::sync_channel(1);
    let acknowledged = Arc::new(AtomicUsize::new(0));
    let endpoint = Box::new(DisposableEndpoint { quit: send_quit, acknowledged: acknowledged.clone() });
    let raw = NonNull::new(Box::into_raw(endpoint).cast()).expect("exact test endpoint");
    let grant = EnrollmentGrant {
        install: [1;32], enrolled_generation: 2, profile_revision: 3,
        consent_generation: 4, focus_epoch: 5, expires_tick: tick() + 3_500,
    };
    let mut route = unsafe { NativeManagedRoute::from_authenticated_endpoint(raw, send, release, grant) };
    route.original = Some(Arc::new(|| true));
    let quit_owner = route.original.clone().map(|original| (grant.expires_tick, original));
    (ManagedLauncher { endpoint: Some(route), quit: Some(quit), quit_owner,
        ..ManagedLauncher::default() }, acknowledged)
}

#[cfg(test)]
#[test]
fn app_update_desktop_ingress_requires_bound_owner_and_cannot_revive_absence() {
    use std::{path::PathBuf, sync::{Arc, mpsc}};
    unsafe extern "C" fn send(_: *mut c_void, _: *const InstallFrame,
        _: *const [std::os::windows::io::RawHandle; 5]) -> u32 { 0 }
    unsafe extern "C" fn release(_: *mut c_void) {}
    unsafe extern "C" fn denied(_: *mut c_void) -> bool { false }
    let exact = EnabledStartupScope {
        install: [1; 32], slot: [2; 32], build: [3; 32], profile: [4; 32], consent: 5,
    };
    let profile = PathBuf::from(r"C:\bound-profile");
    let admission = |expires_tick| {
        let grant = EnrollmentGrant { install: exact.install, enrolled_generation: 2,
            profile_revision: 3, consent_generation: exact.consent, focus_epoch: 1, expires_tick };
        let route = unsafe { NativeManagedRoute::from_authenticated_endpoint(
            NonNull::dangling(), send, release, grant) };
        unsafe { ManagedOwnerAdmission::from_protected_startup_bound(route,
            Arc::new(|| true), profile.clone(), exact, mpsc::channel().1,
            semver::Version::new(1, 0, 0), profile.clone(), |_| None).unwrap() }
    };
    let submit = |path: PathBuf, proof, expires| unsafe {
        ProtectedDesktopIngress::offer_once(NonNull::dangling(), proof, denied,
            std::ptr::null_mut(), path, admission(expires))
    };
    let future = tick() + 10_000;
    assert!(!submit(PathBuf::from(r"C:\other-profile"), exact, future));
    let wrong = EnabledStartupScope { consent: 6, ..exact };
    assert!(!submit(profile.clone(), wrong, future));
    assert!(!submit(profile.clone(), exact, tick()));
    ProtectedDesktopIngress::publish_before_acquire();
    assert!(!submit(profile.clone(), exact, future));
}

#[cfg(test)]
#[test]
fn app_update_desktop_ingress_defers_callbacks_until_closed() {
    use std::{path::PathBuf, sync::{Arc, mpsc, atomic::{AtomicUsize, Ordering}}};
    unsafe extern "C" fn send(_: *mut c_void, _: *const InstallFrame,
        _: *const [std::os::windows::io::RawHandle; 5]) -> u32 { 0 }
    unsafe extern "C" fn release(_: *mut c_void) {}
    unsafe extern "C" fn never_native(_: *mut c_void) -> bool {
        std::process::abort();
    }
    fn offer(guard: crate::alerts::PreviewGuard) -> bool {
        let exact = EnabledStartupScope {
            install: [1; 32], slot: [2; 32], build: [3; 32], profile: [4; 32], consent: 5,
        };
        let profile = PathBuf::from(r"C:\bound-profile");
        let grant = EnrollmentGrant { install: exact.install, enrolled_generation: 2,
            profile_revision: 3, consent_generation: exact.consent, focus_epoch: 1,
            expires_tick: tick() + 10_000 };
        let route = unsafe { NativeManagedRoute::from_authenticated_endpoint(
            NonNull::dangling(), send, release, grant) };
        let admission = unsafe { ManagedOwnerAdmission::from_protected_startup_bound(route,
            guard, profile.clone(), exact, mpsc::channel().1, semver::Version::new(1, 0, 0),
            profile.clone(), |_| None).unwrap() };
        unsafe { ProtectedDesktopIngress::offer_once(NonNull::dangling(), exact, never_native,
            std::ptr::null_mut(), profile, admission) }
    }
    let reject_calls = Arc::new(AtomicUsize::new(0));
    let rejected: crate::alerts::PreviewGuard = {
        let count = reject_calls.clone();
        Arc::new(move || { count.fetch_add(1, Ordering::Relaxed); false })
    };
    let after_absence = rejected.clone();
    std::thread::spawn(move || {
        ProtectedDesktopIngress::publish_before_acquire();
        assert!(!offer(after_absence));
    }).join().unwrap();

    let primary = Arc::new(AtomicUsize::new(0));
    let count = primary.clone();
    let reenter = rejected.clone();
    assert!(offer(Arc::new(move || {
        count.fetch_add(1, Ordering::Relaxed);
        assert!(!offer(reenter.clone()));
        ProtectedDesktopIngress::publish_before_acquire();
        false // stop before calling native for this no-effect test
    })));
    assert!(!offer(rejected));
    assert_eq!(primary.load(Ordering::Relaxed), 0);
    ProtectedDesktopIngress::publish_before_acquire();
    assert_eq!(primary.load(Ordering::Relaxed), 1);
    assert_eq!(reject_calls.load(Ordering::Relaxed), 0);
}

#[cfg(test)]
#[test]
fn app_update_native_quit_retains_original_owner_until_acknowledgment() {
    use crate::app_update_policy::ManagedRetirement;
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc};
    let owner_live = Arc::new(AtomicBool::new(true));
    let retained = Arc::downgrade(&owner_live);
    let writer_guard = owner_live.clone();
    let completed = Arc::new(AtomicBool::new(false));
    let acknowledgment = completed.clone();
    let cutoff = tick() + 10_000;
    let request = unsafe { ManagedRetirement::from_native_request(cutoff,
        Arc::new(|| true), move || acknowledgment.store(true, Ordering::Release)) }.unwrap();
    let (send, recv) = mpsc::sync_channel(1);
    send.send(request).unwrap();
    let mut launcher = ManagedLauncher { quit: Some(recv), quit_armed: true,
        quit_owner: Some((cutoff, Arc::new(move || writer_guard.load(Ordering::Acquire)))),
        ..ManagedLauncher::default() };
    let pending = launcher.take_retirement().unwrap();
    owner_live.store(false, Ordering::Release);
    drop(owner_live);
    drop(launcher);
    assert!(retained.upgrade().is_some(), "queued acknowledgment retains exact owner");
    pending.acknowledge();
    assert!(!completed.load(Ordering::Acquire));
    assert!(retained.upgrade().is_none(), "denied acknowledgment releases exact owner");
}
