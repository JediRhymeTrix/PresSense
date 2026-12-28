//! Debug-only authenticated named stream for the transient settings experiment.
use sha2::{Digest, Sha256};
use std::{
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, io::{AsRawHandle, FromRawHandle, OwnedHandle}},
    ptr,
    sync::Arc,
};
use windows_sys::Win32::Foundation::{HANDLE, ERROR_BROKEN_PIPE, ERROR_HANDLE_EOF, ERROR_NO_DATA};

unsafe extern "C" {
    fn ps_view_named_launch(exe: *const u16, nonce: *const u16, process: *mut HANDLE, job: *mut HANDLE,
        pipe: *mut HANDLE, image: *mut HANDLE, deadline: *mut u64, fixture: i32) -> u32;
    fn ps_view_named_accept(pipe: HANDLE, process: HANDLE, image: HANDLE, stop: HANDLE, nonce: *const u16, build: *const u8, deadline: u64, fixture: i32) -> i32;
    fn ps_view_named_connect(nonce: *const u16, pid: u32, birth: u64, deadline: u64, build: *const u8,
        pipe: *mut HANDLE, owner: *mut HANDLE, fixture: i32) -> i32;
    fn ps_view_health_scope(pipe: HANDLE, owner: HANDLE, granted: i32) -> i32;
    fn ps_view_make_stop() -> HANDLE;
    fn ps_view_signal_stop(stop: HANDLE);
    fn ps_view_named_terminate_job(job: HANDLE) -> i32;
    fn ps_view_named_job_empty(job: HANDLE) -> i32;
    fn ps_view_named_now() -> u64;
    fn ps_view_named_io(pipe: HANDLE, stop: HANDLE, sending: i32, data: *const u8,
        size: u32, count: *mut u32, deadline: u64) -> u32;
}

pub(crate) const CHILD: &str = "--internal-named-readonly-view";
pub(crate) const HOLDOUT_FIXTURE: &str = "--internal-exact-holdout-fixture";
pub(crate) const HOLDOUT_CHILD: &str = "--internal-exact-holdout-worker";
pub(crate) const TUNE_FIXTURE: &str = "--internal-exact-tune-fixture";
pub(crate) const TUNE_CHILD: &str = "--internal-exact-tune-worker";
pub(crate) const HEALTH_FIXTURE: &str = "--internal-setup-health-fixture";
pub(crate) const HEALTH_CHILD: &str = "--internal-setup-health-worker";
pub(crate) const HEADLESS_CHILD: &str = "--internal-named-readonly-headless";

pub(crate) fn native_tick() -> u64 { unsafe { ps_view_named_now() } }

fn utf16(part: &OsStr) -> Vec<u16> { part.encode_wide().chain([0]).collect() }

/// Digest of the version and sealed build label, not of the executable bytes.
/// Native peer authentication separately checks the retained file identity.
pub(crate) fn build_label_digest() -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(env!("CARGO_PKG_VERSION").as_bytes());
    digest.update([0]);
    digest.update(option_env!("PRESSENSE_BUILD_ID").unwrap_or("local-debug").as_bytes());
    digest.finalize().into()
}

fn stop_event() -> io::Result<Arc<OwnedHandle>> {
    let handle = unsafe { ps_view_make_stop() };
    if handle.is_null() { return Err(io::Error::last_os_error()); }
    Ok(Arc::new(unsafe { OwnedHandle::from_raw_handle(handle) }))
}

#[derive(Clone)]
pub(crate) struct Cancel(Arc<OwnedHandle>);

impl Cancel {
    pub fn signal(&self) { unsafe { ps_view_signal_stop(self.0.as_raw_handle()); } }
}

#[derive(Clone)]
pub(crate) struct Stream {
    pipe: Arc<OwnedHandle>,
    stop: Cancel,
    deadline: u64,
}

impl Stream {
    fn read_bytes(&self, data: &mut [u8]) -> io::Result<usize> {
        self.transfer(false, data.as_mut_ptr(), data.len())
    }

    fn transfer(&self, sending: bool, buffer: *const u8, len: usize) -> io::Result<usize> {
        if len == 0 { return Ok(0); }
        let mut count = 0;
        // Read callers pass a writable destination; writes pass read-only bytes.
        // The C ABI takes a const pointer and never mutates write-side data.
        let code = unsafe { ps_view_named_io(self.pipe.as_raw_handle(), self.stop.0.as_raw_handle(),
            i32::from(sending), buffer, len.min(4096) as u32, &mut count, self.deadline) };
        match code {
            0 => Ok(count as usize),
            ERROR_BROKEN_PIPE | ERROR_HANDLE_EOF | ERROR_NO_DATA if !sending => Ok(0),
            _ => Err(io::Error::from_raw_os_error(code as i32)),
        }
    }

    pub fn cancel(&self) -> Cancel { self.stop.clone() }

    pub fn with_deadline(mut self, tick: u64) -> Self {
        self.deadline = tick;
        self
    }

    pub fn with_timeout(mut self, millis: u32) -> Self {
        self.deadline = unsafe { ps_view_named_now() }.saturating_add(u64::from(millis.min(10_000)));
        self
    }

    pub fn health_scope(&self, owner: &OwnedHandle, granted: bool) -> bool {
        unsafe { ps_view_health_scope(self.pipe.as_raw_handle(), owner.as_raw_handle(), i32::from(granted)) != 0 }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> { self.read_bytes(buf) }
}
impl Write for Stream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> { self.transfer(true, data.as_ptr(), data.len()) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

pub(crate) struct PendingPeer {
    stream: Stream,
    _pinned_image: OwnedHandle,
    nonce: Vec<u16>,
    deadline: u64,
    role: i32,
}

impl PendingPeer {
    pub fn cancel(&self) -> Cancel { self.stream.cancel() }

    // Invoke on the supervisor's worker only. No application frame can leave
    // this object's private handle before both sides authenticate and exchange Hello.
    pub fn accept(self, child: &OwnedHandle) -> io::Result<Stream> {
        let connected = unsafe { ps_view_named_accept(self.stream.pipe.as_raw_handle(),
            child.as_raw_handle(), self._pinned_image.as_raw_handle(), self.stream.stop.0.as_raw_handle(), self.nonce.as_ptr(),
            build_label_digest().as_ptr(), self.deadline, self.role) };
        if connected == 0 { return Err(io::ErrorKind::PermissionDenied.into()); }
        Ok(self.stream)
    }
}

pub(crate) fn launch(fixture: bool) -> io::Result<(Arc<OwnedHandle>, OwnedHandle, PendingPeer)> {
    launch_role(i32::from(fixture))
}

pub(crate) fn request_job_stop(job: &OwnedHandle) {
    let _ = unsafe { ps_view_named_terminate_job(job.as_raw_handle()) };
}

pub(crate) fn health_job_empty(job: &OwnedHandle) -> bool {
    unsafe { ps_view_named_job_empty(job.as_raw_handle()) != 0 }
}

pub(crate) fn launch_holdout(fixture: bool) -> io::Result<(Arc<OwnedHandle>, OwnedHandle, PendingPeer)> { launch_role(6 + i32::from(fixture)) }

pub(crate) fn launch_tune(fixture: bool) -> io::Result<(Arc<OwnedHandle>, OwnedHandle, PendingPeer)> { launch_role(4 + i32::from(fixture)) }

pub(crate) fn launch_health(fixture: bool) -> io::Result<(Arc<OwnedHandle>, OwnedHandle, PendingPeer)> { launch_role(2 + i32::from(fixture)) }

fn launch_role(role: i32) -> io::Result<(Arc<OwnedHandle>, OwnedHandle, PendingPeer)> {
    let exe = utf16(std::env::current_exe()?.as_os_str());
    let mut nonce = [0; 16];
    getrandom::getrandom(&mut nonce).map_err(|_| io::ErrorKind::Other)?;
    let nonce: Vec<u16> = hex::encode(nonce).encode_utf16().chain([0]).collect();
    let (mut process, mut job, mut pipe, mut image, mut deadline) =
        (ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), 0);
    let stop = Cancel(stop_event()?);
    let code = unsafe { ps_view_named_launch(exe.as_ptr(), nonce.as_ptr(), &mut process, &mut job,
        &mut pipe, &mut image, &mut deadline, role) };
    if code != 0 { return Err(io::Error::from_raw_os_error(code as i32)); }
    // Native function transfers exactly these four noninheritable handles on success.
    unsafe {
        Ok((Arc::new(OwnedHandle::from_raw_handle(process)), OwnedHandle::from_raw_handle(job),
            PendingPeer { stream: Stream { pipe: Arc::new(OwnedHandle::from_raw_handle(pipe)), stop, deadline: 0 },
                _pinned_image: OwnedHandle::from_raw_handle(image), nonce, deadline, role }))
    }
}

pub(crate) fn connect(args: &[OsString], fixture: bool) -> io::Result<(Stream, OwnedHandle)> {
    connect_role(args, i32::from(fixture))
}

pub(crate) fn connect_holdout(args: &[OsString], fixture: bool) -> io::Result<(Stream, OwnedHandle)> { connect_role(args, 6 + i32::from(fixture)) }

pub(crate) fn connect_tune(args: &[OsString], fixture: bool) -> io::Result<(Stream, OwnedHandle)> { connect_role(args, 4 + i32::from(fixture)) }

pub(crate) fn connect_health(args: &[OsString], fixture: bool) -> io::Result<(Stream, OwnedHandle)> { connect_role(args, 2 + i32::from(fixture)) }

fn connect_role(args: &[OsString], role: i32) -> io::Result<(Stream, OwnedHandle)> {
    let [_, nonce, pid, birth, deadline] = args else { return Err(io::ErrorKind::InvalidInput.into()); };
    let nonce = utf16(nonce);
    let pid = pid.to_str().and_then(|v| v.parse().ok()).ok_or(io::ErrorKind::InvalidInput)?;
    let birth = birth.to_str().and_then(|v| v.parse().ok()).ok_or(io::ErrorKind::InvalidInput)?;
    let deadline = deadline.to_str().and_then(|v| v.parse().ok()).ok_or(io::ErrorKind::InvalidInput)?;
    let (mut pipe, mut owner) = (ptr::null_mut(), ptr::null_mut());
    let stop = Cancel(stop_event()?);
    let connected = unsafe { ps_view_named_connect(nonce.as_ptr(), pid, birth, deadline,
        build_label_digest().as_ptr(), &mut pipe, &mut owner, role) };
    if connected == 0 { return Err(io::ErrorKind::PermissionDenied.into()); }
    unsafe { Ok((Stream { pipe: Arc::new(OwnedHandle::from_raw_handle(pipe)), stop, deadline: 0 }, OwnedHandle::from_raw_handle(owner))) }
}

