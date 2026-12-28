//! The owner keeps discovery IDs; the view can only select a bounded slot
//! from the current list in its authenticated foreground epoch.

use std::collections::BTreeSet;
const MAX_CAMERAS: usize = 8;
const LABEL_BYTES: usize = 76;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Select {
    pub listing: u64,
    pub slot: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Projection {
    listing: u64,
    labels: Vec<String>,
    selected: Option<u8>,
    more: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiscoveryStatus {
    pub request: u64,
    pub epoch: u64,
    pub success: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TestReply {
    pub request: u64,
    pub epoch: u64,
    pub listing: u64,
    pub revision: [u8; 32],
    pub result: TestOutcome,
}

impl TestReply {
    pub(crate) fn matches(self, request: crate::view_settings::Request, revision: [u8; 32]) -> bool {
        matches!(request.edit, crate::view_settings::Edit::VerifyCamera(verify) if verify.listing == self.listing)
            && self.request == request.id && self.epoch == request.focus_epoch
            && self.revision == revision && self.revision == request.expected_revision
    }
}

impl Projection {
    pub fn verifies_selected(&self) -> Option<Verify> {
        self.selected.map(|_| Verify { listing: self.listing })
    }


    pub fn render(&self, ui: &mut eframe::egui::Ui, enabled: bool) -> Option<Select> {
        let mut chosen = None;
        if self.labels.is_empty() { ui.weak("No cameras found. Check the connection and privacy settings."); }
        for (index, label) in self.labels.iter().enumerate() {
            let selected = Some(index as u8) == self.selected;
            if ui.add_enabled(enabled && !selected, eframe::egui::Button::new(label.as_str()).selected(selected)).clicked() {
                chosen = Some(Select { listing: self.listing, slot: index as u8 });
            }
        }
        if self.more { ui.weak("More cameras are available in standard Settings."); }
        chosen
    }
}

pub(crate) struct Listing {
    generation: u64,
    focus: u64,
    revision: [u8; 32],
    choice_ids: Vec<String>,
    view: Projection,
}

impl Listing {
    pub fn id(&self) -> u64 { self.view.listing }

    pub fn from_owner(
        generation: u64, focus: u64, listing: u64, revision: [u8; 32],
        candidates: Vec<(String, String)>, saved: &str,
    ) -> Option<Self> {
        if generation == 0 || focus == 0 || listing == 0 { return None; }
        let mut ids = BTreeSet::new();
        let mut labels = Vec::new();
        let mut choice_ids = Vec::new();
        let mut more = false;
        for (id, label) in candidates.into_iter().take(32) {
            if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
                || !ids.insert(id.to_ascii_lowercase()) { continue; }
            if labels.len() == MAX_CAMERAS { more = true; break; }
            // Detect hardware identifiers after removing invisible formatting.
            let label: String = label.chars().filter(|ch| !ch.is_control() && !matches!(ch,
                '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            )).collect();
            let label = if label.contains(['\\', '/', '#', '{', '}', ':', '@'])
                || label.split(|ch: char| !ch.is_ascii_hexdigit()).any(|word| word.len() >= 16)
                { "" } else { label.as_str() };
            let display = crate::view_process::bounded_label(label, LABEL_BYTES);
            let display = display.trim();
            let display = if display.is_empty() { "Camera" } else { display };
            let suffix = format!(" ({})", labels.len() + 1);
            labels.push(format!("{display}{suffix}"));
            choice_ids.push(id);
        }
        let selected = choice_ids.iter().position(|id| id == saved).map(|value| value as u8);
        Some(Self { generation, focus, revision, choice_ids, view: Projection { listing, labels, selected, more } })
    }

    pub fn project(&self, exact_focus: (u64, u64)) -> Option<Projection> {
        (exact_focus == (self.generation, self.focus)).then(|| self.view.clone())
    }

    pub fn is_current(&self, scope: (u64, u64), revision: [u8; 32]) -> bool {
        scope == (self.generation, self.focus) && self.revision == revision
    }

    pub fn verifies_saved(
        &self, scope: (u64, u64), revision: [u8; 32], intent: Verify, saved: &str,
    ) -> bool {
        self.is_current(scope, revision) && self.view.listing == intent.listing
            && !saved.is_empty() && self.choice_ids.iter().any(|camera| camera == saved)
    }

    pub fn resolve(
        &self, exact_focus: (u64, u64), revision: [u8; 32], select: Select, idle_camera_off: bool,
    ) -> Option<&str> {
        if exact_focus != (self.generation, self.focus) || self.revision != revision ||
            self.view.listing != select.listing || !idle_camera_off { return None; }
        self.choice_ids.get(usize::from(select.slot)).map(String::as_str)
    }
}

/// The view may request one test of the already saved device, never name a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Verify { pub listing: u64 }

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum TestOutcome {
    Person, Clear, Dark, Uncertain, PermissionDenied, Busy, Missing, TimedOut, Unavailable,
}

impl TestOutcome {
    fn from_exit(code: Option<i32>) -> Self {
        match code {
            Some(40) => Self::Person,
            Some(41) => Self::Clear,
            Some(42) => Self::Dark,
            Some(43) => Self::Uncertain,
            Some(44) => Self::PermissionDenied,
            Some(45) => Self::Busy,
            Some(46) => Self::Missing,
            Some(47) => Self::TimedOut,
            _ => Self::Unavailable,
        }
    }

    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Person => "Person detected.",
            Self::Clear => "No person detected.",
            Self::Dark => "Too dark. Open the camera shutter or improve the lighting.",
            Self::Uncertain => "Couldn't confirm presence. Check camera framing and sensitivity.",
            Self::PermissionDenied => "Camera access was denied. Check Windows camera privacy settings.",
            Self::Busy => "Camera is busy. Close other apps using it and try again.",
            Self::Missing => "Camera not found. Reconnect it and find cameras again.",
            Self::TimedOut => "Camera test timed out. Check the connection before trying again.",
            Self::Unavailable => "Camera test unavailable. Check the installed camera components.",
        }
    }
}

pub(crate) fn test_saved_choice(
    helper: &std::path::Path, saved: &str, away_sensitivity: u64, return_sensitivity: u64,
    attempt: impl FnOnce(&mut std::process::Command) -> Option<std::process::ExitStatus>,
) -> TestOutcome {
    if saved.len() != 64 || !saved.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || !(1..=100).contains(&away_sensitivity) || !(1..=100).contains(&return_sensitivity) {
        return TestOutcome::Unavailable;
    }
    let mut command = crate::native::command(helper);
    command.args(["camera-test", saved, &away_sensitivity.to_string(), &return_sensitivity.to_string()]);
    TestOutcome::from_exit(attempt(&mut command).and_then(|status| status.code()))
}

type Devices = Vec<(String, String)>;

use std::{sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant}};

/// The worker, not the view, owns the permit through actual native retirement.
static CAMERA_FLIGHT: Mutex<()> = Mutex::new(());

pub(crate) struct CameraJob<T> {
    until: Instant,
    stop: Arc<AtomicBool>,
    report: mpsc::Receiver<Option<T>>,
}

pub(crate) type Discovery = CameraJob<Devices>;

impl Discovery {
    pub fn launch(helper: std::path::PathBuf, repaint: eframe::egui::Context) -> Option<Self> {
        Self::start(repaint, Duration::from_secs(4), "camera list only", move |until, stop| {
            crate::native::camera_devices_using(
                &helper, true, |command| crate::owner::run_bounded(command, until, stop)).ok()
        })
    }
}

static TEST_ACTIVE: AtomicBool = AtomicBool::new(false);
static TEST_REVOKED: AtomicBool = AtomicBool::new(false);
static TEST_RETIREMENT_UNKNOWN: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! { static INJECTED_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

#[cfg(test)]
pub(crate) fn with_test_active<R>(test: impl FnOnce() -> R) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { INJECTED_ACTIVE.with(|value| value.set(false)); }
    }
    INJECTED_ACTIVE.with(|value| value.set(true));
    let _reset = Reset;
    test()
}

pub(crate) fn test_active() -> bool {
    #[cfg(test)]
    if INJECTED_ACTIVE.with(std::cell::Cell::get) { return true; }
    TEST_ACTIVE.load(Ordering::Acquire) || TEST_RETIREMENT_UNKNOWN.load(Ordering::Acquire)
}

pub(crate) fn revoke_test() {
    if TEST_ACTIVE.load(Ordering::Acquire) { TEST_REVOKED.store(true, Ordering::Release); }
}


#[cfg(not(test))]
struct TestPermit;
#[cfg(not(test))]
impl TestPermit {
    fn reserve() -> Option<Self> {
        if TEST_RETIREMENT_UNKNOWN.load(Ordering::Acquire) { return None; }
        TEST_ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok()?;
        TEST_REVOKED.store(false, Ordering::Release);
        Some(Self)
    }
}
#[cfg(not(test))]
impl Drop for TestPermit {
    fn drop(&mut self) { TEST_ACTIVE.store(false, Ordering::Release); }
}

#[cfg(not(test))]
pub(crate) struct Verification {
    job: CameraJob<TestOutcome>,
    waiting_resume: mpsc::Receiver<()>,
    resume: mpsc::SyncSender<bool>,
}

#[cfg(not(test))]
impl Verification {
    pub fn verify(
        helper: std::path::PathBuf, saved: String, away: u64, returning: u64,
        repaint: eframe::egui::Context, allowed: crate::alerts::PreviewGuard,
    ) -> Option<Self> {
        let permit = TestPermit::reserve()?;
        let (wait_owner, waiting_resume) = mpsc::sync_channel(1);
        let (resume, owner_allows) = mpsc::sync_channel(1);
        let wake_owner = repaint.clone();
        // Existing native manual check: 1.2s first sample, 2.5s burst, 2.2s cleanup.
        let job = CameraJob::start(repaint, Duration::from_secs(7), "verify saved camera", move |until, cancelled| {
            let _permit = permit;
            Some(test_saved_choice(&helper, &saved, away, returning, |command| {
                supervise_camera(command, until, cancelled, &*allowed, || {
                    // The owner must validate the live profile and Quit state
                    // after creation, not merely grant preflight approval.
                    if wait_owner.try_send(()).is_err() { return false; }
                    wake_owner.request_repaint();
                    owner_allows.recv_timeout(until.saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(750))).ok() == Some(true)
                })
            }))
        })?;
        Some(Self { job, waiting_resume, resume })
    }

    pub fn allow_resume(&self, exact_scope: bool) {
        if self.waiting_resume.try_recv().is_ok() { let _ = self.resume.try_send(exact_scope); }
    }

    pub fn poll(&self) -> Option<Option<TestOutcome>> { self.job.poll() }

}

fn supervise_camera(
    command: &std::process::Command, until: Instant, cancelled: &AtomicBool, allowed: &dyn Fn() -> bool,
    owner_after_spawn: impl FnOnce() -> bool,
) -> Option<std::process::ExitStatus> {
    use std::os::windows::{ffi::OsStrExt, io::{AsRawHandle, FromRawHandle, OwnedHandle}, process::ExitStatusExt};
    use windows_sys::Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{GetExitCodeProcess, ResumeThread, WaitForSingleObject},
    };
    unsafe extern "C" {
        fn ps_view_camera_launch(exe: *const u16, id: *const u16, away: u32, returning: u32,
            process: *mut HANDLE, thread: *mut HANDLE, lifetime: *mut HANDLE) -> bool;
        fn ps_view_camera_tree_count(job: HANDLE) -> u32;
        fn ps_view_camera_terminate(job: HANDLE);
    }
    let mut args = command.get_args();
    if args.next()?.to_str()? != "camera-test" { return None; }
    let to_wide = |value: &std::ffi::OsStr| {
        let raw: Vec<_> = value.encode_wide().collect();
        (!raw.contains(&0)).then(|| raw.into_iter().chain([0]).collect::<Vec<_>>())
    };
    let path = to_wide(command.get_program())?;
    let id = to_wide(args.next()?)?;
    let away = args.next()?.to_str()?.parse().ok()?;
    let returning = args.next()?.to_str()?.parse().ok()?;
    let in_scope = || !cancelled.load(Ordering::Acquire) && Instant::now() < until
        && !TEST_REVOKED.load(Ordering::Acquire) && allowed() && !cancelled.load(Ordering::Acquire)
        && !TEST_REVOKED.load(Ordering::Acquire) && Instant::now() < until;
    if args.next().is_some() || !in_scope() { return None; }
    let (mut proc, mut thread, mut lifetime) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
    if !unsafe { ps_view_camera_launch(path.as_ptr(), id.as_ptr(), away, returning, &mut proc, &mut thread, &mut lifetime) } {
        return None;
    }
    // All outputs are owned, noninherited handles from the successful launch.
    let (process, startup, job) = unsafe {
        (OwnedHandle::from_raw_handle(proc), OwnedHandle::from_raw_handle(thread), OwnedHandle::from_raw_handle(lifetime))
    };
    let mut exit = None;
    if owner_after_spawn() && in_scope() && unsafe { ResumeThread(startup.as_raw_handle()) } != u32::MAX {
        loop {
            if !in_scope() { break; }
            match unsafe { WaitForSingleObject(process.as_raw_handle(), 25) } {
                WAIT_TIMEOUT => {}
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    if unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } != 0 {
                        exit = Some(std::process::ExitStatus::from_raw(code));
                    }
                    break;
                }
                _ => break,
            }
        }
    }
    // Even an exited helper may still have a kernel-managed descendant.
    // Hold CAMERA_FLIGHT until the job is actually empty. If retirement is
    // delayed, the resident already timed out and remains responsive.
    if unsafe { ps_view_camera_tree_count(job.as_raw_handle()) } != 0 {
        unsafe { ps_view_camera_terminate(job.as_raw_handle()) };
    }
    let retire_by = Instant::now() + Duration::from_secs(3);
    loop {
        match unsafe { ps_view_camera_tree_count(job.as_raw_handle()) } {
            0 if unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } == WAIT_OBJECT_0 => break,
            count if count == u32::MAX || Instant::now() >= retire_by => {
                // Closing the job still requests cleanup. Do not mistake that
                // for observed retirement or allow a new capture this session.
                TEST_RETIREMENT_UNKNOWN.store(true, Ordering::Release);
                return None;
            }
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    exit.filter(|_| in_scope())
}

impl<T: Send + 'static> CameraJob<T> {
    fn start(
        repaint: eframe::egui::Context, budget: Duration, name: &str,
        run: impl FnOnce(Instant, &AtomicBool) -> Option<T> + Send + 'static,
    ) -> Option<Self> {
        let until = Instant::now() + budget;
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let (sent, report) = mpsc::sync_channel(1);
        let worker = repaint.clone();
        std::thread::Builder::new().name(name.into()).spawn(move || {
            let response = CAMERA_FLIGHT.try_lock().ok().and_then(|_guard| {
                if cancel.load(Ordering::Acquire) || Instant::now() >= until { return None; }
                run(until, &cancel)
            });
            if !cancel.load(Ordering::Acquire) && Instant::now() < until { let _ = sent.send(response); }
            drop(sent);
            worker.request_repaint();
        }).ok()?;
        repaint.request_repaint_after(budget);
        Some(Self { until, stop, report })
    }

    pub fn poll(&self) -> Option<Option<T>> {
        if Instant::now() >= self.until { return Some(None); }
        match self.report.try_recv() {
            Ok(reply) => Some(reply),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(None),
        }
    }
}

impl<T> Drop for CameraJob<T> {
    fn drop(&mut self) { self.stop.store(true, Ordering::Release); }
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    #[ignore = "requires local rustc and the native Windows process-boundary fixture"]
    fn actual_native_camera_job_retires_an_inert_nested_helper() {
        use std::{os::windows::{ffi::OsStrExt, io::{AsRawHandle, FromRawHandle, OwnedHandle}}, path::Path};
        use windows_sys::Win32::{Foundation::{HANDLE, WAIT_OBJECT_0}, System::Threading::{ResumeThread, WaitForSingleObject}};
        unsafe extern "C" {
            fn ps_view_camera_launch(exe: *const u16, id: *const u16, away: u32, returning: u32,
                process: *mut HANDLE, thread: *mut HANDLE, lifetime: *mut HANDLE) -> bool;
            fn ps_view_camera_tree_count(job: HANDLE) -> u32;
            fn ps_view_camera_terminate(job: HANDLE);
        }
        let scratch = tempfile::tempdir().unwrap();
        let source = scratch.path().join("camera-process-fixture.rs");
        let compiled = scratch.path().join("camera-process-fixture.exe");
        std::fs::write(&source, r#"
            use std::{process::Command, time::Duration, os::windows::process::CommandExt};
            fn main() {
                match std::env::args().nth(1).as_deref() {
                    Some("camera-test") => {
                        let exe = std::env::current_exe().unwrap();
                        let mut child = Command::new(exe).arg("--inert-descendant").creation_flags(0x08000000)
                            .spawn().unwrap();
                        std::thread::sleep(Duration::from_secs(6));
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    Some("--inert-descendant") => std::thread::sleep(Duration::from_secs(6)),
                    _ => std::process::exit(2),
                }
            }
        "#).unwrap();
        assert!(crate::native::command(Path::new("rustc")).arg(&source).arg("-o").arg(&compiled).status().unwrap().success());
        let exe: Vec<_> = compiled.as_os_str().encode_wide().chain([0]).collect();
        let id: Vec<_> = "a".repeat(64).encode_utf16().chain([0]).collect();
        let (mut process, mut thread, mut job) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        assert!(unsafe { ps_view_camera_launch(exe.as_ptr(), id.as_ptr(), 40, 60, &mut process, &mut thread, &mut job) });
        let handles = unsafe {
            (OwnedHandle::from_raw_handle(process), OwnedHandle::from_raw_handle(thread), OwnedHandle::from_raw_handle(job))
        };
        let job = handles.2.as_raw_handle();
        assert_eq!(unsafe { ps_view_camera_tree_count(job) }, 1);
        assert_ne!(unsafe { ResumeThread(handles.1.as_raw_handle()) }, u32::MAX);
        let start_by = Instant::now() + Duration::from_secs(2);
        while unsafe { ps_view_camera_tree_count(job) } != 2 && Instant::now() < start_by {
            std::thread::sleep(Duration::from_millis(10));
        }
        let descendants_seen = unsafe { ps_view_camera_tree_count(job) };
        unsafe { ps_view_camera_terminate(job) };
        let reap_by = Instant::now() + Duration::from_secs(2);
        while unsafe { ps_view_camera_tree_count(job) } != 0 && Instant::now() < reap_by {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(descendants_seen, 2, "must prove the job contains the live child as well as its parent");
        assert_eq!(unsafe { ps_view_camera_tree_count(job) }, 0);
        assert_eq!(unsafe { WaitForSingleObject(handles.0.as_raw_handle(), 1000) }, WAIT_OBJECT_0);
    }

    #[test]
    fn camera_test_acknowledgement_requires_the_original_profile_and_listing() {
        use crate::view_settings::{Edit, Request};
        let request = Request { generation: 2, focus_epoch: 7, id: 6,
            expected_revision: [4;32], edit: Edit::VerifyCamera(Verify { listing: 8 }) };
        let reply = TestReply { request: 6, epoch: 7, listing: 8, revision: [4;32], result: TestOutcome::Dark };
        assert!(reply.matches(request, [4;32]));
        assert!(!reply.matches(request, [5;32]));
        assert!(!reply.matches(Request { edit: Edit::VerifyCamera(Verify { listing: 9 }), ..request }, [4;32]));
        assert!(!reply.matches(Request { focus_epoch: 8, ..request }, [4;32]));
    }

    #[test]
    fn actual_native_job_requires_owner_reclear_after_suspended_spawn() {
        let fixture = std::env::current_exe().unwrap();
        let reviewed = AtomicBool::new(false);
        let native_polls = std::sync::atomic::AtomicUsize::new(0);
        let result = test_saved_choice(&fixture, &"a".repeat(64), 42, 64, |command| {
            let native_valid = || { native_polls.fetch_add(1, Ordering::AcqRel); true };
            supervise_camera(command, Instant::now() + Duration::from_secs(2), &AtomicBool::new(false),
                &native_valid, || { reviewed.store(true, Ordering::Release); false })
        });
        assert!(reviewed.load(Ordering::Acquire), "owner receipt must follow real process creation");
        assert_eq!(native_polls.load(Ordering::Acquire), 1, "denial must prevent resume");
        assert_eq!(result, TestOutcome::Unavailable);
    }

    #[test]
    fn actual_native_job_reaps_a_suspended_test_harness_when_foreground_is_lost() {
        // Never resumes: use the known compiled test harness as the input executable
        // and revoke scope on the second check, after successful atomic process creation.
        let fixture = std::env::current_exe().unwrap();
        let probes = std::sync::atomic::AtomicUsize::new(0);
        let denied = test_saved_choice(&fixture, &"a".repeat(64), 42, 64, |command| {
            let allowed = || probes.fetch_add(1, Ordering::AcqRel) == 0;
            supervise_camera(command, Instant::now() + Duration::from_secs(2), &AtomicBool::new(false), &allowed, || true)
        });
        assert_eq!(denied, TestOutcome::Unavailable);
        assert_eq!(probes.load(Ordering::Acquire), 2, "the native job must have reached the post-create check");
    }

    #[test]
    fn retiring_camera_job_keeps_exclusive_lane_after_view_cancellation() {
        use std::sync::atomic::AtomicUsize;
        let (reached, waiting) = mpsc::sync_channel(0);
        let (_release, hold) = mpsc::sync_channel::<()>(0);
        let (observed, stopped) = mpsc::sync_channel(1);
        let first = CameraJob::start(eframe::egui::Context::default(), Duration::from_secs(2), "camera fixture",
            move |_, stop| {
                let _ = reached.send(());
                let _ = hold.recv_timeout(Duration::from_secs(2));
                let _ = observed.send(stop.load(Ordering::Acquire));
                Some(TestOutcome::Person)
            }).unwrap();
        waiting.recv_timeout(Duration::from_secs(1)).unwrap();
        drop(first);
        let count = Arc::new(AtomicUsize::new(0));
        let attempted = count.clone();
        let overlap = CameraJob::start(eframe::egui::Context::default(), Duration::from_secs(1), "overlap fixture",
            move |_, _| { attempted.fetch_add(1, Ordering::AcqRel); Some(TestOutcome::Clear) }).unwrap();
        assert!(matches!(overlap.report.recv_timeout(Duration::from_secs(1)), Ok(None)));
        assert_eq!(count.load(Ordering::Acquire), 0);
        drop(_release);
        assert_eq!(stopped.recv_timeout(Duration::from_secs(1)).unwrap(), true);
    }

    #[test]
    fn manual_camera_test_uses_saved_values_and_returns_only_a_typed_outcome() {
        use std::{os::windows::process::ExitStatusExt, path::Path, process::ExitStatus};
        let helper = Path::new("unused-with-fixture");
        let saved = "a".repeat(64);
        let result = test_saved_choice(helper, &saved, 45, 65, |command| {
            let args: Vec<_> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
            assert_eq!(args, ["camera-test", saved.as_str(), "45", "65"]);
            Some(ExitStatus::from_raw(42))
        });
        assert_eq!(result, TestOutcome::Dark);
        assert!(!result.message().contains(&saved));
        assert_eq!(test_saved_choice(helper, &saved, 0, 65, |_| panic!("invalid threshold must not start")),
            TestOutcome::Unavailable);
        assert_eq!(test_saved_choice(helper, "not-a-camera", 45, 65, |_| panic!("unknown camera must not start")),
            TestOutcome::Unavailable);
        assert_eq!(test_saved_choice(helper, &saved, 45, 65, |_| Some(ExitStatus::from_raw(99))),
            TestOutcome::Unavailable);
        assert!(serde_json::from_str::<Verify>(r#"{"listing":1,"device":"untrusted"}"#).is_err());
    }

    #[test]
    fn camera_discovery_uses_list_only_and_ignores_malformed_native_rows() {
        use std::{os::windows::process::ExitStatusExt, path::Path, process::{ExitStatus, Output}};
        let opaque = "a".repeat(64);
        let devices = crate::native::camera_devices_using(Path::new("inert"), true, |command| {
            let args: Vec<_> = command.get_args().map(|value| value.to_string_lossy().into_owned()).collect();
            assert_eq!(args, ["cameras"]);
            Ok(Output { status: ExitStatus::from_raw(0), stderr: Vec::new(),
                stdout: format!("not-an-id\tBad\n{opaque}\tFixture camera\n").into_bytes() })
        }).unwrap();
        assert_eq!(devices, [(opaque, "Fixture camera".to_owned())]);
    }

    #[test]
    fn strict_camera_discovery_distinguishes_empty_from_invalid_output() {
        use std::{os::windows::process::ExitStatusExt, path::Path, process::{ExitStatus, Output}};
        let decode = |stdout: Vec<u8>| crate::native::camera_devices_using(Path::new("inert"), true, |_| {
            Ok(Output { status: ExitStatus::from_raw(0), stderr: Vec::new(), stdout })
        });
        assert!(decode(Vec::new()).unwrap().is_empty());
        assert!(decode(b"invalid row\n".to_vec()).is_err());
        assert!(decode(format!("{}\tInvalid uppercase\n", "A".repeat(64)).into_bytes()).is_err());
    }

    #[test]
    fn formatted_identifiers_do_not_become_friendly_labels_after_sanitizing() {
        let id = "a".repeat(64);
        let formatted = id.chars().map(|ch| format!("{ch}\u{202e}\u{200d}")).collect::<String>();
        let listing = Listing::from_owner(1, 1, 1, [1; 32], vec![(id, formatted)], "").unwrap();
        assert_eq!(listing.project((1, 1)).unwrap().labels, ["Camera (1)"]);
    }

    #[test]
    fn camera_slots_are_bounded_redacted_and_revoke_on_scope_or_revision_change() {
        let exact = (5, 8);
        let revision = [7; 32];
        let id = |i: usize| format!("{i:064x}");
        let mut devices = vec![("not-a-native-id".into(), "forged".into())];
        devices.extend((1..10).map(|n| (id(n), format!("Desk\ncam {}", "é".repeat(70)))));
        devices.insert(2, (id(1), "duplicate".into()));
        let saved = id(2);
        let listing = Listing::from_owner(exact.0, exact.1, 14, revision, devices, &saved).unwrap();
        let projected = listing.project(exact).unwrap();
        assert_eq!(projected.labels.len(), MAX_CAMERAS);
        assert!(projected.more);
        assert_eq!(projected.selected, Some(1));
        assert!(projected.labels.iter().all(|label| label.len() <= LABEL_BYTES + 4 && !label.contains('\n')));
        let text = serde_json::to_string(&projected).unwrap();
        assert!(!text.contains(&saved) && !text.contains("forged") && !text.contains("duplicate"));
        assert!(listing.verifies_saved(exact, revision, Verify { listing: 14 }, &saved));
        assert!(!listing.verifies_saved(exact, revision, Verify { listing: 15 }, &saved));
        assert!(!listing.verifies_saved((exact.0, exact.1 + 1), revision, Verify { listing: 14 }, &saved));
        assert!(!listing.verifies_saved(exact, revision, Verify { listing: 14 }, &id(63)));
        let valid = Select { listing: 14, slot: 1 };
        assert_eq!(listing.resolve(exact, revision, valid, true), Some(saved.as_str()));
        assert!(listing.project((exact.0, exact.1 + 1)).is_none());
        assert!(listing.resolve(exact, [8; 32], valid, true).is_none());
        assert!(listing.resolve(exact, revision, valid, false).is_none());
        assert!(listing.resolve(exact, revision, Select { listing: 15, slot: 1 }, true).is_none());
        assert!(listing.resolve(exact, revision, Select { listing: 14, slot: u8::MAX }, true).is_none());
        assert!(serde_json::from_str::<Select>(r#"{"listing":14,"slot":1,"test_camera":true}"#).is_err());
    }
}
