//! Rust half of the explicitly provisioned managed launcher bridge.
//! No discovery, environment selector, named system endpoint or normal startup hook.
use crate::{
    app_update_artifact_stage::Delivery,
    app_update_policy::{Channel, Job, ManagedHandoff, ManagedInstallRequest, ManagedInstallScope, NativeLocalReview, Owner, Target},
};
use sha2::{Digest, Sha256};
use std::{ffi::c_void, ptr::NonNull};

const ROLE_NAMES: [&str; 4] = ["pressense-launcher.exe", "pressense-desktop.exe",
    "pressensectl.exe", "pressense.exe"];

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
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

type RetirementRx = std::sync::mpsc::Receiver<crate::app_update_policy::ManagedRetirement>;
type NativeRetirementRx = std::sync::mpsc::Receiver<(NativeOwnerAction, crate::app_update_policy::ManagedRetirement)>;
type RuntimeRetirement = (NativeRetirementRx, NativeActiveSession, u64);
type SubmitFactory = Box<dyn FnMut(NativeLocalReview<'_>)
    -> Option<(NativeManagedRoute, NativeRetirementRx, NativeActiveSession)> + Send>;

#[derive(Default)]
pub(crate) struct ManagedLauncher {
    endpoint: Option<NativeManagedRoute>,
    submit_factory: Option<SubmitFactory>,
    completion: Option<std::sync::mpsc::Receiver<Delivery>>,
    quit: Option<std::sync::mpsc::Receiver<crate::app_update_policy::ManagedRetirement>>,
    quit_owner: Option<(u64, crate::alerts::PreviewGuard)>,
    native_retirement: Option<RuntimeRetirement>,
    quit_armed: bool,
    used: bool,
}

impl ManagedLauncher {
    pub(crate) fn attach_once(&mut self, endpoint: NativeManagedRoute) -> bool {
        if self.used || self.endpoint.is_some() || self.submit_factory.is_some() || !endpoint.grant.current(tick()) { return false; }
        self.endpoint = Some(endpoint);
        true
    }

    pub(crate) fn available(&self) -> bool {
        !self.used && (self.submit_factory.is_some()
            || self.endpoint.as_ref().is_some_and(|route| route.grant.current(tick())))
    }

    fn acquire_submit_route(&mut self, handoff: Option<&mut ManagedHandoff>) -> Option<NativeManagedRoute> {
        if let Some(factory) = &mut self.submit_factory {
            let handoff=handoff?;
            let review=handoff.offer_native_review(tick,native_review_nonce()?)?;
            let (route, quit, session) = factory(review)?;
            let guard = route.original.as_ref()?;
            if !route.grant.current(tick()) || !guard() || !handoff.native_review_current(tick)
                || !route.grant.current(tick()) { return None; }
            self.native_retirement = Some((quit, session, route.grant.expires_tick));
            return Some(route);
        }
        self.endpoint.take()
    }

    pub(crate) fn take_retirement(&mut self) -> Option<crate::app_update_policy::ManagedRetirement> {
        // No timer/worker in the owner. The exact native bounded waiter
        // wakes the normal owner pump after emitting a single request.
        if !self.quit_armed { return None; }
        if let Some((receive, session, cutoff)) = &self.native_retirement {
            let (action, request) = receive.try_recv().ok()?;
            let cutoff = *cutoff;
            let (_, guard) = session.action_guard(action, OwnerAction::Quit)?;
            self.native_retirement = None;
            return request.retained_by(cutoff, guard);
        }
        let request = self.quit.as_ref()?.try_recv().ok()?;
        self.quit = None;
        let (cutoff, original) = self.quit_owner.take()?;
        request.retained_by(cutoff, original)
    }


    pub(crate) fn dispatch(&mut self, request: ManagedInstallRequest, wake: impl FnOnce() + Send + 'static) -> bool {
        if !self.available() { return false; }
        let Some(mut remote) = self.acquire_submit_route(None) else { return false; };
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

    pub(crate) fn dispatch_reviewed(&mut self, mut handoff: ManagedHandoff, parent: std::path::PathBuf,
        wake: impl FnOnce() + Send + 'static) -> bool {
        if !self.available() { return false; }
        let Some(mut remote) = self.acquire_submit_route(Some(&mut handoff)) else { return false; };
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
            Err(TryRecvError::Disconnected) => {
                self.quit_armed = true;
                Delivery::Uncertain
            },
            Err(TryRecvError::Empty) => return None,
        };
        if !self.quit_armed { self.quit = None; self.quit_owner = None; self.native_retirement = None; }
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

// The measured long-lived native session is separate from the launch
// handshake. A deadline read from Ready/Enable is never a runtime grant.
#[derive(Clone)]
pub(crate) struct NativeActiveSession {
    identity: ActiveSessionIdentity,
    readback: std::sync::Arc<dyn Fn() -> Option<ActiveSessionIdentity> + Send + Sync>,
    native_action: Option<std::sync::Arc<dyn Fn(&NativeOwnerAction) -> bool + Send + Sync>>,
    native_submit_review: Option<std::sync::Arc<dyn Fn(&NativeLocalReview<'_>,&NativeOwnerAction) -> bool + Send + Sync>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActiveSessionIdentity {
    pub(crate) owner: EnabledStartupScope,
    pub(crate) enrolled_generation: u64,
    pub(crate) session_epoch: u64,
    pub(crate) profile_revision: u64,
    pub(crate) focus_epoch: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnerAction {
    Check(Channel),
    Submit,
    Quit,
}

pub(crate) struct NativeOwnerAction {
    session: ActiveSessionIdentity,
    kind: OwnerAction,
    grant: EnrollmentGrant,
    review_nonce: Option<[u8;32]>,
    current: crate::alerts::PreviewGuard,
}

impl NativeActiveSession {
    /// Only the independently measured native active supervisor may supply
    /// the held session readback; a valid prior Ready proof is insufficient.
    pub(crate) unsafe fn from_native(
        identity: ActiveSessionIdentity,
        readback: std::sync::Arc<dyn Fn() -> Option<ActiveSessionIdentity> + Send + Sync>,
    ) -> Option<Self> {
        let session = Self { identity, readback, native_action: None, native_submit_review: None };
        session.current().then_some(session)
    }

    fn view(&self) -> Option<ActiveSessionIdentity> {
        let readback = (self.readback)()?;
        let held = self.identity;
        (held.owner.install != [0; 32] && held.owner.slot != [0; 32]
            && held.owner.build != [0; 32] && held.owner.profile != [0; 32]
            && held.enrolled_generation != 0 && held.session_epoch != 0
            && readback.owner.install == held.owner.install && readback.owner.slot == held.owner.slot
            && readback.owner.build == held.owner.build && readback.owner.profile == held.owner.profile
            && readback.enrolled_generation == held.enrolled_generation
            && readback.session_epoch == held.session_epoch && readback.profile_revision != 0
            && readback.focus_epoch != 0).then_some(readback)
    }

    fn current(&self) -> bool { self.view().is_some() }

    fn action_matches(&self, action: &NativeOwnerAction, expected: OwnerAction, now: impl Fn() -> u64) -> bool {
        let matching = || self.view().is_some_and(|actual|
            actual == ActiveSessionIdentity { owner: EnabledStartupScope { consent: actual.owner.consent,
                ..action.session.owner }, ..action.session }
            && action.grant.install == actual.owner.install
            && action.grant.enrolled_generation == actual.enrolled_generation
            && action.grant.profile_revision == actual.profile_revision
            && action.grant.focus_epoch == actual.focus_epoch
            && action.grant.consent_generation == action.session.owner.consent
            && (self.native_action.is_some() || action.grant.consent_generation == actual.owner.consent));
        action.kind == expected && action.grant.current(now()) && matching()
            && (action.current)()
            && self.native_action.as_ref().is_none_or(|verify| verify(action))
            && (action.current)() && matching() && action.grant.current(now())
    }

    fn action_guard(&self, action: NativeOwnerAction, expected: OwnerAction)
        -> Option<(EnrollmentGrant, crate::alerts::PreviewGuard)> {
        if !self.action_matches(&action, expected, tick) { return None; }
        let grant = action.grant;
        let session = self.clone();
        Some((grant, std::sync::Arc::new(move || session.action_matches(&action, expected, tick))))
    }
}

impl NativeOwnerAction {
    /// The native per-action supplier holds exact profile revision, focus,
    /// original consent, cutoff and purpose. Its per-action readback must
    /// revoke on change. This adapter never derives a new cutoff.
    pub(crate) unsafe fn from_native(
        session: ActiveSessionIdentity, kind: OwnerAction, grant: EnrollmentGrant,
        current: crate::alerts::PreviewGuard,
    ) -> Self {
        Self { session, kind, grant, review_nonce: None, current }
    }

    /// Construct only from native receipt already independently signed or
    /// authenticated by the same retained runtime authority; the local
    /// review value is never an authority to call this by itself.
    pub(crate) unsafe fn from_native_submit(
        session: ActiveSessionIdentity, grant: EnrollmentGrant, reviewed_nonce: [u8;32],
        current: crate::alerts::PreviewGuard,
    ) -> Option<Self> {
        (reviewed_nonce != [0;32]).then_some(Self { session, kind: OwnerAction::Submit,
            grant, review_nonce: Some(reviewed_nonce), current })
    }
}

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(algorithm: *mut c_void, bytes: *mut u8, len: u32, flags: u32) -> i32;
}
fn native_review_nonce() -> Option<[u8;32]> {
    let mut nonce=[0;32];
    let rv=unsafe { BCryptGenRandom(std::ptr::null_mut(),nonce.as_mut_ptr(),nonce.len() as u32,2) };
    (rv==0&&nonce!=[0;32]).then_some(nonce)
}

#[cfg(test)]
#[test]
fn app_update_runtime_lease_outlives_startup_but_not_action_owner_or_scope() {
    use std::sync::{Arc, Mutex};
    let identity = ActiveSessionIdentity {
        owner: EnabledStartupScope { install: [1; 32], slot: [2; 32], build: [3; 32],
            profile: [4; 32], consent: 12 },
        enrolled_generation: 6, session_epoch: 7, profile_revision: 8, focus_epoch: 9,
    };
    let original = Arc::new(Mutex::new(Some(identity)));
    let readback = original.clone();
    let runtime = unsafe { NativeActiveSession::from_native(identity,
        Arc::new(move || *readback.lock().unwrap())) }.unwrap();
    let grant = EnrollmentGrant { install: [1; 32], enrolled_generation: 6, profile_revision: 8,
        consent_generation: 12, focus_epoch: 9, expires_tick: 9_000 };
    let action = unsafe { NativeOwnerAction::from_native(identity, OwnerAction::Check(Channel::Beta),
        grant, Arc::new(|| true)) };
    let startup_cutoff = 5_000;
    assert!(runtime.action_matches(&action, OwnerAction::Check(Channel::Beta), || startup_cutoff + 1));
    assert!(!runtime.action_matches(&action, OwnerAction::Submit, || startup_cutoff + 1));
    assert!(!runtime.action_matches(&action, OwnerAction::Check(Channel::Alpha), || startup_cutoff + 1));
    assert!(!runtime.action_matches(&action, OwnerAction::Check(Channel::Beta), || 9_000));
    let next = ActiveSessionIdentity { focus_epoch: 10, ..identity };
    *original.lock().unwrap() = Some(next);
    assert!(runtime.current());
    assert!(!runtime.action_matches(&action, OwnerAction::Check(Channel::Beta), || startup_cutoff + 1));
    let fresh = unsafe { NativeOwnerAction::from_native(next, OwnerAction::Check(Channel::Beta),
        EnrollmentGrant { focus_epoch: 10, ..grant }, Arc::new(|| true)) };
    assert!(runtime.action_matches(&fresh, OwnerAction::Check(Channel::Beta), || startup_cutoff + 1));
    *original.lock().unwrap() = None;
    assert!(!runtime.current());
}

// The native startup adapter supplies a single owner-bound package. No
// unrelated verifier callback can be bound separately to an install endpoint.
pub(crate) struct ManagedOwnerAdmission {
    route: Option<NativeManagedRoute>,
    submit_factory: Option<SubmitFactory>,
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
        Self { route: Some(route), submit_factory: None, check, original, startup_binding: None, quit: None }
    }

    /// The native provider supplies the canonical pinned profile path and the
    /// exact role/installation/transaction scope from the same held owner as
    /// this endpoint and its Check factory. Its guard retains the native pins.
    #[cfg(test)]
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

    /// The independently authenticated native callback supplies the existing
    /// enrolled companion admission for the same owner and a typed immutable
    /// publication source, never a Rust Check closure that can fabricate results.
    pub(crate) unsafe fn from_held_native_owner(
        original: crate::alerts::PreviewGuard,
        canonical_profile: std::path::PathBuf, startup_scope: EnabledStartupScope,
        installed: semver::Version,
        admission: crate::app_update_supervisor::EnrolledCompanionAdmission,
        pins: crate::app_update_image::ManagedCompanionPins,
        publication: Box<dyn crate::app_update_policy::enrolled_check::ImmutablePublicationSource>,
        session: NativeActiveSession,
        mut submit_action: impl FnMut(&NativeLocalReview<'_>) -> Option<(NativeManagedRoute, NativeOwnerAction, NativeRetirementRx)> + Send + 'static,
        mut check_action: impl FnMut(Channel) -> Option<NativeOwnerAction> + Send + 'static,
    ) -> Option<Self> {
        let active_scope = session.identity.owner;
        if !original() || active_scope.install != startup_scope.install || active_scope.slot != startup_scope.slot
            || active_scope.build != startup_scope.build || active_scope.profile != startup_scope.profile
            || !session.current() { return None; }
        let installation = startup_scope.install;
        let held_session = session.clone();
        let same_owner = std::sync::Arc::new(move || original() && held_session.current() && original());
        let roles = std::sync::Arc::new(crate::app_update_policy::enrolled_check::HeldCheckRoles::adopt(
            same_owner, pins,
        )?);
        let protected_parent = roles.staging_root()?.to_owned();
        let admission = std::sync::Arc::new(admission);
        let publication = std::sync::Arc::new(std::sync::Mutex::new(publication));
        let owner_roles = roles.clone();
        let native_owner: crate::alerts::PreviewGuard = std::sync::Arc::new(move || owner_roles.current());
        let check_guard = native_owner.clone();
        let submit_session = session.clone();
        let submit_owner = native_owner.clone();
        let submit_factory: SubmitFactory = Box::new(move |review| {
            if !submit_owner() { return None; }
            let (nonce, until, install)=(review.nonce, review.scope.until_ms, review.scope.install);
            let (mut route, action, quit) = submit_action(&review)?;
            if action.review_nonce != Some(nonce) || action.grant.expires_tick > until
                || action.grant.install != install || action.grant != route.grant
                || !submit_session.action_matches(&action,OwnerAction::Submit,tick)
                || !submit_session.native_submit_review.as_ref().is_some_and(|confirm| confirm(&review,&action)) {
                return None;
            }
            let (grant, action_guard) = submit_session.action_guard(action, OwnerAction::Submit)?;
            if grant != route.grant || !submit_owner() { return None; }
            let same_owner = submit_owner.clone();
            route.original = Some(std::sync::Arc::new(move || same_owner() && action_guard() && same_owner()));
            Some((route, quit, submit_session.clone()))
        });
        let check = crate::app_update_policy::enrolled_check::owner_check_factory(
            installed, installation, protected_parent, move |channel| {
                if !check_guard() { return None; }
                let (grant, action_guard) = session.action_guard(check_action(channel)?, OwnerAction::Check(channel))?;
                let budget = grant.expires_tick.checked_sub(tick())?.min(119_000);
                let until = std::time::Instant::now().checked_add(std::time::Duration::from_millis(budget))?;
                let held = crate::app_update_policy::enrolled_check::HeldCheckCompanions::capture(
                    admission.clone(), publication.clone(), roles.clone(), until,
                )?;
                let same_owner = check_guard.clone();
                Some((std::sync::Arc::new(move || same_owner() && action_guard() && same_owner()), Box::new(held)))
            });

        if !canonical_profile.is_absolute() || !native_owner() { return None; }
        Some(Self { route: None, submit_factory: Some(submit_factory), check, original: native_owner,
            startup_binding: Some(EnabledStartupBinding { canonical_profile, scope: startup_scope }), quit: None })
    }

    fn bind_startup(
        route: NativeManagedRoute, check: CheckFactory, original: crate::alerts::PreviewGuard,
        canonical_profile: std::path::PathBuf, startup_scope: EnabledStartupScope,
        quit: std::sync::mpsc::Receiver<crate::app_update_policy::ManagedRetirement>,
    ) -> Option<Self> {
        if !canonical_profile.is_absolute() || route.grant.install != startup_scope.install {
            return None;
        }
        Some(Self { route: Some(route), submit_factory: None, check, original, startup_binding: Some(EnabledStartupBinding {
            canonical_profile, scope: startup_scope,
        }), quit: Some(quit) })
    }

    fn matches_startup(&self, profile: &std::path::Path, exact: &EnabledStartupScope) -> bool {
        self.startup_binding.as_ref().is_some_and(|bound| bound.matches(profile, exact))
            && match &self.route {
                Some(route) => exact.install == route.grant.install
                    && exact.consent == route.grant.consent_generation && self.quit.is_some()
                    && route.grant.current(tick()),
                None => self.submit_factory.is_some() && self.quit.is_none(),
            }
    }

    fn attach(self, launch: &mut ManagedLauncher, checks: &mut ManagedChecks) -> bool {
        if launch.used || launch.endpoint.is_some() || launch.submit_factory.is_some() || launch.completion.is_some()
            || checks.factory.is_some() || checks.active.is_some()
            || self.route.as_ref().is_some_and(|route| !route.grant.current(tick()))
            || !(self.original)()
            || self.route.as_ref().is_some_and(|route| !route.grant.current(tick())) { return false; }
        let Self { mut route, submit_factory, mut check, original, startup_binding: _, quit } = self;
        let quit_owner = quit.as_ref().and_then(|_| route.as_ref()).map(|route| (route.grant.expires_tick, original.clone()));
        if let Some(route) = &mut route {
            let submit_guard = route.original.take();
            let route_owner = original.clone();
            route.original = Some(std::sync::Arc::new(move || route_owner()
                && submit_guard.as_ref().is_none_or(|action| action()) && route_owner()));
        }
        checks.factory = Some(Box::new(move |channel| {
            if !original() { return None; }
            let (scoped, actual) = check(channel)?;
            if !original() { return None; }
            let original = original.clone();
            let combined: crate::alerts::PreviewGuard = std::sync::Arc::new(move ||
                original() && scoped() && original());
            Some((combined, actual))
        }));
        launch.endpoint = route;
        launch.submit_factory = submit_factory;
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
    use super::{tick, ActiveSessionIdentity, Channel, EnabledStartupScope, ManagedOwnerAdmission,
        ManagedOwnerStartup, NativeActiveSession, NativeLocalReview, NativeManagedRoute, NativeOwnerAction,
        NativeRetirementRx, NonNull, c_void};
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    use std::{ffi::OsString, marker::PhantomData, os::windows::{ffi::OsStringExt, io::{FromRawHandle, OwnedHandle, RawHandle}}, path::PathBuf, rc::Rc};

    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct OwnerView {
        ready: EnabledStartupScope,
        enrolled_generation: u64,
        original_cutoff: u64,
    }
    const _: () = assert!(std::mem::size_of::<OwnerView>() == 152);
    const _: () = assert!(std::mem::offset_of!(OwnerView, enrolled_generation) == 136);

    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct NativeActiveSessionView {
        abi_size: u32,
        abi_version: u32,
        install: [u8; 32],
        slot: [u8; 32],
        build: [u8; 32],
        profile: [u8; 32],
        session_epoch: u64,
        enrolled_generation: u64,
        profile_revision: u64,
        focus_epoch: u64,
        current_action_consent_generation: u64,
    }
    const _: () = assert!(std::mem::size_of::<NativeActiveSessionView>() == 176);
    const _: () = assert!(std::mem::offset_of!(NativeActiveSessionView, session_epoch) == 136);
    const _: () = assert!(std::mem::offset_of!(NativeActiveSessionView, current_action_consent_generation) == 168);

    impl NativeActiveSessionView {
        fn into_identity(self) -> Option<ActiveSessionIdentity> {
            if self.abi_version != 1 || self.abi_size != 176 || self.install == [0; 32]
                || self.slot == [0; 32] || self.build == [0; 32] || self.profile == [0; 32]
                || self.session_epoch == 0 || self.enrolled_generation == 0
                || self.profile_revision == 0 || self.focus_epoch == 0 { return None; }
            Some(ActiveSessionIdentity {
                owner: EnabledStartupScope { install: self.install, slot: self.slot,
                    build: self.build, profile: self.profile, consent: self.current_action_consent_generation },
                session_epoch: self.session_epoch, enrolled_generation: self.enrolled_generation,
                profile_revision: self.profile_revision, focus_epoch: self.focus_epoch,
            })
        }
    }

    #[repr(C)]
    #[derive(Clone,Copy,PartialEq,Eq)]
    struct BrokerSubmitReview {
        repository:u64, release:u64, artifact_size:u64, session_epoch:u64, enrolled_generation:u64,
        profile_revision:u64, focus_epoch:u64, consent:u64, action_cutoff:u64, review_cutoff:u64,
        nonce:[u8;32], artifact:[u8;32], source:[u8;20], asset:[u8;128], channel:u8, reserved:[u8;3],
    }
    const _: () = assert!(std::mem::size_of::<BrokerSubmitReview>() == 296);
    const _: () = assert!(std::mem::offset_of!(BrokerSubmitReview,nonce) == 80);

    #[repr(C)]
    #[derive(Clone,Copy,PartialEq,Eq)]
    struct BrokerSubmitReviewProof { active:NativeActiveSessionView, review:BrokerSubmitReview }
    const _: () = assert!(std::mem::size_of::<BrokerSubmitReviewProof>() == 472);
    impl BrokerSubmitReviewProof {
        fn matches(self,exact:&BrokerSubmitReview,session:ActiveSessionIdentity)->bool {
            &self.review==exact && self.active.into_identity()==Some(session)
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct CompanionFiles {
        owner: RawHandle,
        tools: RawHandle,
        staging: RawHandle,
        metadata_artifact_verifier: [RawHandle; 3],
    }
    const _: () = assert!(std::mem::size_of::<CompanionFiles>() == 6 * std::mem::size_of::<RawHandle>());

    unsafe extern "C" {
        fn ps_update_desktop_owner_take_broker_worker(owner: *mut c_void) -> *mut c_void;
        fn ps_update_runtime_broker_read(transport: *mut c_void, kind: u8, channel: u8,
            consent: u64, action_deadline: u64, io_deadline: u64, out: *mut NativeActiveSessionView) -> bool;
        fn ps_update_runtime_broker_release(transport: *mut c_void);
        fn ps_update_runtime_broker_submit_review(transport:*mut c_void, review:*const BrokerSubmitReview,
            cutoff:u64, proof:*mut BrokerSubmitReviewProof)->bool;
        fn ps_update_desktop_owner_take_companion_files(owner: *mut c_void, out: *mut CompanionFiles) -> bool;
        fn ps_update_desktop_start_committed_owner(out: *mut *mut c_void) -> u32;
        fn ps_update_desktop_release_owner(owner: *mut c_void);
        fn ps_update_desktop_owner_read(owner: *mut c_void, view: *mut OwnerView) -> bool;
        fn ps_update_desktop_owner_current(owner: *mut c_void) -> bool;
        fn ps_update_desktop_owner_enable(owner: *mut c_void, expected: *const EnabledStartupScope) -> bool;
        fn ps_update_desktop_owner_active_read(owner: *mut c_void, out: *mut NativeActiveSessionView) -> bool;
        fn ps_update_desktop_owner_active_current(owner: *mut c_void, view: *const NativeActiveSessionView) -> bool;
        fn ps_update_desktop_owner_profile(owner: *mut c_void, out: *mut u16, capacity: u32) -> u32;
    }

    // Owns one C++ shared_ptr wrapper returned by the authenticated owner.
    // It is not a Desktop Owner pointer. Its native pointee serializes IO
    // across all callers sharing that exact independent pipe and lease.
    struct OwnedBrokerWorker(NonNull<c_void>);
    unsafe impl Send for OwnedBrokerWorker {}
    unsafe impl Sync for OwnedBrokerWorker {}
    impl Drop for OwnedBrokerWorker {
        fn drop(&mut self) { unsafe { ps_update_runtime_broker_release(self.0.as_ptr()); } }
    }
    impl OwnedBrokerWorker {
        fn confirm_submit_review(&self,review:&NativeLocalReview<'_>,action:&NativeOwnerAction)->bool {
            let call=||->Option<()> {
                if action.kind!=super::OwnerAction::Submit || action.review_nonce!=Some(review.nonce)
                    || !(action.current)() {return None;}
                let x=&review.scope;
                let mut asset=[0;128];
                let name=x.release.asset.as_bytes();
                if name.is_empty()||name.len()>=asset.len() {return None;}
                asset.get_mut(..name.len())?.copy_from_slice(name);
                let exact=BrokerSubmitReview {
                    repository:x.repository_id,release:x.release_id,artifact_size:x.release.size,
                    session_epoch:action.session.session_epoch,enrolled_generation:action.grant.enrolled_generation,
                    profile_revision:action.grant.profile_revision,focus_epoch:action.grant.focus_epoch,
                    consent:action.grant.consent_generation,action_cutoff:action.grant.expires_tick,
                    review_cutoff:x.until_ms,nonce:review.nonce,
                    artifact:hex::decode(&x.release.sha256).ok()?.try_into().ok()?,
                    source:hex::decode(x.source_commit).ok()?.try_into().ok()?,asset,
                    channel:match x.channel {Channel::Stable=>0,Channel::Beta=>1,Channel::Alpha=>2},
                    reserved:[0;3],
                };
                let cutoff=tick().checked_add(50)?.min(exact.action_cutoff);
                let mut result=std::mem::MaybeUninit::uninit();
                if !unsafe {ps_update_runtime_broker_submit_review(self.0.as_ptr(),&exact,cutoff,result.as_mut_ptr())} {
                    return None;
                }
                let observed=unsafe {result.assume_init()};
                (observed.matches(&exact,action.session)&&(action.current)()&&tick()<cutoff).then_some(())
            };
            call().is_some()
        }

        fn read(&self, action: Option<&NativeOwnerAction>) -> Option<ActiveSessionIdentity> {
            let (kind, channel, consent, action_deadline) = match action {
                None => (1, 0, 0, 0),
                Some(a) => {
                    let (kind, channel) = match a.kind {
                        super::OwnerAction::Check(channel) => (2, match channel {
                            Channel::Stable => 0, Channel::Beta => 1, Channel::Alpha => 2,
                        }),
                        super::OwnerAction::Submit => (3, 0),
                        super::OwnerAction::Quit => (4, 0),
                    };
                    (kind, channel, a.grant.consent_generation, a.grant.expires_tick)
                }
            };
            // Never make the owning UI callback wait a startup-sized budget.
            let cap = tick().checked_add(50)?;
            let deadline = if action_deadline == 0 { cap } else { cap.min(action_deadline) };
            let mut result = std::mem::MaybeUninit::uninit();
            if !unsafe { ps_update_runtime_broker_read(self.0.as_ptr(), kind, channel, consent,
                action_deadline, deadline, result.as_mut_ptr()) } { return None; }
            unsafe { result.assume_init() }.into_identity()
        }


    }

    struct Owner {
        native: NonNull<c_void>,
        startup_thread_only: PhantomData<Rc<()>>,
        retained: Arc<AtomicBool>,
    }
    impl Drop for Owner {
        fn drop(&mut self) {
            self.retained.store(false, Ordering::Release);
            unsafe { ps_update_desktop_release_owner(self.native.as_ptr()); }
        }
    }

    // The projection carries independently owned, worker-safe proxy state.
    // No implementation can borrow the thread-local Owner token.
    trait HeldRuntimeProxy: Send + Sync {
        fn pending_matches(&self, startup: &OwnerView, profile: &std::path::Path) -> bool;
        fn wait_for_original_ack(&self, original_cutoff: u64) -> bool;
        fn read_active(&self) -> Option<ActiveSessionIdentity>;
        fn check(&self, channel: Channel) -> Option<NativeOwnerAction>;
        fn submit(&self, review: &NativeLocalReview<'_>)
            -> Option<(NativeManagedRoute, NativeOwnerAction, NativeRetirementRx)>;
    }

    struct HeldRuntimeServices {
        supervisor: Arc<dyn HeldRuntimeProxy>,
        admission: crate::app_update_supervisor::EnrolledCompanionAdmission,
        publication: Box<dyn crate::app_update_policy::enrolled_check::ImmutablePublicationSource>,
    }

    // The committed native provider must furnish this exact projection. The
    // default artifact has no authorized normal provider, so never consumes
    // Enable from a bare token, or tools discovered beside the app.
    fn take_runtime_services(_owner: &Owner, _startup: &OwnerView, _profile: &std::path::Path)
        -> Option<HeldRuntimeServices> {
        None
    }

    pub(crate) struct EnteredCommittedOwner {
        startup: ManagedOwnerStartup,
        owner: Owner,
    }

    impl EnteredCommittedOwner {
        pub(crate) fn run<T>(self, run: impl FnOnce(ManagedOwnerStartup) -> T) -> T {
            let Self { startup, owner } = self;
            let result = run(startup);
            drop(owner);
            result
        }
    }

    impl Owner {
        fn promote(self) -> Option<EnteredCommittedOwner> {
            let (startup, profile) = self.inspect()?;
            let HeldRuntimeServices { supervisor, admission, publication } =
                take_runtime_services(&self, &startup, &profile)?;
            let worker=Arc::new(OwnedBrokerWorker(NonNull::new(unsafe {
                ps_update_desktop_owner_take_broker_worker(self.native.as_ptr())
            })?));
            let pins = crate::app_update_image::ManagedCompanionPins::capture(self.take_companion_files()?)?;
            let before = || tick() < startup.original_cutoff
                && supervisor.pending_matches(&startup, &profile)
                && self.view() == Some(startup) && tick() < startup.original_cutoff;
            if !before() || !pins.current() || !before()
                || !unsafe { ps_update_desktop_owner_enable(self.native.as_ptr(), &startup.ready) } {
                return None;
            }
            // Any failure from this point is after genuine Enable consumption:
            // do not retry/fall back or treat this as proof of rollback.
            if !supervisor.wait_for_original_ack(startup.original_cutoff)
                || tick() >= startup.original_cutoff { return None; }
            let active = self.read_active()?;
            if !matches_acknowledged(&startup, &active) || supervisor.read_active() != Some(active)
                || tick() >= startup.original_cutoff { return None; }
            let worker_read = worker.clone();
            let retained = self.retained.clone();
            let mut session = unsafe { NativeActiveSession::from_native(active, Arc::new(move || {
                if !retained.load(Ordering::Acquire) { return None; }
                let current = worker_read.read(None)?;
                retained.load(Ordering::Acquire).then_some(current)
            })) }?;
            // Check, Submit and Quit all pass the same independently held
            // original-action readback, never a desktop-generated grant.
            let review_worker=worker.clone();
            session.native_submit_review = Some(Arc::new(move |review,action| review_worker.confirm_submit_review(review,action)));
            session.native_action = Some(Arc::new(move |action| worker.read(Some(action)) == Some(action.session)));
            let lifetime = session.clone();
            let check = supervisor.clone();
            let installed = env!("CARGO_PKG_VERSION").parse().ok()?;
            let services = unsafe {
                ManagedOwnerAdmission::from_held_native_owner(
                    Arc::new(move || lifetime.current()), profile.clone(), startup.ready, installed,
                    admission, pins, publication, session, move |review| supervisor.submit(review),
                    move |channel| check.check(channel),
                )
            }?;
            let admitted = ManagedOwnerStartup { profile, admission: services };
            admitted.current().then_some(EnteredCommittedOwner { startup: admitted, owner: self })
        }

        fn take_companion_files(&self) -> Option<crate::app_update_image::NativeCompanionFiles> {
            let mut result = std::mem::MaybeUninit::uninit();
            if !unsafe { ps_update_desktop_owner_take_companion_files(self.native.as_ptr(), result.as_mut_ptr()) } {
                return None; // Failure does not transfer ownership.
            }
            let exact = unsafe { result.assume_init() };
            let mut owned: [Option<OwnedHandle>; 6] = std::array::from_fn(|_| None);
            let [metadata, artifact, verifier] = exact.metadata_artifact_verifier;
            let raw = [exact.owner, exact.tools, exact.staging, metadata, artifact, verifier];
            for (i, &handle) in raw.iter().enumerate() {
                if !handle.is_null() && handle as isize != -1 && !raw[..i].contains(&handle) {
                    // Success transfers valid descriptors; own each distinct
                    // one even if the overall shape is independently rejected.
                    owned[i] = Some(unsafe { OwnedHandle::from_raw_handle(handle) });
                }
            }
            let [owner, tools, staging, metadata, artifact, verifier] = owned;
            Some(crate::app_update_image::NativeCompanionFiles {
                owner_image: owner?, tools_directory: tools?, staging_directory: staging?,
                by_role: [metadata?, artifact?, verifier?],
            })
        }

        fn view(&self) -> Option<OwnerView> {
            let mut out = std::mem::MaybeUninit::uninit();
            if !unsafe { ps_update_desktop_owner_read(self.native.as_ptr(), out.as_mut_ptr()) } {
                return None;
            }
            Some(unsafe { out.assume_init() })
        }

        // Deliberately on the owning thread. Worker actions need their own
        // independently retained supervisor transport, not this raw token.
        fn read_active(&self) -> Option<ActiveSessionIdentity> {
            let mut view = std::mem::MaybeUninit::uninit();
            if !unsafe { ps_update_desktop_owner_active_read(self.native.as_ptr(), view.as_mut_ptr()) } {
                return None;
            }
            let exact = unsafe { view.assume_init() };
            if !unsafe { ps_update_desktop_owner_active_current(self.native.as_ptr(), &exact) } {
                return None;
            }
            exact.into_identity()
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

    fn matches_acknowledged(startup: &OwnerView, active: &ActiveSessionIdentity) -> bool {
        let ready = startup.ready;
        active.enrolled_generation == startup.enrolled_generation
            && active.owner.install == ready.install && active.owner.slot == ready.slot
            && active.owner.build == ready.build && active.owner.profile == ready.profile
            && active.session_epoch != 0 && active.profile_revision != 0 && active.focus_epoch != 0
            // No action should yet be approved in the newly entered owner.
            && active.owner.consent == 0
    }

    pub(super) enum Ingress { Absent, Refused, Entered(EnteredCommittedOwner) }

    pub(super) fn take_before_startup() -> Ingress {
        let mut token = std::ptr::null_mut();
        let status = unsafe { ps_update_desktop_start_committed_owner(&mut token) };
        let Some(native) = NonNull::new(token) else {
            return if status == 0 { Ingress::Absent } else { Ingress::Refused };
        };
        if status != 1 {
            unsafe { ps_update_desktop_release_owner(native.as_ptr()); }
            return Ingress::Refused;
        }
        Owner { native, startup_thread_only: PhantomData, retained: Arc::new(AtomicBool::new(true)) }.promote()
            .map_or(Ingress::Refused, Ingress::Entered)
    }

    #[test]
    fn app_update_committed_promotion_ack_binds_same_enrollment_and_idle_consent() {
        let startup = OwnerView {
            ready: EnabledStartupScope { install: [1; 32], slot: [2; 32], build: [3; 32],
                profile: [4; 32], consent: 5 },
            enrolled_generation: 6, original_cutoff: 7,
        };
        let exact = ActiveSessionIdentity {
            owner: EnabledStartupScope { consent: 0, ..startup.ready }, enrolled_generation: 6,
            session_epoch: 8, profile_revision: 9, focus_epoch: 10,
        };
        assert!(matches_acknowledged(&startup, &exact));
        assert!(!matches_acknowledged(&startup, &ActiveSessionIdentity { enrolled_generation: 7, ..exact }));
        assert!(!matches_acknowledged(&startup, &ActiveSessionIdentity { session_epoch: 0, ..exact }));
        for scope in [EnabledStartupScope { slot: [5; 32], ..exact.owner },
            EnabledStartupScope { profile: [6; 32], ..exact.owner },
            EnabledStartupScope { consent: startup.ready.consent, ..exact.owner }] {
            assert!(!matches_acknowledged(&startup, &ActiveSessionIdentity { owner: scope, ..exact }));
        }
    }

    #[test]
    fn app_update_submit_review_requires_exact_nonce_asset_and_native_provider() {
        let expected=BrokerSubmitReview {
            repository:1,release:2,artifact_size:3,session_epoch:4,enrolled_generation:5,profile_revision:6,
            focus_epoch:7,consent:8,action_cutoff:9,review_cutoff:10,nonce:[11;32],artifact:[12;32],
            source:[13;20],asset:[14;128],channel:2,reserved:[0;3],
        };
        let active=NativeActiveSessionView { abi_size:176,abi_version:1,install:[1;32],slot:[2;32],
            build:[3;32],profile:[4;32],session_epoch:4,enrolled_generation:5,
            profile_revision:6,focus_epoch:7,current_action_consent_generation:8 };
        let exact=BrokerSubmitReviewProof {active,review:expected};
        let session=active.into_identity().unwrap();
        assert!(exact.matches(&expected,session));
        let mut wrong_asset=expected.asset;
        wrong_asset[0]^=1;
        for wrong in [BrokerSubmitReview {nonce:[15;32],..expected},
            BrokerSubmitReview {artifact:[16;32],..expected},
            BrokerSubmitReview {asset:wrong_asset,..expected}] {
            assert!(!BrokerSubmitReviewProof {active,review:wrong}.matches(&expected,session));
        }
        let mut out=exact;
        assert!(!unsafe {ps_update_runtime_broker_submit_review(std::ptr::null_mut(),&expected,10,&mut out)});
        assert!(out==exact);
    }

    #[test]
    fn app_update_companion_transfer_denies_foreign_owner_without_touching_output() {
        let mut dummy = 0u8;
        let wrong = (&mut dummy as *mut u8).cast::<c_void>();
        let dirty = CompanionFiles { owner: wrong, tools: wrong, staging: wrong,
            metadata_artifact_verifier: [wrong; 3] };
        let mut output = dirty;
        for owner in [std::ptr::null_mut(), wrong] {
            assert!(unsafe { ps_update_desktop_owner_take_broker_worker(owner) }.is_null());
            assert!(!unsafe { ps_update_desktop_owner_take_companion_files(owner, &mut output) });
            assert!(output == dirty);
        }
    }

    #[test]
    fn app_update_active_read_denial_does_not_fill_output_or_forge_consent() {
        let dirty = NativeActiveSessionView {
            abi_size: 176, abi_version: 1, install: [1; 32], slot: [2; 32], build: [3; 32],
            profile: [4; 32], session_epoch: 5, enrolled_generation: 6, profile_revision: 7,
            focus_epoch: 8, current_action_consent_generation: 0,
        };
        let mut output = dirty;
        let mut wrong = 17u8;
        let invalid = (&mut wrong as *mut u8).cast::<c_void>();
        for token in [std::ptr::null_mut(), invalid] {
            assert!(!unsafe { ps_update_desktop_owner_active_read(token, &mut output) });
            assert!(!unsafe { ps_update_desktop_owner_active_current(token, &dirty) });
            assert!(output == dirty);
        }
        let idle = dirty.into_identity().unwrap();
        assert_eq!(idle.owner.consent, 0);
        assert_ne!(idle.session_epoch, 0);
    }

    #[test]
    fn app_update_native_startup_reports_absent_then_terminal_refusal() {
        assert!(matches!(take_before_startup(), Ingress::Absent));
        assert!(matches!(take_before_startup(), Ingress::Refused));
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
    pub(crate) fn enter_committed_owner_before_main() -> Option<native_owner::EnteredCommittedOwner> {
        // A peek/receipt is never a fallback authority. Both native denial
        // states are terminal until the protected same-holder service
        // factory can construct a complete Rust startup offer.
        match native_owner::take_before_startup() {
            native_owner::Ingress::Entered(owner) => Some(owner),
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
        self.profile.is_absolute()
            && self.admission.route.as_ref().is_none_or(|r| r.grant.current(tick()))
            && (self.admission.original)()
            && self.admission.route.as_ref().is_none_or(|r| r.grant.current(tick()))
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
fn app_update_linked_native_owner_submit_refuses_unowned_endpoint() {
    unsafe extern "C" {
        fn ps_update_desktop_owner_submit(owner: *mut c_void, frame: *const InstallFrame,
            borrowed: *const [std::os::windows::io::RawHandle; 5]) -> u32;
        fn ps_update_desktop_owner_check_current(owner: *mut c_void) -> bool;
        fn ps_update_desktop_owner_enable(owner: *mut c_void, exact: *const EnabledStartupScope) -> bool;
    }
    let frame = InstallFrame {
        abi_size: 264, protocol: 1, enrollment: EnrollmentGrant { install: [1;32],
            enrolled_generation: 1, profile_revision: 1, consent_generation: 1, focus_epoch: 1,
            expires_tick: tick().saturating_add(10_000) },
        repository_id: 1480203745, release_id: 1, artifact_size: 100,
        catalog_sha256: [1;32], artifact_sha256: [2;32], source_commit: [3;20],
        tag: {
            let mut tag = [0;64];
            tag[..15].copy_from_slice(b"v0.2.0-alpha.18");
            tag
        },
        track: 2, flavor: 1, reserved: [0;6],
    };
    let handles = [std::ptr::null_mut(); 5];
    let unknown = std::ptr::dangling_mut::<c_void>();
    let proof = EnabledStartupScope { install: [1;32], slot: [2;32], build: [3;32],
        profile: [4;32], consent: 1 };
    assert!(unsafe { ps_update_desktop_validate_frame(&frame) });
    assert!(!unsafe { ps_update_desktop_owner_check_current(unknown) });
    assert!(!unsafe { ps_update_desktop_owner_enable(unknown, &proof) });
    assert_eq!(unsafe { ps_update_desktop_owner_submit(std::ptr::null_mut(), &frame, &handles) }, 0);
    assert_eq!(unsafe { ps_update_desktop_owner_submit(unknown, &frame, &handles) }, 0);
    assert_eq!(unsafe { ps_update_desktop_owner_submit(unknown, &frame, std::ptr::null()) }, 0);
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
