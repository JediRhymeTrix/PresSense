//! Private single-operation Setup Health peer. This is not a renderer or CLI.
use crate::firmware::Board;
use std::{ffi::{c_void, OsString}, io::{self, Read, Write}, os::windows::io::{AsRawHandle, OwnedHandle}, sync::Arc, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{GetExitCodeProcess, WaitForSingleObject}};

// Shared with src/windows_exact_health.hpp. This local POD is never directly
// serialized: the authenticated wire carries separately checked fields.
#[repr(C)]
pub(crate) struct NativeRoute {
    interface_path: [u16; 512],
    interface_path_units: u32,
    port: [u8; 16],
    port_bytes: u32,
    board: [u8; 16],
    board_bytes: u32,
    firmware: [u8; 48],
    firmware_bytes: u32,
}

impl NativeRoute {
    fn from_grant(path: &[u16], port: &[u8], board: &[u8], version: &[u8]) -> Option<Self> {
        let digits = port.strip_prefix(b"COM")?;
        if !(1..=4).contains(&digits.len()) || digits[0] == b'0' || !digits.iter().all(u8::is_ascii_digit)
            || !matches!(board, b"" | b"esp32c3" | b"esp32s3")
            || version.is_empty() || version.len() > 48
            || !version.iter().all(|ch| ch.is_ascii_alphanumeric() || b".+-".contains(ch))
            || path.len() > 512 || path.len() <= 4
            || path[..4] != [92, 92, 63, 92]
            || !path.iter().all(|&ch| (33..=126).contains(&ch)) {
            return None;
        }
        let mut out = Self { interface_path: [0; 512], interface_path_units: path.len() as u32,
            port: [0; 16], port_bytes: port.len() as u32, board: [0; 16], board_bytes: board.len() as u32,
            firmware: [0; 48], firmware_bytes: version.len() as u32 };
        out.interface_path[..path.len()].copy_from_slice(path);
        out.port[..port.len()].copy_from_slice(port);
        out.board[..board.len()].copy_from_slice(board);
        out.firmware[..version.len()].copy_from_slice(version);
        Some(out)
    }
}

const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<NativeRoute>() == 1120);
    assert!(offset_of!(NativeRoute, interface_path_units) == 1024);
    assert!(offset_of!(NativeRoute, firmware_bytes) == 1116);
};

unsafe extern "C" {
    fn pressense_private_windows_watch_serial_interfaces() -> *mut c_void;
    fn pressense_private_windows_serial_interfaces_current(watch: *const c_void) -> u32;
    fn pressense_private_windows_unwatch_serial_interfaces(watch: *mut c_void);
    fn pressense_private_windows_check_health(
        context: *mut core::ffi::c_void,
        resolve: unsafe extern "C" fn(*mut core::ffi::c_void, *mut NativeRoute) -> u32,
        allowed: unsafe extern "C" fn(*mut core::ffi::c_void) -> u32,
    ) -> u32;
    fn pressense_private_windows_check_setup_compatible(
        context: *mut c_void,
        resolve: unsafe extern "C" fn(*mut c_void, *mut NativeRoute) -> u32,
        allowed: unsafe extern "C" fn(*mut c_void) -> u32,
        board: *mut u32,
    ) -> u32;
    fn pressense_private_windows_check_health_observe_board(
        context: *mut c_void,
        resolve: unsafe extern "C" fn(*mut c_void, *mut NativeRoute) -> u32,
        allowed: unsafe extern "C" fn(*mut c_void) -> u32,
        board: *mut u32,
    ) -> u32;
}

fn invalid() -> io::Error { io::ErrorKind::InvalidData.into() }
const CLASS_WATCH_READY: u8 = 1;
const DISPATCH: u8 = 2;
const HEALTH_RESULT: u8 = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct HealthReport {
    code: u8,
    board: Option<Board>,
    alpha13: bool,
}
impl HealthReport {
    fn decode(code: u32, board: u32) -> Option<Self> {
        let recognized = match board { 0 => None, 1 => Some(Board::C3), 2 | 3 => Some(Board::S3), _ => return None };
        if code > 7 || (code == 4) != recognized.is_some() { return None; }
        Some(Self { code: code as u8, board: recognized, alpha13: board == 3 })
    }

    fn write(self, pipe: &mut impl Write, request: u64) -> io::Result<()> {
        pipe.write_all(&frame(HEALTH_RESULT, request, self.code))?;
        pipe.write_all(&[match self.board { None => 0, Some(Board::C3) => 1, Some(Board::S3) if self.alpha13 => 3, Some(Board::S3) => 2 }])
    }

    fn read(pipe: &mut impl Read, request: u64) -> io::Result<Self> {
        let (seen, code) = receive(pipe, HEALTH_RESULT)?;
        if seen != request { return Err(invalid()); }
        let mut board = [0];
        pipe.read_exact(&mut board)?;
        Self::decode(u32::from(code), u32::from(board[0])).ok_or_else(invalid)
    }
}

const READY_C3: HealthReport = HealthReport { code: 4, board: Some(Board::C3), alpha13: false };
const READY_S3: HealthReport = HealthReport { code: 4, board: Some(Board::S3), alpha13: false };
const READY_S3_ALPHA13: HealthReport = HealthReport { code: 4, board: Some(Board::S3), alpha13: true };
const HEARTBEAT_ONLY: HealthReport = HealthReport { code: 3, board: None, alpha13: false };

fn frame(tag: u8, request: u64, code: u8) -> [u8; 10] {
    let mut bytes = [0; 10];
    bytes[0] = tag;
    bytes[1..9].copy_from_slice(&request.to_le_bytes());
    bytes[9] = code;
    bytes
}

fn receive(stream: &mut impl Read, tag: u8) -> io::Result<(u64, u8)> {
    let mut bytes = [0; 10];
    stream.read_exact(&mut bytes)?;
    let request = u64::from_le_bytes(bytes[1..9].try_into().unwrap());
    if bytes[0] != tag || request == 0 { return Err(invalid()); }
    Ok((request, bytes[9]))
}

fn check(
    pipe: &mut (impl Read + Write), request: u64,
    opened: impl FnOnce(NativeRoute) -> HealthReport,
) -> io::Result<()> {
    pipe.write_all(&frame(CLASS_WATCH_READY, request, 0))?;
    let grant = read_grant(pipe, request)?;
    opened(grant).write(pipe, request)
}

pub(crate) fn child(args: &[OsString]) -> io::Result<()> {
    let fixture = args.first().is_some_and(|arg| arg == crate::view_peer::HEALTH_FIXTURE);
    let (pipe, owner) = crate::view_peer::connect_health(args, fixture)?;
    let mut pipe = pipe.with_timeout(if fixture { 1800 } else { 10_000 });
    if !fixture { return native_child(pipe, owner); }
    check(&mut pipe, 1, |grant| {
        if grant.interface_path[..grant.interface_path_units as usize] != fixture_path()
            || unsafe { WaitForSingleObject(owner.as_raw_handle(), 0) } != WAIT_TIMEOUT { return HealthReport { code: 1, board: None, alpha13: false }; }
        // Valid paired bridge reply without new radar reports for this synthetic case.
        if &grant.firmware[..grant.firmware_bytes as usize] == b"0.2.0-alpha.17" { HEARTBEAT_ONLY }
        else if grant.firmware.starts_with(b"0.2.0-fixture-mismatch") { HealthReport { code: 5, board: None, alpha13: false } }
        else if grant.firmware.starts_with(b"0.2.0-fixture-waiting") { HealthReport { code: 6, board: None, alpha13: false } }
        else if grant.firmware.starts_with(b"0.2.0-fixture-board") { HealthReport { code: 7, board: None, alpha13: false } }
        else if grant.firmware.starts_with(b"0.2.0-fixture-alpha13") { READY_S3_ALPHA13 }
        else if grant.board_bytes == 0 { READY_C3 }
        else { READY_S3 }
    })
}

fn read_grant(pipe: &mut impl Read, request: u64) -> io::Result<NativeRoute> {
    if receive(pipe, DISPATCH)? != (request, 0) { return Err(invalid()); }
    let mut length = [0; 2];
    pipe.read_exact(&mut length)?;
    let mut lengths = [0; 3];
    pipe.read_exact(&mut lengths)?;
    let units = u16::from_le_bytes(length) as usize;
    if !(5..=512).contains(&units) || !(4..=7).contains(&lengths[0])
        || !matches!(lengths[1], 0 | 7) || !(1..=48).contains(&lengths[2]) {
        return Err(invalid());
    }
    let mut path = [0u16; 512];
    let mut path_bytes = [0u8; 1024];
    pipe.read_exact(&mut path_bytes[..units * 2])?;
    for (out, pair) in path.iter_mut().zip(path_bytes[..units * 2].chunks_exact(2)) {
        *out = u16::from_le_bytes([pair[0], pair[1]]);
    }
    let mut labels = [0u8; 62];
    let port = lengths[0] as usize;
    let board = port + lengths[1] as usize;
    let version = board + lengths[2] as usize;
    pipe.read_exact(&mut labels[..version])?;
    NativeRoute::from_grant(&path[..units], &labels[..port], &labels[port..board], &labels[board..version])
        .ok_or_else(invalid)
}

pub(crate) struct NativeSession {
    pipe: crate::view_peer::Stream,
    owner: OwnedHandle,
    until: Instant,
    resolver_used: bool,
    granted: bool,
    streaming: bool,
    stream_startup_tick: Option<u64>,
}
impl NativeSession {
    pub(crate) fn new_tune(pipe: crate::view_peer::Stream, owner: OwnedHandle, startup_tick: u64) -> Self {
        Self { pipe, owner, until: Instant::now() + Duration::from_secs(5),
            resolver_used: false, granted: false, streaming: true, stream_startup_tick: Some(startup_tick) }
    }

    pub(crate) fn mark_stream_established(&mut self) { self.stream_startup_tick = None; }

    pub(crate) fn current(&self) -> bool { self.current_with_control(false) }

    pub(crate) fn current_with_control(&self, owns_control_reader: bool) -> bool {
        let live = if self.streaming {
            self.stream_startup_tick.is_none_or(|deadline| crate::view_peer::native_tick() < deadline)
        } else { Instant::now() < self.until };
        let control_owned = owns_control_reader && self.streaming && self.stream_startup_tick.is_none();
        live && self.pipe.health_scope(&self.owner, self.granted && !control_owned)
    }
}
unsafe extern "C" fn native_allowed(context: *mut c_void) -> u32 {
    // Native invokes these synchronously on the child thread and retains no pointer.
    let session = unsafe { &*context.cast::<NativeSession>() };
    u32::from(session.current())
}
pub(crate) unsafe extern "C" fn native_resolve(context: *mut c_void, output: *mut NativeRoute) -> u32 {
    let session = unsafe { &mut *context.cast::<NativeSession>() };
    if output.is_null() || session.resolver_used || !session.current() { return 0; }
    session.resolver_used = true;
    // The native opener does not call this resolver until its class watch is armed.
    if session.pipe.write_all(&frame(CLASS_WATCH_READY, 1, 0)).is_err() { return 0; }
    let Ok(route) = read_grant(&mut session.pipe, 1) else { return 0; };
    if Instant::now() >= session.until || (session.streaming && route.board_bytes == 0) { return 0; }
    session.granted = true;
    if !session.current() { return 0; }
    unsafe { output.write(route); }
    1
}

fn native_child(pipe: crate::view_peer::Stream, owner: OwnedHandle) -> io::Result<()> {
    let mut session = NativeSession { pipe, owner, until: Instant::now() + Duration::from_secs(10),
        resolver_used: false, granted: false, streaming: false, stream_startup_tick: None };
    let mut observed = 0;
    let native = unsafe { pressense_private_windows_check_setup_compatible(
        std::ptr::from_mut(&mut session).cast(), native_resolve, native_allowed, &mut observed,
    ) };
    if !session.resolver_used || !session.granted || !session.current() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    HealthReport::decode(native, observed).ok_or_else(invalid)?.write(&mut session.pipe, 1)
}

// Owner-side bridge between the supervised I/O worker and the resident
// authority. The receiver is driven by the owner and cannot be acknowledged
// by a renderer or the device process.
#[derive(Default)]
struct CheckStop {
    revoked: std::sync::atomic::AtomicBool,
    pipe: std::sync::Mutex<Option<crate::view_peer::Cancel>>,
}

impl CheckStop {
    fn current(&self, until: Instant) -> bool {
        !self.revoked.load(std::sync::atomic::Ordering::Acquire) && Instant::now() < until
    }

    fn attach(&self, pipe: crate::view_peer::Cancel) {
        if let Ok(mut held) = self.pipe.lock() {
            if self.revoked.load(std::sync::atomic::Ordering::Acquire) { pipe.signal(); }
            *held = Some(pipe);
        } else {
            pipe.signal();
        }
    }

    fn revoke(&self) {
        self.revoked.store(true, std::sync::atomic::Ordering::Release);
        if let Ok(held) = self.pipe.lock() {
            if let Some(pipe) = held.as_ref() { pipe.signal(); }
        }
    }
}

struct CheckAuthority {
    request: std::sync::mpsc::Receiver<std::sync::mpsc::SyncSender<()>>,
    finished: std::sync::mpsc::Receiver<io::Result<OwnerCompletion>>,
    stop: Arc<CheckStop>,
    until: Instant,
}
impl CheckAuthority {
    fn begin(
        fixture: bool,
        until: Instant,
        grant_after_watch: impl FnOnce() -> io::Result<NativeRoute> + Send + 'static,
        wake: impl Fn() + Send + 'static,
        native_scope: impl Fn() -> bool + Send + 'static,
        after_retirement: impl FnOnce(HealthReport) -> io::Result<HealthReport> + Send + 'static,
    ) -> io::Result<Self> {
        use std::sync::mpsc::sync_channel;
        let (ask, request) = sync_channel(1);
        let (done, finished) = sync_channel(1);
        let stop: Arc<CheckStop> = Arc::default();
        let worker_stop = stop.clone();
        std::thread::Builder::new().name("pressense-setup-health".into()).spawn(move || {
            let result = owner_worker(fixture, || {
                let grant = grant_after_watch()?;
                if !worker_stop.current(until) { return Err(io::ErrorKind::PermissionDenied.into()); }
                let (approve, reply) = sync_channel(1);
                ask.try_send(approve).map_err(|_| invalid())?;
                wake();
                // The resident must check the original generation, local
                // focus, catalog selection and Quit/disconnect epoch now,
                // not merely rely on the observation made before USB capture.
                let left = until.saturating_duration_since(Instant::now()).min(Duration::from_millis(750));
                reply.recv_timeout(left).map_err(|_| io::ErrorKind::PermissionDenied)?;
                Ok(grant)
            }, || worker_stop.current(until) && native_scope() && worker_stop.current(until),
                |pipe| worker_stop.attach(pipe));
            let result = result.map(|completion| match completion {
                OwnerCompletion::Retired { result: Ok(report @ HealthReport { code: 4, .. }), exit: Some(0) } => {
                    // A ready wire value alone is not a source witness. Recheck
                    // the present route off-owner only after actual retirement.
                    let result = if worker_stop.current(until) && native_scope() {
                        after_retirement(report).and_then(|code| {
                            if worker_stop.current(until) && native_scope() { Ok(code) }
                            else { Err(io::ErrorKind::PermissionDenied.into()) }
                        })
                    } else {
                        Err(io::ErrorKind::PermissionDenied.into())
                    };
                    OwnerCompletion::Retired { result, exit: Some(0) }
                }
                otherwise => otherwise,
            });
            let _ = done.try_send(result);
            wake();
        })?;
        Ok(Self { request, finished, stop, until })
    }

    fn approve_if_current(&self, authorize: impl FnOnce() -> bool) {
        if let Ok(reply) = self.request.try_recv() {
            if self.stop.current(self.until) && authorize() && self.stop.current(self.until) {
                let _ = reply.try_send(());
            } else {
                self.stop.revoke();
            }
        }
    }
}

impl Drop for CheckAuthority {
    fn drop(&mut self) { self.stop.revoke(); }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SetupPoll {
    Pending,
    Finished(HealthReport),
    Denied,
    Expired,
    Quarantined,
}

#[derive(Default)]
enum OwnerSlot {
    #[default]
    Idle,
    Checking { authority: CheckAuthority, expired: bool },
    Quarantined(Option<HealthRetirement>),
}
impl OwnerSlot {
    fn admit(
        &mut self, fixture: bool, until: Instant,
        grant_after_watch: impl FnOnce() -> io::Result<NativeRoute> + Send + 'static,
        wake: impl Fn() + Send + 'static,
        native_scope: impl Fn() -> bool + Send + 'static,
        after_retirement: impl FnOnce(HealthReport) -> io::Result<HealthReport> + Send + 'static,
    ) -> io::Result<()> {
        if !matches!(self, Self::Idle) { return Err(io::ErrorKind::WouldBlock.into()); }
        if Instant::now() >= until { return Err(io::ErrorKind::TimedOut.into()); }
        let authority = CheckAuthority::begin(fixture, until, grant_after_watch, wake, native_scope, after_retirement)?;
        *self = Self::Checking { authority, expired: false };
        Ok(())
    }

    fn poll(&mut self, current: bool, approve: impl FnOnce() -> bool) -> SetupPoll {
        use std::sync::mpsc::TryRecvError;
        let Self::Checking { authority, expired } = self else {
            return if matches!(self, Self::Idle) { SetupPoll::Pending } else { SetupPoll::Quarantined };
        };
        let new_expiry = !*expired && (!current || Instant::now() >= authority.until);
        if new_expiry {
            // One terminal report now, but don't release the slot until the
            // pipe worker ends and OS retirement is observed. Consume any
            // already queued result in the same turn so its wake isn't lost.
            *expired = true;
            authority.stop.revoke();
        }
        if !*expired { authority.approve_if_current(approve); }
        let result = match authority.finished.try_recv() {
            Ok(Ok(OwnerCompletion::Retired { result: Ok(code), exit: Some(0) })) if !*expired => {
                (Self::Idle, SetupPoll::Finished(code))
            }
            Ok(Ok(OwnerCompletion::Quarantined(held))) => {
                (Self::Quarantined(Some(held)), SetupPoll::Quarantined)
            }
            Ok(_) if *expired => (Self::Idle, SetupPoll::Pending),
            Ok(_) => (Self::Idle, SetupPoll::Denied),
            Err(TryRecvError::Empty) => return if new_expiry { SetupPoll::Expired } else { SetupPoll::Pending },
            Err(TryRecvError::Disconnected) => (Self::Quarantined(None), SetupPoll::Quarantined),
        };
        *self = result.0;
        if new_expiry && result.1 == SetupPoll::Pending { SetupPoll::Expired } else { result.1 }
    }

    // A user retry may confirm delayed retirement without polling the
    // resident or granting an attempt when the OS state is still unknown.
    fn recheck_retirement(&mut self) -> bool {
        if matches!(self, Self::Quarantined(Some(held)) if held.confirmed(0)) { *self = Self::Idle; }
        matches!(self, Self::Idle)
    }
}

/// Lives in the resident model, independent of the current Settings child.
/// Keeping this field in the owner also keeps the worker/result/quarantine
/// alive when the renderer's listing is removed or its pipe is disconnected.
#[derive(Default)]
pub(crate) struct ResidentSetup {
    slot: OwnerSlot,
    route: Option<Arc<OwnerRoute>>,
    preflight: Option<Preflight>,
    offer: Option<(u64, OwnerRoute)>,
    next_offer: u64,
}

struct Preflight {
    id: u64,
    until: Instant,
    retired: bool,
    result: std::sync::mpsc::Receiver<io::Result<OwnerRoute>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ReviewState { Idle, Preparing, Confirm(u64), Rejected, Expired }


pub(crate) enum OwnerStatus {
    Pending,
    Ready { route: Arc<OwnerRoute>, board: Board, alpha13: bool },
    Unready(u8),
    Denied,
    Expired,
    Quarantined,
}

impl ResidentSetup {
    #[cfg(test)]
    pub(crate) fn simulate_unknown_retirement(&mut self) {
        self.slot = OwnerSlot::Quarantined(None);
    }

    pub(crate) fn prepare_review(
        &mut self, executable: std::path::PathBuf, port: String, chosen: Option<Board>,
        wake: impl FnOnce() + Send + 'static,
    ) -> io::Result<u64> {
        self.prepare_with(Instant::now() + Duration::from_secs(20), move |until| {
            let bundle = VerifiedSetupBundle::open(&executable, chosen).map_err(io::Error::other)?;
            if Instant::now() >= until { return Err(io::ErrorKind::TimedOut.into()); }
            let watch = CatalogWatch::open(until)?;
            let catalog = crate::wizard::setup_usb_windows::Catalog::capture().map_err(io::Error::other)?;
            OwnerRoute::reviewed(&catalog, &port, bundle, watch, until).ok_or_else(|| io::ErrorKind::PermissionDenied.into())
        }, wake)
    }

    fn prepare_with(
        &mut self, until: Instant,
        load: impl FnOnce(Instant) -> io::Result<OwnerRoute> + Send + 'static,
        wake: impl FnOnce() + Send + 'static,
    ) -> io::Result<u64> {
        if self.busy() || self.offer.is_some() { return Err(io::ErrorKind::WouldBlock.into()); }
        let id = self.next_offer.checked_add(1).ok_or_else(invalid)?;
        self.next_offer = id;
        let (send, result) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new().name("pressense-setup-preflight".into()).spawn(move || {
            let _ = send.try_send(load(until));
            wake();
        })?;
        self.preflight = Some(Preflight { id, until, retired: false, result });
        Ok(id)
    }

    pub(crate) fn poll_review(&mut self, current: bool, now: Instant) -> ReviewState {
        use std::sync::mpsc::TryRecvError;
        if let Some(job) = &mut self.preflight {
            let newly_expired = !job.retired && (!current || now >= job.until);
            job.retired |= newly_expired;
            match job.result.try_recv() {
                Ok(result) => {
                    let retired = job.retired;
                    let id = job.id;
                    self.preflight = None;
                    if retired { return if newly_expired { ReviewState::Expired } else { ReviewState::Idle }; }
                    if let Ok(route) = result.and_then(|route| {
                        if now < route.until { Ok(route) } else { Err(io::ErrorKind::TimedOut.into()) }
                    }) {
                        self.offer = Some((id, route));
                        return ReviewState::Confirm(id);
                    }
                    return ReviewState::Rejected;
                }
                Err(TryRecvError::Disconnected) => {
                    self.preflight = None;
                    return ReviewState::Rejected;
                }
                Err(TryRecvError::Empty) => return if newly_expired { ReviewState::Expired }
                    else if job.retired { ReviewState::Idle } else { ReviewState::Preparing },
            }
        }
        if self.offer.as_ref().is_some_and(|(_, route)| !current || now >= route.until) {
            self.offer.take();
            return ReviewState::Expired;
        }
        self.offer.as_ref().map_or(ReviewState::Idle, |(id, _)| ReviewState::Confirm(*id))
    }

    fn take_confirmation(&mut self, id: u64, now: Instant) -> Option<OwnerRoute> {
        if !self.offer.as_ref().is_some_and(|(seen, route)| *seen == id && route.current(now)) { return None; }
        self.offer.take().map(|(_, route)| route)
    }

    pub(crate) fn confirm_review(
        &mut self, id: u64, native_scope: crate::alerts::PreviewGuard,
        wake: impl Fn() + Send + 'static,
    ) -> io::Result<()> {
        if !native_scope() { return Err(io::ErrorKind::PermissionDenied.into()); }
        let now = Instant::now();
        if self.offer.as_ref().is_some_and(|(seen, route)| *seen == id && now >= route.until) {
            self.offer.take();
            return Err(io::ErrorKind::TimedOut.into());
        }
        let route = self.take_confirmation(id, now).ok_or(io::ErrorKind::PermissionDenied)?;
        self.begin_reviewed_check(route, native_scope, wake)
    }

    fn begin_reviewed_check(
        &mut self, route: OwnerRoute, native_scope: crate::alerts::PreviewGuard,
        wake: impl Fn() + Send + 'static,
    ) -> io::Result<()> {
        let until = route.until;
        let original = Arc::new(route);
        let after_open = original.clone();
        let saved_route = original.clone();
        let live_route = original.clone();
        self.slot.admit(false, until, move || {
            let catalog = crate::wizard::setup_usb_windows::Catalog::capture().map_err(io::Error::other)?;
            let seen = catalog.selected(&original.port).ok_or(io::ErrorKind::PermissionDenied)?;
            original.grant(seen, Instant::now()).ok_or_else(|| io::ErrorKind::PermissionDenied.into())
        }, wake, move || native_scope() && live_route.current(Instant::now()), move |outcome| {
            let catalog = crate::wizard::setup_usb_windows::Catalog::capture().map_err(io::Error::other)?;
            let seen = catalog.selected(&after_open.port).ok_or(io::ErrorKind::PermissionDenied)?;
            if after_open.ready(outcome, seen, Instant::now()) { Ok(outcome) }
            else { Err(io::ErrorKind::PermissionDenied.into()) }
        })?;
        self.route = Some(saved_route);
        Ok(())
    }

    // The returned witness grants neither persistence nor another device
    // request. The owner must separately verify draft, exact current source
    // and profile CAS under the affirmative save action.
    pub(crate) fn poll_check(&mut self, current: bool, approve: impl FnOnce() -> bool) -> OwnerStatus {
        let status = self.slot.poll(current, approve);
        match status {
            SetupPoll::Pending => OwnerStatus::Pending,
            SetupPoll::Finished(HealthReport { code: 4, board: Some(board), alpha13 }) if current => {
                let now = Instant::now();
                self.finish_ready(board, alpha13, now, |route| route.current(now))
            }
            SetupPoll::Finished(HealthReport { code: code @ 5..=7, board: None, alpha13: false }) if current => {
                let now = Instant::now();
                self.finish_diagnostic(code, now, |route| route.current(now))
            }
            other => {
                self.route.take();
                match other {
                    SetupPoll::Pending => unreachable!(),
                    SetupPoll::Finished(report) => OwnerStatus::Unready(report.code),
                    SetupPoll::Denied => OwnerStatus::Denied,
                    SetupPoll::Expired => OwnerStatus::Expired,
                    SetupPoll::Quarantined => OwnerStatus::Quarantined,
                }
            }
        }
    }

    fn take_current_route(&mut self, now: Instant, route_current: impl FnOnce(&OwnerRoute) -> bool)
        -> Result<Arc<OwnerRoute>, OwnerStatus> {
        let route = self.route.take().ok_or(OwnerStatus::Denied)?;
        if now >= route.deadline() { return Err(OwnerStatus::Expired); }
        if !route_current(&route) { return Err(OwnerStatus::Denied); }
        Ok(route)
    }

    fn finish_ready(&mut self, board: Board, alpha13: bool, now: Instant, route_current: impl FnOnce(&OwnerRoute) -> bool) -> OwnerStatus {
        match self.take_current_route(now, route_current) {
            Ok(route) if route.accepts_observed(board, alpha13) => OwnerStatus::Ready { route, board, alpha13 },
            Ok(_) => OwnerStatus::Denied,
            Err(status) => status,
        }
    }

    fn finish_diagnostic(&mut self, code: u8, now: Instant, route_current: impl FnOnce(&OwnerRoute) -> bool) -> OwnerStatus {
        match self.take_current_route(now, route_current) {
            Ok(_) => OwnerStatus::Unready(code),
            Err(status) => status,
        }
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        if let Some(job) = self.preflight.as_ref().filter(|job| !job.retired) { return Some(job.until); }
        if let Some((_, route)) = &self.offer { return Some(route.until); }
        match &self.slot {
            OwnerSlot::Checking { authority, expired: false } => Some(authority.until),
            _ => None,
        }
    }

    pub(crate) fn busy(&self) -> bool { self.preflight.is_some() || !matches!(self.slot, OwnerSlot::Idle) }

    pub(crate) fn revoke(&mut self) {
        if let Some(job) = self.preflight.as_mut() { job.retired = true; }
        self.offer.take();
        if let OwnerSlot::Checking { authority, .. } = &self.slot { authority.stop.revoke(); }
    }

    pub(crate) fn retire_without_view(&mut self) -> bool {
        self.revoke();
        let _ = self.poll_review(false, Instant::now());
        let _ = self.poll_check(false, || false);
        self.route.take();
        self.slot.recheck_retirement() && self.preflight.is_none()
    }
}

fn fixture_path() -> Vec<u16> {
    [92, 92, 63, 92].into_iter().chain("synthetic#MiXeD".bytes().map(u16::from)).collect()
}

pub(crate) fn authorize_saved_tune<T>(
    pipe: &mut crate::view_peer::Stream, source: &SavedTuneSource,
    allowed: impl Fn() -> bool, local_receipt: impl FnOnce() -> Option<T>,
) -> io::Result<()> {
    if receive(pipe, CLASS_WATCH_READY)? != (1, 0) || !allowed() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let catalog = crate::wizard::setup_usb_windows::Catalog::capture().map_err(io::Error::other)?;
    let selected = catalog.selected(source.port()).ok_or(io::ErrorKind::PermissionDenied)?;
    let grant = source.grant(selected).ok_or(io::ErrorKind::PermissionDenied)?;
    carry_tune_grant(pipe, &grant, allowed, local_receipt)
}

fn carry_tune_grant<T>(
    pipe: &mut impl Write, grant: &NativeRoute, allowed: impl Fn() -> bool,
    local_receipt: impl FnOnce() -> Option<T>,
) -> io::Result<()> {
    if !allowed() { return Err(io::ErrorKind::PermissionDenied.into()); }
    let bound_disk = local_receipt().ok_or(io::ErrorKind::PermissionDenied)?;
    if !allowed() { return Err(io::ErrorKind::PermissionDenied.into()); }
    let result = write_grant(pipe, 1, grant);
    // Real receipt retains both no-follow, read-only profile and prefs pins
    // up to the exact grant write, not merely until an earlier path reread.
    drop(bound_disk);
    result
}

fn write_grant(pipe: &mut impl Write, request: u64, route: &NativeRoute) -> io::Result<()> {
    pipe.write_all(&frame(DISPATCH, request, 0))?;
    let units = route.interface_path_units as usize;
    pipe.write_all(&(units as u16).to_le_bytes())?;
    let lengths = [route.port_bytes as u8, route.board_bytes as u8, route.firmware_bytes as u8];
    pipe.write_all(&lengths)?;
    let mut buffer = [0u8; 1024];
    for (bytes, unit) in buffer.chunks_exact_mut(2).zip(&route.interface_path[..units]) {
        bytes.copy_from_slice(&unit.to_le_bytes());
    }
    pipe.write_all(&buffer[..units * 2])?;
    for (label, length) in [&route.port[..], &route.board[..], &route.firmware[..]].into_iter().zip(lengths) {
        pipe.write_all(&label[..length as usize])?;
    }
    Ok(())
}

/// Proof of the actual adjacent, embedded-index-verified firmware package.
pub(crate) struct VerifiedSetupBundle {
    version: semver::Version,
    board: Option<Board>,
}

impl VerifiedSetupBundle {
    pub(crate) fn open(
        executable: &std::path::Path, board: Option<Board>,
    ) -> Result<Self, String> {
        let assets = crate::bundle::Assets::open(executable)?;
        // Assets::open already checked the embedded integrity index and
        // index.version against this exact build.
        Self::check_app_headers(board, env!("CARGO_PKG_VERSION"), |target| {
            assets.checked(&format!("{}/pressense_bridge.bin", target.target()), 1024 * 1024)
        })
    }

    fn check_app_headers(
        board: Option<Board>, version: &str,
        mut load: impl FnMut(Board) -> Result<Vec<u8>, String>,
    ) -> Result<Self, String> {
        for target in [Board::C3, Board::S3] {
            if board.is_some_and(|known| known != target) { continue; }
            let bytes = load(target)?;
            if !target.verify_app(&bytes, version) {
                return Err("The paired firmware image is not valid for this board and release.".into());
            }
        }
        let version = version.parse().map_err(|_| "The bundled setup version is invalid.")?;
        Ok(Self { version, board })
    }
}

pub(crate) struct CatalogWatch {
    input: usize,
    _lifetime: std::sync::mpsc::Sender<()>,
    access: std::sync::Mutex<()>,
}

static CATALOG_WATCH_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl CatalogWatch {
    pub(crate) fn open(until: Instant) -> io::Result<Self> {
        use std::sync::{atomic::Ordering, mpsc::{channel, sync_channel}};
        if CATALOG_WATCH_ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let (release, stopped) = channel::<()>();
        let (ready, watch) = sync_channel::<usize>(1);
        let start = std::thread::Builder::new().name("pressense-setup-catalog-watch".into()).spawn(move || {
            let native = unsafe { pressense_private_windows_watch_serial_interfaces() };
            if ready.send(native as usize).is_ok() && !native.is_null() {
                // The only sender is owned by the Rust watch. All query
                // borrows end before it drops; unregistration waits off owner.
                let _ = stopped.recv();
            }
            if !native.is_null() { unsafe { pressense_private_windows_unwatch_serial_interfaces(native) }; }
            CATALOG_WATCH_ACTIVE.store(false, Ordering::Release);
        });
        if let Err(error) = start {
            CATALOG_WATCH_ACTIVE.store(false, Ordering::Release);
            return Err(error);
        }
        let budget = until.saturating_duration_since(Instant::now()).min(Duration::from_millis(750));
        let input = watch.recv_timeout(budget).map_err(|_| io::ErrorKind::TimedOut)?;
        if input == 0 { return Err(io::ErrorKind::PermissionDenied.into()); }
        Ok(Self { input, _lifetime: release, access: std::sync::Mutex::new(()) })
    }

    pub(crate) fn current(&self) -> bool {
        let Ok(_read) = self.access.try_lock() else { return false; };
        unsafe { pressense_private_windows_serial_interfaces_current(self.input as *const c_void) == 1 }
    }
}

/// Owner memory only. This can prove which source to recheck, not that its
/// current connection is already open, fresh, or eligible for Tune.
#[derive(Clone)]
pub(crate) struct SavedTuneSource {
    selected: crate::wizard::setup_usb_windows::Row,
    port: String,
    board: Board,
    version: semver::Version,
}

impl SavedTuneSource {
    pub(crate) fn port(&self) -> &str { &self.port }

    pub(crate) fn connection_witness(&self) -> crate::view_tune_connection::Witness {
        crate::view_tune_connection::Witness { source: self.evidence(), device: self.selected.clone() }
    }

    pub(crate) fn evidence(&self) -> crate::validation::Source {
        crate::validation::Source { port: self.port.clone(),
            verified: Some((self.board.target().into(), self.version.to_string())) }
    }

    pub(crate) fn grant(&self, seen: &crate::wizard::setup_usb_windows::Row) -> Option<NativeRoute> {
        if &self.selected != seen { return None; }
        NativeRoute::from_grant(seen.native_interface_path(), self.port.as_bytes(),
            self.board.target().as_bytes(), self.version.to_string().as_bytes())
    }
}

// Retained by the owner across class-watch/recheck and the separate source
// confirmation. Device family/version describes firmware, not physical identity.
pub(crate) struct OwnerRoute {
    selected: crate::wizard::setup_usb_windows::Row,
    port: String,
    board: Option<Board>,
    version: semver::Version,
    until: Instant,
    watch: Option<CatalogWatch>,
}

impl OwnerRoute {
    /// The reviewed port is selected from an already verified owner catalog.
    /// `bundle` verifies the selected firmware target against the local
    /// packaged release, never inferred from VID/PID or renderer data.
    pub(crate) fn reviewed(
        catalog: &crate::wizard::setup_usb_windows::Catalog, port: &str,
        bundle: VerifiedSetupBundle, watch: CatalogWatch, until: Instant,
    ) -> Option<Self> {
        if Instant::now() >= until || !watch.current() { return None; }
        Some(Self { selected: catalog.selected(port)?.clone(), port: port.to_ascii_uppercase(),
            board: bundle.board, version: bundle.version, until, watch: Some(watch) })
    }

    pub(crate) fn current(&self, now: Instant) -> bool {
        now < self.until && self.watch.as_ref().is_none_or(CatalogWatch::current)
    }

    pub(crate) fn selected_port(&self) -> &str { &self.port }

    pub(crate) fn deadline(&self) -> Instant { self.until }

    fn accepts_observed(&self, board: Board, alpha13: bool) -> bool {
        self.board.is_none_or(|expected| expected == board)
            && (!alpha13 || (board == Board::S3 && self.version.to_string() == "0.2.0-alpha.18"))
    }

    pub(crate) fn reopen_witness(&self, observed: Board, alpha13: bool, now: Instant) -> Option<SavedTuneSource> {
        if !self.current(now) || !self.accepts_observed(observed, alpha13) { return None; }
        Some(SavedTuneSource { selected: self.selected.clone(), port: self.port.clone(),
            board: observed, version: if alpha13 { "0.2.0-alpha.13".parse().ok()? } else { self.version.clone() } })
    }

    pub(crate) fn same_present_source(&self, seen: &crate::wizard::setup_usb_windows::Row, now: Instant) -> bool {
        self.current(now) && &self.selected == seen
    }

    fn grant(&self, seen: &crate::wizard::setup_usb_windows::Row, now: Instant) -> Option<NativeRoute> {
        if !self.same_present_source(seen, now) { return None; }
        NativeRoute::from_grant(seen.native_interface_path(), self.port.as_bytes(), self.board.map_or(b"".as_slice(), |board| board.target().as_bytes()),
            self.version.to_string().as_bytes())
    }

    fn ready(&self, outcome: HealthReport, seen: &crate::wizard::setup_usb_windows::Row, now: Instant) -> bool {
        // Bridge heartbeat without fresh sensor reports is not positive proof.
        outcome.code == 4 && outcome.board.is_some_and(|board| self.accepts_observed(board, outcome.alpha13))
            && self.same_present_source(seen, now)
    }
}

// The worker calls this with the matching authenticated child. Mint the
// exact grant only after class-watch readiness; an owner may consume a reply
// only while its original local selection, listing and Quit/focus proof hold.
fn owner_exchange(
    pipe: &mut (impl Read + Write),
    grant_after_watch: impl FnOnce() -> io::Result<NativeRoute>,
    current: impl Fn() -> bool,
) -> io::Result<HealthReport> {
    if receive(pipe, CLASS_WATCH_READY)? != (1, 0) || !current() { return Err(invalid()); }
    let grant = grant_after_watch()?;
    if !current() { return Err(io::ErrorKind::PermissionDenied.into()); }
    write_grant(pipe, 1, &grant)?;
    let report = HealthReport::read(pipe, 1)?;
    if !current() { return Err(invalid()); }
    Ok(report)
}

// Must be retained by the owner until both the actual worker process and
// its kernel job can be observed retired. A failed query is not an empty job.
struct HealthRetirement {
    process: Arc<OwnedHandle>,
    job: OwnedHandle,
}

impl HealthRetirement {
    fn confirmed(&self, wait_ms: u32) -> bool {
        let until = Instant::now() + Duration::from_millis(u64::from(wait_ms));
        if unsafe { WaitForSingleObject(self.process.as_raw_handle(), wait_ms) } != WAIT_OBJECT_0 {
            return false;
        }
        // Job counters may converge shortly after the root signals. This is
        // exclusively in the teardown worker and never a resident idle timer.
        loop {
            if crate::view_peer::health_job_empty(&self.job) { return true; }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() { return false; }
            std::thread::sleep(left.min(Duration::from_millis(20)));
        }
    }

    fn exit_code(&self) -> Option<u32> {
        let mut code = 0;
        if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } != 0 {
            Some(code)
        } else {
            None
        }
    }
}

enum OwnerCompletion {
    Retired { result: io::Result<HealthReport>, exit: Option<u32> },
    Quarantined(HealthRetirement),
}

fn owner_worker(
    fixture: bool,
    grant_after_watch: impl FnOnce() -> io::Result<NativeRoute>,
    current: impl Fn() -> bool,
    scoped_stop: impl FnOnce(crate::view_peer::Cancel),
) -> io::Result<OwnerCompletion> {
    if !current() { return Err(io::ErrorKind::PermissionDenied.into()); }
    let (process, job, pending) = crate::view_peer::launch_health(fixture)?;
    let retirement = HealthRetirement { process, job };
    scoped_stop(pending.cancel());
    let result = (|| {
        let mut pipe = pending.accept(&retirement.process)?.with_timeout(10_000);
        owner_exchange(&mut pipe, grant_after_watch, &current)
        // Drop the sole owner-side pipe before waiting. This is a revoke even
        // if the helper is between serial operations when owner scope changes.
    })();
    if !retirement.confirmed(3000) {
        return Ok(OwnerCompletion::Quarantined(retirement));
    }
    let result = if !current() && result.is_ok() { Err(io::ErrorKind::PermissionDenied.into()) } else { result };
    Ok(OwnerCompletion::Retired { result, exit: retirement.exit_code() })
}

#[cfg(debug_assertions)]
pub(crate) fn fixture() -> io::Result<()> {
    use std::cell::Cell;
    if !native_denial_fixture() { return Err(invalid()); }
    for revoked in [false, true] {
        let current = Cell::new(true);
        let completion = owner_worker(true, || {
            // Simulated topology/selection change after class watch, while
            // the requested route is being revalidated. Never send it.
            current.set(!revoked);
            NativeRoute::from_grant(&fixture_path(), b"COM7", b"esp32s3", b"0.2.0-alpha.18").ok_or_else(invalid)
        }, || current.get(), |_| {})?;
        match (revoked, completion) {
            (false, OwnerCompletion::Retired { result: Ok(READY_S3), exit: Some(0) }) => {}
            (true, OwnerCompletion::Retired { result: Err(error), exit: Some(5) })
                if error.kind() == io::ErrorKind::PermissionDenied => {}
            _ => return Err(invalid()),
        }
    }
    use crate::wizard::setup_usb_windows::Row;
    // A new serial on the same COM, holding vendor/board/version and symbolic
    // spelling fixed, cannot receive a native grant or be saved as healthy.
    let route = OwnerRoute { selected: Row::fixture_identity("COM7", "SERIALA"), port: "COM7".into(),
        board: Some(Board::S3), version: "0.2.0-alpha.17".parse().unwrap(), watch: None,
        until: Instant::now() + Duration::from_secs(10) };
    for changed in [true, false] {
        let current_row = Row::fixture_identity("COM7", if changed { "SERIALB" } else { "SERIALA" });
        let completion = owner_worker(true, || route.grant(&current_row, Instant::now())
            .ok_or_else(|| io::ErrorKind::PermissionDenied.into()), || Instant::now() < route.until, |_| {})?;
        match (changed, completion) {
            (true, OwnerCompletion::Retired { result: Err(error), exit: Some(5) })
                if error.kind() == io::ErrorKind::PermissionDenied => {}
            (false, OwnerCompletion::Retired { result: Ok(HEARTBEAT_ONLY), exit: Some(0) })
                if !route.ready(HEARTBEAT_ONLY, &current_row, Instant::now()) => {}
            _ => return Err(invalid()),
        }
    }
    // Drive the real authenticated transport and resident result reducer.
    // Synthetic version markers choose negative statuses only in the fake child.
    for (version, expected) in [(b"0.2.0-alpha.17".as_slice(), 3),
        (b"0.2.0-fixture-mismatch".as_slice(), 5), (b"0.2.0-fixture-waiting".as_slice(), 6),
        (b"0.2.0-fixture-board".as_slice(), 7)] {
        let mut resident = ResidentSetup::default();
        let until = Instant::now() + Duration::from_secs(5);
        resident.route = Some(Arc::new(OwnerRoute {
            selected: Row::fixture_identity("COM7", "SERIALA"), port: "COM7".into(),
            board: Some(Board::S3), version: "0.2.0-alpha.18".parse().unwrap(), until, watch: None,
        }));
        let (notify, notified) = std::sync::mpsc::sync_channel(1);
        resident.slot.admit(true, until, move || {
            NativeRoute::from_grant(&fixture_path(), b"COM7", b"esp32s3", version).ok_or_else(invalid)
        }, move || { let _ = notify.try_send(()); }, || true,
            |_| panic!("negative report must not enter the positive witness callback"))?;
        notified.recv_timeout(Duration::from_secs(3)).map_err(|_| invalid())?;
        let observed = match resident.poll_check(true, || true) {
            OwnerStatus::Pending => {
                notified.recv_timeout(Duration::from_secs(3)).map_err(|_| invalid())?;
                resident.poll_check(true, || false)
            }
            observed => observed,
        };
        if !matches!(observed, OwnerStatus::Unready(code) if code == expected) || resident.route.is_some()
            || resident.busy() {
            return Err(invalid());
        }
    }
    // The debug peer synthesizes a ready legacy reply. Native proof tests
    // independently assert .18 policy + actual .13 frames before this receipt.
    let mut resident = ResidentSetup::default();
    let until = Instant::now() + Duration::from_secs(5);
    let row = Row::fixture_identity("COM7", "SERIALA");
    let route = Arc::new(OwnerRoute { selected: row.clone(), port: "COM7".into(),
        board: None, version: "0.2.0-alpha.18".parse().unwrap(), until, watch: None });
    resident.route = Some(route.clone());
    let (notify, notified) = std::sync::mpsc::sync_channel(1);
    let after = row.clone();
    resident.slot.admit(true, until, || {
        NativeRoute::from_grant(&fixture_path(), b"COM7", b"", b"0.2.0-fixture-alpha13").ok_or_else(invalid)
    }, move || { let _ = notify.try_send(()); }, || true,
        move |report| route.ready(report, &after, Instant::now()).then_some(report).ok_or_else(invalid))?;
    notified.recv_timeout(Duration::from_secs(3)).map_err(|_| invalid())?;
    let result = match resident.poll_check(true, || true) {
        OwnerStatus::Pending => {
            notified.recv_timeout(Duration::from_secs(3)).map_err(|_| invalid())?;
            resident.poll_check(true, || false)
        }
        result => result,
    };
    let OwnerStatus::Ready { route, board: Board::S3, alpha13: true } = result else { return Err(invalid()); };
    let source = route.reopen_witness(Board::S3, true, Instant::now()).ok_or_else(invalid)?;
    let grant = source.grant(&row).ok_or_else(invalid)?;
    if &grant.firmware[..grant.firmware_bytes as usize] != b"0.2.0-alpha.13"
        || source.grant(&Row::fixture_identity("COM7", "SERIALB")).is_some()
        || route.reopen_witness(Board::S3, true, until).is_some()
        || route.reopen_witness(Board::C3, true, Instant::now()).is_some() {
        return Err(invalid());
    }
    let omitted = owner_worker(true, || NativeRoute::from_grant(
        &fixture_path(), b"COM7", b"", b"0.2.0-alpha.18",
    ).ok_or_else(invalid), || true, |_| {})?;
    if !matches!(omitted, OwnerCompletion::Retired { result: Ok(READY_C3), exit: Some(0) }) {
        return Err(invalid());
    }
    // Start from the exact Settings port draft, including its wire receipt,
    // then use the same resident approval slot and paired child transport.
    use crate::wizard::{Wizard, view_setup::{Listing, Select}};
    use crate::view_settings::{Edit, Request};
    let wizard = Wizard::default();
    let ports = vec!["COM8".into(), "COM7".into()];
    let scope = (88, 3);
    let revision = [5; 32];
    let raw = Request { generation: scope.0, focus_epoch: scope.1, id: 1, expected_revision: [0; 32],
        edit: Edit::SetupDraft(Select { listing: 1, draft_revision: 0, slot: 1 }) };
    let mut bytes = Vec::new();
    raw.write(&mut bytes)?;
    let received = Request::read(&mut bytes.as_slice())?;
    let Edit::SetupDraft(pick) = received.edit else { return Err(invalid()); };
    let mut listing = Listing::from_owner(scope, 1, revision, &wizard, &ports).ok_or_else(invalid)?;
    listing.select(scope, revision, pick, &wizard, &ports).ok_or_else(invalid)?;
    let selected = listing.selected_for_check(scope, revision, Select { draft_revision: 1, ..pick }, &wizard, &ports)
        .ok_or_else(invalid)?.to_owned();
    if selected != "COM7" { return Err(invalid()); }
    // Exercise the same slot transitions the resident will call, including
    // foreground loss immediately after the authoritative owner receipt.
    for scenario in 0..4 {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (notify, ready) = std::sync::mpsc::sync_channel(1);
        let native = Arc::new(AtomicBool::new(true));
        let worker_native = native.clone();
        let mut resident = ResidentSetup::default();
        let slot = &mut resident.slot;
        let port = selected.clone();
        slot.admit(true, Instant::now() + Duration::from_secs(5), move || {
            NativeRoute::from_grant(&fixture_path(), port.as_bytes(), b"esp32s3", b"0.2.0-alpha.18").ok_or_else(invalid)
        }, move || { let _ = notify.try_send(()); }, move || worker_native.load(Ordering::Acquire),
        move |native_code| if scenario == 3 { Err(io::ErrorKind::PermissionDenied.into()) } else { Ok(native_code) })?;
        ready.recv_timeout(Duration::from_secs(3)).map_err(|_| invalid())?;
        let early = slot.poll(true, || {
            if scenario == 2 { native.store(false, Ordering::Release); }
            scenario != 1
        });
        let outcome = if early == SetupPoll::Pending {
            ready.recv_timeout(Duration::from_secs(3)).map_err(|_| invalid())?;
            slot.poll(true, || false)
        } else {
            early
        };
        if outcome != if scenario == 0 { SetupPoll::Finished(READY_S3) } else { SetupPoll::Denied }
            || !slot.recheck_retirement() {
            return Err(invalid());
        }
    }
    // Leave the authenticated pipe connected and deliberately truncate the
    // grant. The deadline, not EOF or the owner job teardown, must end it.
    let (process, job, pending) = crate::view_peer::launch_health(true)?;
    let mut pipe = pending.accept(&process)?.with_timeout(4000);
    if receive(&mut pipe, CLASS_WATCH_READY)? != (1, 0) { return Err(invalid()); }
    pipe.write_all(&frame(DISPATCH, 1, 0)[..5])?;
    let mut code = 0;
    if unsafe { WaitForSingleObject(process.as_raw_handle(), 3000) } != WAIT_OBJECT_0
        || unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } == 0 || code != 5 {
        return Err(invalid());
    }
    drop(pipe);
    if !crate::view_peer::health_job_empty(&job) { return Err(invalid()); }

    let (process, job, pending) = crate::view_peer::launch_health(true)?;
    let mut pipe = pending.accept(&process)?.with_timeout(4000);
    if receive(&mut pipe, CLASS_WATCH_READY)? != (1, 0) { return Err(invalid()); }
    let mut held = OwnerSlot::Quarantined(Some(HealthRetirement { process, job }));
    if held.recheck_retirement() || held.admit(true, Instant::now() + Duration::from_secs(3),
        || Err(invalid()), || {}, || true, Ok).err().map(|e| e.kind()) != Some(io::ErrorKind::WouldBlock) {
        return Err(invalid());
    }
    drop(pipe);
    let OwnerSlot::Quarantined(Some(peer)) = &held else { return Err(invalid()); };
    if !peer.confirmed(3000) || !held.recheck_retirement() { return Err(invalid()); }
    if OwnerSlot::Quarantined(None).recheck_retirement() { return Err(invalid()); }
    Ok(())
}

fn native_denial_fixture() -> bool {
    unsafe extern "C" fn resolve(count: *mut core::ffi::c_void, _: *mut NativeRoute) -> u32 {
        unsafe { *count.cast::<u32>() += 1; }
        0
    }
    unsafe extern "C" fn denied(_: *mut core::ffi::c_void) -> u32 { 0 }
    let mut calls = 0u32;
    let result = unsafe { pressense_private_windows_check_health(
        std::ptr::from_mut(&mut calls).cast(), resolve, denied,
    ) };
    let mut board = u32::MAX;
    let observed = unsafe { pressense_private_windows_check_health_observe_board(
        std::ptr::from_mut(&mut calls).cast(), resolve, denied, &mut board,
    ) };
    result == 1 && observed == 1 && board == 0 && calls == 0
}

#[cfg(test)]
#[test]
fn linked_native_denies_before_resolving_device() { assert!(native_denial_fixture()); }

#[cfg(test)]
#[test]
fn malformed_or_cross_request_dispatch_never_opens_device() {
    use std::{cell::Cell, io::Cursor};
    struct Duplex { from_owner: Cursor<Vec<u8>>, to_owner: Vec<u8> }
    impl Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> { self.from_owner.read(buf) }
    }
    impl Write for Duplex {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> { self.to_owner.write(data) }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    for input in [
        frame(DISPATCH, 2, 0).to_vec(), frame(DISPATCH, 1, 1).to_vec(),
        frame(DISPATCH, 0, 0).to_vec(), frame(DISPATCH, 1, 0)[..9].to_vec(),
        frame(CLASS_WATCH_READY, 1, 0).to_vec(),
    ] {
        let opened = Cell::new(false);
        let mut pipe = Duplex { from_owner: Cursor::new(input), to_owner: Vec::new() };
        assert!(check(&mut pipe, 1, |_| { opened.set(true); READY_S3 }).is_err());
        assert!(!opened.get());
        assert_eq!(pipe.to_owner, frame(CLASS_WATCH_READY, 1, 0));
    }
}


#[cfg(test)]
#[test]
fn grants_keep_exact_path_and_drop_unsupported_identity_fields() {
    let path: Vec<_> = [92, 92, 63, 92].into_iter()
        .chain("usb#MiXeD".bytes().map(u16::from)).collect();
    let route = NativeRoute::from_grant(&path, b"COM7", b"esp32s3", b"0.2.0-alpha.18").unwrap();
    assert_eq!(&route.interface_path[..route.interface_path_units as usize], &path);
    assert!(NativeRoute::from_grant(&path, b"COM099", b"esp32s3", b"0.2.0").is_none());
    assert!(NativeRoute::from_grant(&path, b"COM7", b"esp32", b"0.2.0").is_none());
    let alias: Vec<_> = "COM7".encode_utf16().collect();
    assert!(NativeRoute::from_grant(&alias, b"COM7", b"esp32s3", b"0.2.0").is_none());
}


#[cfg(test)]
#[test]
fn same_com_family_and_version_do_not_authorize_a_serial_swap_or_missing_radar() {
    use crate::wizard::setup_usb_windows::Row;
    let original = Row::fixture_identity("COM7", "SERIALA");
    let replaced = Row::fixture_identity("COM7", "SERIALB");
    let now = Instant::now();
    let expected = OwnerRoute { selected: original.clone(), port: "COM7".into(),
        board: Some(Board::S3), version: "0.2.0-alpha.18".parse().unwrap(), watch: None,
        until: now + Duration::from_secs(1) };
    assert!(expected.grant(&replaced, now).is_none());
    assert!(!expected.ready(READY_S3, &replaced, now));
    assert!(!expected.ready(HEARTBEAT_ONLY, &original, now));
    assert!(expected.ready(READY_S3, &original, now));
    assert!(!expected.ready(READY_S3, &original, expected.until));
}

#[cfg(test)]
#[test]
fn paired_native_diagnostic_codes_cannot_carry_a_board_or_witness() {
    for code in [5, 6, 7] {
        assert_eq!(HealthReport::decode(code, 0), Some(HealthReport { code: code as u8, board: None, alpha13: false }));
        assert!(HealthReport::decode(code, 1).is_none());
        assert!(HealthReport::decode(code, 2).is_none());
    }
    assert!(HealthReport::decode(8, 0).is_none());
}

#[cfg(test)]
#[test]
fn board_report_is_required_only_for_fully_ready_exact_firmware() {
    for (code, board) in [(4, 0), (3, 1), (0, 2), (4, 4), (5, 1), (5, 3)] {
        assert!(HealthReport::decode(code, board).is_none());
    }
    assert_eq!(HealthReport::decode(4, 3), Some(READY_S3_ALPHA13));
    let c3 = HealthReport::decode(4, 1).unwrap();
    let mut wire = Vec::new();
    c3.write(&mut wire, 1).unwrap();
    assert_eq!(HealthReport::read(&mut wire.as_slice(), 1).unwrap().board, Some(Board::C3));
    let now = Instant::now();
    let row = crate::wizard::setup_usb_windows::Row::fixture_identity("COM7", "SERIALA");
    let mut route = OwnerRoute { selected: row.clone(), port: "COM7".into(), board: None,
        version: "0.2.0-alpha.18".parse().unwrap(), watch: None, until: now + Duration::from_secs(1) };
    assert_eq!(route.grant(&row, now).unwrap().board_bytes, 0);
    assert!(route.ready(c3, &row, now));
    route.board = Some(Board::S3);
    assert!(!route.ready(c3, &row, now));
}

#[cfg(test)]
#[test]
fn unknown_board_needs_both_exact_packaged_bridge_images() {
    fn app(board: Board, version: &str) -> Vec<u8> {
        let mut bytes = vec![0; 112];
        bytes[0..2].copy_from_slice(&[0xe9, 1]);
        bytes[12..14].copy_from_slice(&(if board == Board::C3 { 5u16 } else { 9u16 }).to_le_bytes());
        bytes[32..36].copy_from_slice(&0xABCD5432u32.to_le_bytes());
        bytes[48..48 + version.len()].copy_from_slice(version.as_bytes());
        bytes[80..96].copy_from_slice(b"pressense_bridge");
        bytes
    }
    let version = "0.2.0-alpha.18";
    let mut read = Vec::new();
    let witness = VerifiedSetupBundle::check_app_headers(None, version, |board| {
        read.push(board);
        Ok(app(board, version))
    }).unwrap();
    assert_eq!(read, [Board::C3, Board::S3]);
    assert_eq!(witness.version.to_string(), version);
    assert!(VerifiedSetupBundle::check_app_headers(None, version, |board|
        Ok(app(board, if board == Board::C3 { "0.2.0-alpha.17" } else { version }))).is_err());
    assert!(VerifiedSetupBundle::check_app_headers(Some(Board::S3), version, |_|
        Ok(app(Board::C3, version))).is_err());
}

#[cfg(test)]
#[test]
fn ready_receipt_distinguishes_revoked_route_missing_route_and_actual_expiry() {
    let now = Instant::now();
    let until = now + Duration::from_secs(20);
    let make_route = || Arc::new(OwnerRoute { selected: crate::wizard::setup_usb_windows::Row::fixture_identity("COM7", "A"),
        port: "COM7".into(), board: Some(Board::S3), version: "0.2.0-alpha.18".parse().unwrap(), watch: None, until });
    let mut setup = ResidentSetup::default();
    setup.route = Some(make_route());
    // Simulate the class watch revoking the exact previously ready route,
    // after the worker succeeds but before owner delivery.
    assert!(matches!(setup.finish_ready(Board::S3, false, now, |_| false), OwnerStatus::Denied));
    assert!(matches!(setup.finish_ready(Board::S3, false, now, |_| panic!("no route")), OwnerStatus::Denied));
    setup.route = Some(make_route());
    assert!(matches!(setup.finish_ready(Board::S3, false, until, |_| panic!("expired route")), OwnerStatus::Expired));
    setup.route = Some(make_route());
    assert!(matches!(setup.finish_ready(Board::S3, false, now, |route| route.current(now)), OwnerStatus::Ready { board: Board::S3, .. }));
    assert!(setup.route.is_none());
    // A native negative is no longer about the exact current source if
    // the class watch revoked after the child emitted it.
    for code in 5..=7 {
        setup.route = Some(make_route());
        assert!(matches!(setup.finish_diagnostic(code, now, |_| false), OwnerStatus::Denied));
        assert!(matches!(setup.finish_diagnostic(code, now, |_| panic!("missing route")), OwnerStatus::Denied));
        setup.route = Some(make_route());
        assert!(matches!(setup.finish_diagnostic(code, until, |_| panic!("expired route")), OwnerStatus::Expired));
        setup.route = Some(make_route());
        assert!(matches!(setup.finish_diagnostic(code, now, |route| route.current(now)),
            OwnerStatus::Unready(observed) if observed == code));
        assert!(setup.route.is_none());
    }
}

#[cfg(test)]
pub(crate) fn legacy_setup_source_fixture() -> (SavedTuneSource, crate::wizard::setup_usb_windows::Row) {
    use crate::wizard::setup_usb_windows::Row;
    let now = Instant::now();
    let row = Row::fixture_identity("COM8", "SERIALA");
    let mut wire = Vec::new();
    READY_S3_ALPHA13.write(&mut wire, 1).unwrap();
    let report = HealthReport::read(&mut wire.as_slice(), 1).unwrap();
    let route = Arc::new(OwnerRoute { selected: row.clone(), port: "COM8".into(), board: None,
        version: "0.2.0-alpha.18".parse().unwrap(), until: now + Duration::from_secs(20), watch: None });
    assert!(route.ready(report, &row, now));
    let mut owner = ResidentSetup::default();
    owner.route = Some(route);
    let OwnerStatus::Ready { route, board, alpha13 } =
        owner.finish_ready(report.board.unwrap(), report.alpha13, now, |route| route.current(now))
        else { panic!("legacy receipt was not ready"); };
    (route.reopen_witness(board, alpha13, now).unwrap(), row)
}

#[cfg(test)]
#[test]
fn preflight_expiry_keeps_busy_fence_and_confirmation_is_one_shot() {
    use std::sync::mpsc::sync_channel;
    let make_route = |until| OwnerRoute { selected: crate::wizard::setup_usb_windows::Row::fixture_identity("COM7", "SERIALA"),
        port: "COM7".into(), board: None, version: "0.2.0-alpha.18".parse().unwrap(), watch: None, until };
    let mut setup = ResidentSetup::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    let (unblock, gated) = sync_channel(1);
    let (notify, ready) = sync_channel(1);
    let old = setup.prepare_with(deadline, move |until| {
        gated.recv().map_err(|_| invalid())?;
        Ok(make_route(until))
    }, move || { let _ = notify.try_send(()); }).unwrap();
    assert_eq!(setup.poll_review(true, deadline), ReviewState::Expired);
    assert!(setup.busy());
    assert_eq!(setup.prepare_with(deadline, move |until| Ok(make_route(until)), || {}).err().unwrap().kind(),
        io::ErrorKind::WouldBlock);
    unblock.send(()).unwrap();
    ready.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(setup.poll_review(true, deadline), ReviewState::Idle);
    assert!(!setup.busy() && setup.take_confirmation(old, Instant::now()).is_none());
    let (notify, ready) = sync_channel(1);
    let new = setup.prepare_with(deadline, move |until| Ok(make_route(until)),
        move || { let _ = notify.try_send(()); }).unwrap();
    ready.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(setup.poll_review(true, Instant::now()), ReviewState::Confirm(new));
    assert_ne!(old, new);
    assert!(setup.take_confirmation(old, Instant::now()).is_none());
    assert!(setup.take_confirmation(new, Instant::now()).is_some());
    assert!(setup.take_confirmation(new, Instant::now()).is_none());
    // Confirm raced the expiry before the next periodic owner pass. It
    // labels only the exact expired offer and starts no worker.
    setup.offer = Some((new, make_route(Instant::now())));
    let guard = || std::sync::Arc::new(|| true) as crate::alerts::PreviewGuard;
    assert_eq!(setup.confirm_review(old, guard(), || {}).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(setup.confirm_review(new, guard(), || {}).unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert!(setup.offer.is_none() && !setup.busy());
}

#[cfg(test)]
#[test]
fn tune_grant_is_never_written_when_revoked_after_local_receipt() {
    let active = std::cell::Cell::new(true);
    let mut wire = Vec::new();
    let route = NativeRoute::from_grant(&fixture_path(), b"COM7", b"esp32s3", b"0.2.0-alpha.18").unwrap();
    let result = carry_tune_grant(&mut wire, &route, || active.get(), || {
        active.set(false);
        Some(())
    });
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert!(wire.is_empty());
}

#[cfg(test)]
#[test]
fn tune_grant_cannot_outlive_original_deadline_during_owner_receipt() {
    let until = Instant::now() + Duration::from_secs(1);
    let clock = std::cell::Cell::new(until - Duration::from_millis(1));
    let mut wire = Vec::new();
    let route = NativeRoute::from_grant(&fixture_path(), b"COM7", b"esp32s3", b"0.2.0-alpha.18").unwrap();
    let result = carry_tune_grant(&mut wire, &route, || clock.get() < until, || {
        clock.set(until);
        Some(())
    });
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert!(wire.is_empty());
}
