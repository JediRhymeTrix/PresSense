//! Private supervisor for an already parked, job-confined updater companion.
//! No public or renderer API creates parked children. Integration must supply
//! the separately enrolled running-image receipt before Windows creation.
use std::{
    any::Any, ffi::c_void, fs::File, io::{Read, Write},
    os::windows::io::{AsRawHandle, OwnedHandle},
    sync::{atomic::{AtomicBool, Ordering}, Mutex, OnceLock},
    thread::{self, JoinHandle}, time::{Duration, Instant},
};

type Raw = *mut c_void;
unsafe extern "system" {
    fn ResumeThread(thread: Raw) -> u32;
    fn GetExitCodeProcess(process: Raw, code: *mut u32) -> i32;
}
unsafe extern "C" {
    fn ps_update_verifier_retired(process: Raw, job: Raw, budget: u32) -> i32;
    fn ps_update_verifier_kill(job: Raw) -> bool;
    fn ps_update_verifier_is_member(process: Raw, job: Raw) -> bool;
}

// Constructed only after reviewed enrolled launch and job membership check.
// Not yet constructible outside this file: no product caller can forge it.
pub(crate) struct Parked<P: Send + 'static>(Option<ParkedResources<P>>);

impl Parked<crate::app_update_image::VerifierImage> {
    pub(super) fn has_role(&self, expected: crate::app_update_image::Role) -> bool {
        self.0.as_ref().is_some_and(|parked| parked.owned._held_image.role() == expected)
    }
}

// The protected native Desktop enrollment bridge provides this role-scoped
// authority only after corroborating the exact running launcher/owner and
// held installed slot. A lexical current_exe path is not an authority source.
#[cfg(feature = "verified-app-updates")]
pub(crate) struct EnrolledCompanionAdmission {
    exact_process_scope: crate::alerts::PreviewGuard,
}

#[cfg(feature = "verified-app-updates")]
impl EnrolledCompanionAdmission {
    /// Accept only a native-authenticated, sticky lifecycle guard produced
    /// by the protected launcher. A GUI focus flag, marker, or arbitrary
    /// Rust closure is not a valid process authority.
    pub(crate) unsafe fn from_protected_scope(exact_process_scope: crate::alerts::PreviewGuard) -> Self {
        Self { exact_process_scope }
    }

    pub(crate) fn park(&self, image: crate::app_update_image::VerifierImage, until: Instant,
        current: crate::alerts::PreviewGuard) -> Option<Parked<crate::app_update_image::VerifierImage>> {
        use std::{
            os::windows::{ffi::OsStrExt, io::FromRawHandle},
            path::{Component, Prefix},
            ptr::null_mut,
        };
        unsafe extern "C" {
            fn ps_update_verifier_create(exe: *const u16, cwd: *const u16, letter: u16,
                role: u32, owner: Raw, image: Raw, allowed: extern "C" fn(Raw) -> bool, context: Raw,
                process: *mut Raw, thread: *mut Raw, job: *mut Raw, input: *mut Raw, output: *mut Raw) -> bool;
        }
        struct Gate<'a> {
            protected: &'a crate::alerts::PreviewGuard,
            current: &'a crate::alerts::PreviewGuard,
            until: Instant,
        }
        extern "C" fn check(context: Raw) -> bool {
            if context.is_null() { return false; }
            let gate = unsafe { &*(context as *const Gate<'_>) };
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Instant::now() < gate.until && (gate.current)() && (gate.protected)()
                    && (gate.current)() && Instant::now() < gate.until
            })).unwrap_or(false)
        }
        let mut gate = Gate { protected: &self.exact_process_scope, current: &current, until };
        let context = (&mut gate as *mut Gate<'_>).cast();
        if !check(context) { return None; }
        let admission = Admission::try_take()?;
        let (role, pinned_owner, pinned_helper) = image.launch_pins()?;
        let path = image.current_path()?;
        let root = path.parent()?;
        let drive = match root.components().next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => u16::from(letter.to_ascii_uppercase()),
                _ => return None,
            },
            _ => return None,
        };
        let wide = |path: &std::path::Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let exe = wide(&path);
        let cwd = wide(root);
        let (mut process, mut thread, mut job, mut input, mut output) =
            (null_mut(), null_mut(), null_mut(), null_mut(), null_mut());
        if !unsafe { ps_update_verifier_create(exe.as_ptr(), cwd.as_ptr(), drive, role as u32,
            pinned_owner, pinned_helper, check, context, &mut process, &mut thread, &mut job,
            &mut input, &mut output) } { return None; }
        // The native successful return transfers all five valid handles.
        // From this point even rejection/unwind must use Parked's reaper.
        let parked = Parked(Some(ParkedResources {
            owned: Resources { process: unsafe { OwnedHandle::from_raw_handle(process) },
                job: unsafe { OwnedHandle::from_raw_handle(job) }, io: Io::default(),
                _held_image: image, _admission: admission },
            thread: unsafe { OwnedHandle::from_raw_handle(thread) },
            input: unsafe { File::from_raw_handle(input) },
            output: unsafe { File::from_raw_handle(output) },
        }));
        check(context).then_some(parked)
    }
}

struct ParkedResources<P: Send + 'static> {
    owned: Resources<P>,
    thread: OwnedHandle,
    input: File,
    output: File,
}

#[must_use]
pub(crate) enum Outcome<P: Send + 'static, T = Vec<u8>> {
    Exited(T),
    Rejected,
    Quarantined(Retirement<P>),
}

#[must_use]
pub(crate) struct Retirement<P: Send + 'static>(Option<Resources<P>>);

struct Resources<P: Send + 'static> {
    process: OwnedHandle,
    job: OwnedHandle,
    io: Io,
    _held_image: P,
    // Drops only after positive retirement (or a known no-child failure).
    _admission: Admission,
}

static RESERVED: AtomicBool = AtomicBool::new(false);

struct Admission;
impl Admission {
    fn try_take() -> Option<Self> {
        if !rescued_lane_available() { return None; }
        RESERVED.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok()?;
        Some(Self)
    }
}
impl Drop for Admission {
    fn drop(&mut self) { RESERVED.store(false, Ordering::Release); }
}

trait Retained: Send {
    fn settled(&self) -> bool;
}
impl<P: Send + 'static> Retained for Resources<P> {
    fn settled(&self) -> bool { self.ended(0) == 1 && self.io.settled() }
}

// An unexpected drop/unwind cannot release the last pin with I/O outstanding.
// No background loop; the durable owner checks this slot before any new work
// and reclaims only on a positive root/job/IO completion observation.
fn rescue() -> &'static Mutex<Vec<Box<dyn Retained>>> {
    static RESCUE: OnceLock<Mutex<Vec<Box<dyn Retained>>>> = OnceLock::new();
    RESCUE.get_or_init(|| Mutex::new(Vec::new()))
}
fn retain<P: Send + 'static>(owned: Resources<P>) {
    if owned.settled() { return; }
    let _ = unsafe { ps_update_verifier_kill(owned.job.as_raw_handle()) };
    rescue().lock().unwrap_or_else(|poison| poison.into_inner()).push(Box::new(owned));
}
pub(crate) fn rescued_lane_available() -> bool {
    let mut held = rescue().lock().unwrap_or_else(|poison| poison.into_inner());
    held.retain(|work| !work.settled());
    held.is_empty()
}

impl<P: Send + 'static> Drop for Parked<P> {
    fn drop(&mut self) {
        if let Some(pending) = self.0.take() {
            // Unresumed and never exposed stdin/stdout: close only our ends.
            drop(pending.thread);
            drop(pending.input);
            drop(pending.output);
            retain(pending.owned);
        }
    }
}
impl<P: Send + 'static> Drop for Retirement<P> {
    fn drop(&mut self) {
        if let Some(owned) = self.0.take() { retain(owned); }
    }
}

type Input = JoinHandle<std::io::Result<()>>;
type Output = JoinHandle<std::io::Result<Box<dyn Any + Send>>>;

#[derive(Default)]
struct Io {
    write: Option<Input>,
    read: Option<Output>,
}

impl Io {
    fn settled(&self) -> bool {
        self.write.as_ref().is_none_or(JoinHandle::is_finished)
            && self.read.as_ref().is_none_or(JoinHandle::is_finished)
    }

    fn collect<T: Send + 'static>(self) -> Option<T> {
        self.write?.join().ok()?.ok()?;
        let result = self.read?.join().ok()?.ok()?;
        Some(*result.downcast::<T>().ok()?)
    }
}

impl<P: Send + 'static> Resources<P> {
    fn ended(&self, budget: u32) -> i32 {
        // Budget is capped by the platform routine. A query failure is not
        // proof of exit, and Job termination itself is not a reap.
        unsafe { ps_update_verifier_retired(self.process.as_raw_handle(), self.job.as_raw_handle(), budget) }
    }
}
impl<P: Send + 'static> Retirement<P> {
    pub(crate) fn positively_retired(&self) -> bool {
        self.0.as_ref().is_some_and(Retained::settled)
    }
}

fn remaining_ms(until: Instant, now: Instant) -> u32 {
    until.saturating_duration_since(now).as_millis().min(20) as u32
}

// Run on a dedicated owner worker. The owner retains a Quarantined value,
// preventing another job or install until root+job+both pipe tasks are retired.
pub(crate) fn supervise<P: Send + 'static>(parked: Parked<P>, bytes: Vec<u8>, cap: usize, until: Instant,
    current: impl Fn() -> bool,
) -> Outcome<P> {
    if cap == 0 || cap > 512 * 1024 { return Outcome::Rejected; }
    supervise_spooled(parked, bytes, until, current, move |output| {
        let mut data = Vec::new();
        output.take(cap as u64 + 1).read_to_end(&mut data)?;
        if data.is_empty() || data.len() > cap { return Err(std::io::ErrorKind::InvalidData.into()); }
        Ok(data)
    })
}

// Returning from spool successfully must mean actual stdout EOF. The adapter
// owns its sink until the root, job, stdin and stdout have all retired.
pub(crate) fn supervise_spooled<P: Send + 'static, T: Send + 'static>(
    mut parked: Parked<P>, bytes: Vec<u8>, until: Instant, current: impl Fn() -> bool,
    spool: impl FnOnce(File) -> std::io::Result<T> + Send + 'static,
) -> Outcome<P, T> {
    let Some(ParkedResources { owned, thread, mut input, output }) = parked.0.take()
        else { return Outcome::Rejected; };
    let mut lease = Retirement(Some(owned));
    if bytes.is_empty() || bytes.len() > 256 * 1024
        || Instant::now() >= until || !current()
    {
        drop(input);
        drop(output);
        return cancel(lease);
    }

    let owned = lease.0.as_mut().unwrap();
    owned.io.write = thread::Builder::new().name("update-companion-stdin".into())
        .spawn(move || input.write_all(&bytes)).ok(); // File drop sends EOF
    owned.io.read = thread::Builder::new().name("update-companion-stdout".into())
        .spawn(move || spool(output).map(|staged| Box::new(staged) as Box<dyn Any + Send>)).ok();
    if owned.io.write.is_none() || owned.io.read.is_none() || Instant::now() >= until
        || !unsafe { ps_update_verifier_is_member(owned.process.as_raw_handle(), owned.job.as_raw_handle()) }
        || !current() || Instant::now() >= until
        || unsafe { ResumeThread(thread.as_raw_handle()) } != 1
    { return cancel(lease); }
    drop(thread);

    loop {
        let now = Instant::now();
        if now >= until || !current() { return cancel(lease); }
        let remaining = remaining_ms(until, now);
        match owned.ended(remaining) {
            1 if owned.io.settled() => break,
            -1 => return cancel(lease),
            _ => thread::sleep(Duration::from_millis(u64::from(remaining.min(5)))),
        }
    }

    let mut exit = u32::MAX;
    if unsafe { GetExitCodeProcess(owned.process.as_raw_handle(), &mut exit) } == 0
        || exit != 0 || Instant::now() >= until || !current()
    { return Outcome::Rejected; }
    match std::mem::take(&mut owned.io).collect::<T>() {
        Some(bytes) if Instant::now() < until && current() => Outcome::Exited(bytes),
        _ => Outcome::Rejected,
    }
}

#[cfg(feature = "verified-app-updates")]
pub(crate) struct ExactVerifierExit(Vec<u8>);

#[cfg(feature = "verified-app-updates")]
impl ExactVerifierExit {
    pub(crate) fn bytes(&self) -> &[u8] { &self.0 }
}

#[cfg(feature = "verified-app-updates")]
pub(crate) fn supervise_verifier(
    parked: Parked<crate::app_update_image::VerifierImage>, wire: Vec<u8>, until: Instant,
    current: impl Fn() -> bool,
) -> Outcome<crate::app_update_image::VerifierImage, ExactVerifierExit> {
    if !parked.has_role(crate::app_update_image::Role::Verify) { return Outcome::Rejected; }
    match supervise(parked, wire, 512, until, current) {
        Outcome::Exited(bytes) => Outcome::Exited(ExactVerifierExit(bytes)),
        Outcome::Rejected => Outcome::Rejected,
        Outcome::Quarantined(work) => Outcome::Quarantined(work),
    }
}

// Separate proof-only operation. A normal verification exit can never
// become distribution output. Neither kind of exit is release admission.
pub(crate) struct ExactDistributionExit(Vec<u8>);
impl ExactDistributionExit {
    pub(crate) fn bytes(&self) -> &[u8] { &self.0 }
}

pub(crate) fn supervise_distribution(
    parked: Parked<crate::app_update_image::VerifierImage>, wire: Vec<u8>, until: Instant,
    current: impl Fn() -> bool,
) -> Outcome<crate::app_update_image::VerifierImage, ExactDistributionExit> {
    if !parked.has_role(crate::app_update_image::Role::Distribution) {
        return Outcome::Rejected;
    }
    match supervise(parked, wire, 4096, until, current) {
        Outcome::Exited(bytes) => Outcome::Exited(ExactDistributionExit(bytes)),
        Outcome::Rejected => Outcome::Rejected,
        Outcome::Quarantined(work) => Outcome::Quarantined(work),
    }
}

fn cancel<P: Send + 'static, T>(lease: Retirement<P>) -> Outcome<P, T> {
    let owned = lease.0.as_ref().unwrap();
    // Bounded termination request plus positive root/Job/pipe retirement.
    // If termination or inspection is uncertain keep the handles instead.
    let _ = unsafe { ps_update_verifier_kill(owned.job.as_raw_handle()) };
    let grace = Instant::now() + Duration::from_millis(350);
    loop {
        let now = Instant::now();
        if now >= grace { return Outcome::Quarantined(lease); }
        match owned.ended(remaining_ms(grace, now)) {
            1 if owned.io.settled() => return Outcome::Rejected,
            -1 => return Outcome::Quarantined(lease),
            _ => thread::sleep(Duration::from_millis(5)),
        }
    }
}

// Dedicated transport adapter for the reviewed typed discovery planner.
// The production-supplied factory will only be able to create the exact
// enrolled and pinned metadata role. This unbound adapter never opens URLs.
pub(crate) struct MetadataPipe<P: Send + 'static> {
    retiring: Option<Retirement<P>>,
}

impl<P: Send + 'static> MetadataPipe<P> {
    pub(crate) fn new() -> Self { Self { retiring: None } }

    pub(crate) fn read(&mut self, request: &crate::update_discovery::Request,
        scope: &crate::update_discovery::Scope<'_>,
        park_metadata: impl FnOnce() -> Option<Parked<P>>,
    ) -> Result<crate::update_discovery::Response, crate::update_discovery::Error> {
        self.read_guarded(request, scope, park_metadata, || true)
    }

    pub(crate) fn read_guarded(&mut self, request: &crate::update_discovery::Request,
        scope: &crate::update_discovery::Scope<'_>,
        park_metadata: impl FnOnce() -> Option<Parked<P>>, current: impl Fn() -> bool,
    ) -> Result<crate::update_discovery::Response, crate::update_discovery::Error> {
        use crate::update_discovery::{Error, Response};
        scope.check()?;
        if !current() { return Err(Error::Cancelled); }
        if self.retiring.as_ref().is_some_and(Retirement::positively_retired) {
            self.retiring = None;
        }
        if self.retiring.is_some() || !rescued_lane_available() {
            return Err(Error::Transfer);
        }
        let input = request.wire_command(scope)?;
        scope.check()?;
        if !current() { return Err(Error::Cancelled); }
        let child = park_metadata().ok_or(Error::Transfer)?;
        // The absolute owner deadline does not renew for another release-list
        // page or another request to this adapter. The helper's own relative
        // phase limit is an additional upper bound, not a fresh owner lease.
        match supervise(child, input, request.limit(), scope.deadline, || scope.check().is_ok() && current()) {
            Outcome::Exited(body) => {
                scope.check()?;
                // Helper emits only a complete HTTP 200 body after enforcing
                // fixed endpoint/no redirects. It remains untrusted JSON.
                Ok(Response { status: 200, final_url: request.url(), body })
            }
            Outcome::Rejected => {
                scope.check()?;
                Err(Error::Transfer)
            }
            Outcome::Quarantined(child) => {
                self.retiring = Some(child);
                Err(Error::Transfer)
            }
        }
    }
}

#[test]
fn app_update_supervisor_never_extends_absolute_budget_between_io_and_reap() {
    let now = Instant::now();
    let until = now + Duration::from_millis(100);
    assert_eq!(remaining_ms(until, now), 20);
    assert_eq!(remaining_ms(until, until - Duration::from_millis(7)), 7);
    assert_eq!(remaining_ms(until, until), 0);
    assert_eq!(remaining_ms(until, until + Duration::from_millis(1)), 0);
}


#[cfg(feature = "verified-app-updates")]
#[test]
#[ignore = "requires the freshly compiled and hash-pinned inert paired fixture, not an installed executable"]
fn app_update_composed_native_child_reaps_cancel_oversize_trailing_and_rescue() {
    use crate::app_update_image::{Role, VerifierImage};
    use sha2::{Digest, Sha256};
    use std::{path::Path, sync::{Arc, mpsc}};

    fn fixture_role(root: &Path, digest: &str, requested: Role) -> Parked<VerifierImage> {
        let image = VerifierImage::pin(&root.join("fixture-owner.exe"), requested, digest).unwrap();
        // Explicit inert fixture authority, never supplied by an app entry.
        let protected = unsafe { EnrolledCompanionAdmission::from_protected_scope(Arc::new(|| true)) };
        protected.park(image, Instant::now() + Duration::from_secs(4), Arc::new(|| true))
            .expect("exact bounded role-specific fixture launcher")
    }

    let fixture = |root: &Path, digest: &str| fixture_role(root, digest, Role::Verify);
    let source = std::env::var_os("PRESSENSE_INERT_UPDATE_CHILD").expect("fixture build path");
    let digest = std::env::var("PRESSENSE_INERT_UPDATE_CHILD_SHA256").expect("fixture source digest");
    let raw = std::fs::read(source).unwrap();
    assert_eq!(hex::encode(Sha256::digest(&raw)), digest);
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let destination = root.join("pressense-update-verifier.exe");
    std::fs::write(&destination, &raw).unwrap();
    std::fs::write(root.join("pressense-update-artifact.exe"), &raw).unwrap();
    std::fs::write(root.join("pressense-update-metadata.exe"), &raw).unwrap();
    std::fs::write(root.join("fixture-owner.exe"), b"not a running owner").unwrap();
    let until = || Instant::now() + Duration::from_secs(2);
    assert!(matches!(supervise(fixture(root, &digest), vec![b'x'], 512, until(), || false),
        Outcome::Rejected));
    assert!(matches!(supervise(fixture(root, &digest), vec![b'l'], 512, until(), || true),
        Outcome::Rejected));
    let result = supervise(fixture(root, &digest), vec![b't'], 512, until(), || true);
    assert!(matches!(result, Outcome::Exited(ref raw) if serde_json::from_slice::<serde_json::Value>(raw).is_err()));
    let result = supervise(fixture(root, &digest), vec![b'x'], 512, until(), || true);
    assert!(matches!(result, Outcome::Exited(ref bytes) if bytes == b"fixture"));

    #[cfg(feature = "verified-app-updates")]
    crate::app_update_artifact_stage::artifact_stage_native_fixture(root, |role| fixture_role(root, &digest, role));

    #[cfg(feature = "verified-app-updates")]
    {
        let location = root.to_owned();
        let exact = digest.clone();
        crate::app_update_policy::enrolled_check::test_real_companions(root,
            move |role| fixture_role(&location, &exact, role));
    }

    // Simulate a stuck owner I/O completion using real parked process/job and
    // a controlled pipe-thread placeholder. A dropped receipt cannot unpin.
    let mut child = fixture(root, &digest);
    let ParkedResources { mut owned, thread, input, output } = child.0.take().unwrap();
    drop((thread, input, output));
    let (release, unfinished) = mpsc::sync_channel(0);
    owned.io.write = Some(thread::spawn(move || { unfinished.recv().unwrap(); Ok(()) }));
    drop(Retirement(Some(owned)));
    assert!(!rescued_lane_available());
    assert!(Admission::try_take().is_none());
    assert!(std::fs::write(&destination, b"must still be pinned").is_err());
    release.send(()).unwrap();
    let settle = Instant::now() + Duration::from_secs(2);
    while !rescued_lane_available() {
        assert!(Instant::now() < settle);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(std::fs::write(&destination, b"retired").is_ok());
}
