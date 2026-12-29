//! Preview-only admission for the authenticated exact Tune worker. The
//! resident owns these samples; the Settings renderer receives summaries.
use crate::telemetry::{self, Event};

const MAX_LINE: usize = 160;
const FIRST_REPORT_MS: u64 = 1500;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase { Waiting, Attached { at: u64 }, Tracking, Closed }

#[derive(Clone, Copy)]
pub(crate) struct Ingress {
    epoch: u64,
    opened: u64,
    previous: u64,
    max_age: u64,
    phase: Phase,
}

impl Ingress {
    pub(crate) fn new(epoch: u64, opened: u64, stale_ms: u64) -> Option<Self> {
        (epoch != 0).then_some(Self { epoch, opened, previous: 0, max_age: stale_ms.clamp(200, 10_000), phase: Phase::Waiting })
    }

    pub(crate) fn stop(&mut self) { self.phase = Phase::Closed; }

    // Tick values are GetTickCount64 from this machine. They are chronology
    // checks, not authority: the process/pipe, native focus and page lease
    // are verified independently by the owner.
    pub(crate) fn receive(&mut self, line: &[u8], now: u64, allowed: bool) -> Option<Event> {
        if !allowed { self.stop(); }
        if self.phase == Phase::Closed || line.is_empty() || line.len() > MAX_LINE { return None; }
        let (epoch, stamp, event) = telemetry::parse(line)?;
        if epoch != self.epoch || stamp < self.opened || stamp > now || stamp < self.previous { return None; }
        let fresh = (now - stamp) <= self.max_age;
        match (self.phase, event) {
            (Phase::Waiting, Event::Attached) => self.phase = Phase::Attached { at: stamp },
            (Phase::Attached { at }, Event::Sample(frame)) if fresh && !frame.display_ok && stamp > at
                && stamp - at < FIRST_REPORT_MS && now - at < FIRST_REPORT_MS => self.phase = Phase::Tracking,
            (Phase::Attached { at }, Event::Sample(_)) if now - at >= FIRST_REPORT_MS => {
                self.stop();
                return None;
            }
            (Phase::Tracking, Event::Sample(frame)) if fresh && !frame.display_ok && stamp > self.previous => {}
            (Phase::Attached { .. } | Phase::Tracking, Event::Lost) => self.stop(),
            _ => return None,
        }
        self.previous = stamp;
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const REPORT: &[u8] = b"PS2 4 101 frame unknown -1 0 0 1 2 3 4 5 6 7 8 0 1 2 3 4 5 6 7 8";

    #[test]
    fn protected_preview_accepts_current_frame_not_a_control_or_stale_source() {
        let mut view = Ingress::new(4, 80, 250).unwrap();
        assert!(view.receive(REPORT, 102, true).is_none());
        assert_eq!(view.receive(b"PS2 4 100 attached", 100, true), Some(Event::Attached));
        assert!(view.receive(b"PS2 4 101 camera sleep person 0", 102, true).is_none());
        assert!(matches!(view.receive(REPORT, 102, true), Some(Event::Sample(_))));
        assert!(view.receive(REPORT, 102, true).is_none());
        assert!(view.receive(b"PS2 4 103 frame unknown -1 0 0 1 2 3 4 5 6 7 8 0 1 2 3 4 5 6 7 8", 500, true).is_none());
        assert!(view.receive(b"PS2 5 103 attached", 103, true).is_none());
        assert!(view.receive(b"PS2 4 103 lost", 103, false).is_none());
        assert!(view.receive(b"PS2 4 104 attached", 104, true).is_none());
    }

    #[test]
    fn late_first_report_cannot_resume_a_quiet_verified_preview() {
        let mut view = Ingress::new(4, 80, 250).unwrap();
        assert_eq!(view.receive(b"PS2 4 100 attached", 100, true), Some(Event::Attached));
        assert!(view.receive(REPORT, 1600, true).is_none());
        assert_eq!(view.phase, Phase::Closed);
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) mod paired {
    use super::*;
    use std::{
        ffi::{c_void, OsString},
        io::{self, Read, Write},
        os::windows::io::{AsRawHandle, OwnedHandle},
        sync::mpsc::{self, TrySendError},
    };
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0,
        System::Threading::{GetExitCodeProcess, WaitForSingleObject}};

    fn invalid() -> io::Error { io::ErrorKind::InvalidData.into() }

    fn publish(pipe: &mut impl Write, frame: &[u8]) -> io::Result<()> {
        if frame.is_empty() || frame.len() > MAX_LINE { return Err(invalid()); }
        let mut packet = [0u8; MAX_LINE + 1];
        packet[0] = frame.len() as u8;
        packet[1..frame.len()+1].copy_from_slice(frame);
        pipe.write_all(&packet[..frame.len()+1])
    }

    fn read(pipe: &mut impl Read, buffer: &mut [u8; MAX_LINE]) -> io::Result<usize> {
        let mut size = [0];
        pipe.read_exact(&mut size)?;
        let size = usize::from(size[0]);
        if size == 0 || size > buffer.len() { return Err(invalid()); }
        pipe.read_exact(&mut buffer[..size])?;
        Ok(size)
    }

    type NativeRoute = crate::setup_health_peer::NativeRoute;
    type NativeSession = crate::setup_health_peer::NativeSession;

    unsafe extern "C" {
        fn pressense_private_windows_run_exact_tune(
            context: *mut c_void,
            resolve: unsafe extern "C" fn(*mut c_void, *mut NativeRoute) -> u32,
            allowed: unsafe extern "C" fn(*mut c_void) -> u32,
            epoch: u64,
            emit: unsafe extern "C" fn(*mut c_void, *const u8, u32) -> u32,
        ) -> u32;
    }

    struct Packet { size: usize, data: [u8; MAX_LINE] }
    struct TuneCallbacks {
        route: NativeSession,
        ingress: Ingress,
        queue: mpsc::SyncSender<Packet>,
    }

    unsafe extern "C" fn tune_resolve(context: *mut c_void, output: *mut NativeRoute) -> u32 {
        let callback = unsafe { &mut *context.cast::<TuneCallbacks>() };
        unsafe { crate::setup_health_peer::native_resolve(std::ptr::from_mut(&mut callback.route).cast(), output) }
    }
    unsafe extern "C" fn tune_allowed(context: *mut c_void) -> u32 {
        let callback = unsafe { &*context.cast::<TuneCallbacks>() };
        u32::from(callback.route.current())
    }
    unsafe extern "C" fn tune_publish(context: *mut c_void, bytes: *const u8, size: u32) -> u32 {
        let callback = unsafe { &mut *context.cast::<TuneCallbacks>() };
        if bytes.is_null() || size == 0 || size as usize > MAX_LINE { return 0; }
        let view = unsafe { std::slice::from_raw_parts(bytes, size as usize) };
        let mut next = callback.ingress;
        let Some(event) = next.receive(view, crate::view_peer::native_tick(), callback.route.current()) else { return 0; };
        let mut packet = Packet { size: size as usize, data: [0; MAX_LINE] };
        packet.data[..packet.size].copy_from_slice(view);
        match callback.queue.try_send(packet) {
            Ok(()) => {
                callback.ingress = next;
                if matches!(event, Event::Sample(_)) { callback.route.mark_stream_established(); }
                1
            }
            Err(TrySendError::Full(_)) if matches!(event, Event::Sample(_)) => 2,
            Err(_) => 0,
        }
    }

    fn native_worker(pipe: crate::view_peer::Stream, owner: OwnedHandle, epoch: u64, startup_tick: u64) -> io::Result<()> {
        let (queue, packets) = mpsc::sync_channel::<Packet>(1);
        let writer = pipe.clone();
        let stream = std::thread::Builder::new().name("pressense-tune-preview-pipe".into()).spawn(move || {
            let mut first_deadline = startup_tick;
            while let Ok(packet) = packets.recv() {
                let (_, at, event) = telemetry::parse(&packet.data[..packet.size]).ok_or_else(invalid)?;
                if matches!(event, Event::Attached) {
                    first_deadline = first_deadline.min(at.saturating_add(FIRST_REPORT_MS));
                }
                let mut stream = if first_deadline == 0 { writer.clone().with_timeout(1500) }
                    else { writer.clone().with_deadline(first_deadline) };
                publish(&mut stream, &packet.data[..packet.size])?;
                if matches!(event, Event::Sample(_)) { first_deadline = 0; }
            }
            Ok::<(), io::Error>(())
        })?;
        let ingress = Ingress::new(epoch, crate::view_peer::native_tick(), FIRST_REPORT_MS).ok_or_else(invalid)?;
        let mut callbacks = TuneCallbacks { route: NativeSession::new_tune(pipe, owner, startup_tick), ingress, queue };
        let code = unsafe { pressense_private_windows_run_exact_tune(
            std::ptr::from_mut(&mut callbacks).cast(), tune_resolve, tune_allowed, epoch, tune_publish,
        ) };
        drop(callbacks);
        stream.join().map_err(|_| invalid())??;
        if code == 0 { Ok(()) } else { Err(invalid()) }
    }

    use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
    use std::time::{Duration, Instant};
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static QUARANTINED: Mutex<Option<(Arc<OwnedHandle>, OwnedHandle)>> = Mutex::new(None);

    pub(crate) fn device_quarantined() -> bool {
        QUARANTINED.try_lock().is_ok_and(|hold| hold.is_some())
    }

    pub(crate) fn device_busy() -> bool {
        if !ACTIVE.load(Ordering::Acquire) { return false; }
        if let Ok(mut hold) = QUARANTINED.try_lock() {
            if hold.as_ref().is_some_and(|(p, job)|
                (unsafe { WaitForSingleObject(p.as_raw_handle(), 0) }) == WAIT_OBJECT_0
                    && crate::view_peer::health_job_empty(job)) {
                hold.take();
                ACTIVE.store(false, Ordering::Release);
                return false;
            }
        }
        true
    }

    pub(crate) fn reserve_device() -> bool {
        !device_busy() && ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }

    // Only the supervising worker calls this; do not run native waits on UI.
    pub(crate) fn retire_device(retained: Option<(Arc<OwnedHandle>, OwnedHandle)>,
        natural_ms: u32) -> bool {
        let Some((process, job)) = retained else {
            ACTIVE.store(false, Ordering::Release);
            return true;
        };
        let until = Instant::now() + Duration::from_secs(3);
        let mut signaled = unsafe { WaitForSingleObject(process.as_raw_handle(), natural_ms) } == WAIT_OBJECT_0;
        if !signaled || !crate::view_peer::health_job_empty(&job) {
            crate::view_peer::request_job_stop(&job);
            signaled = unsafe { WaitForSingleObject(process.as_raw_handle(),
                until.saturating_duration_since(Instant::now()).as_millis() as u32) } == WAIT_OBJECT_0;
        }
        while signaled && !crate::view_peer::health_job_empty(&job) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        if signaled && crate::view_peer::health_job_empty(&job) {
            ACTIVE.store(false, Ordering::Release);
            true
        } else {
            // The exclusive process/job proof survives an unconfirmed drain.
            let mut hold = QUARANTINED.lock().unwrap_or_else(|e| e.into_inner());
            *hold = Some((process, job));
            false
        }
    }

    #[derive(Default)]
    pub(crate) struct StopPortal {
        canceled: AtomicBool,
        pipe: Mutex<Option<crate::view_peer::Cancel>>,
    }
    impl StopPortal {
        pub(crate) fn canceled(&self) -> bool { self.canceled.load(Ordering::Acquire) }

        pub(crate) fn attach(&self, pipe: crate::view_peer::Cancel) {
            if let Ok(mut known) = self.pipe.lock() {
                if self.canceled.load(Ordering::Acquire) { pipe.signal(); }
                *known = Some(pipe);
            } else { pipe.signal(); }
        }

        pub(crate) fn revoke(&self) {
            self.canceled.store(true, Ordering::Release);
            if let Ok(known) = self.pipe.lock() {
                if let Some(pipe) = known.as_ref() { pipe.signal(); }
            }
        }
    }

    pub(crate) struct OwnerPreview {
        stop: Arc<StopPortal>,
        pub inbox: Arc<Mutex<telemetry::Inbox>>,
        pub finished: Arc<AtomicBool>,
    }
    impl Drop for OwnerPreview {
        fn drop(&mut self) { self.stop.revoke(); }
    }

    impl OwnerPreview {
        pub(crate) fn revoke(&self) { self.stop.revoke(); }

        #[cfg(test)]
        pub(crate) fn fixture_stop() -> (Self, Arc<StopPortal>) {
            let stop: Arc<StopPortal> = Arc::default();
            (Self { stop: stop.clone(), inbox: Arc::default(), finished: Arc::default() }, stop)
        }

        pub(crate) fn start(
            source: crate::setup_health_peer::SavedTuneSource, stale: Duration, until: Instant, stop: Arc<StopPortal>,
            guard: crate::alerts::PreviewGuard,
            owner_receipt: impl FnOnce() -> Option<crate::view_tune_connection::PinnedSourceFiles> + Send + 'static,
            wake: impl Fn() + Send + 'static,
        ) -> io::Result<Self> {
            if !reserve_device() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let inbox: Arc<Mutex<telemetry::Inbox>> = Arc::default();
            let finished: Arc<AtomicBool> = Arc::default();
            let (scope, target, ended) = (stop.clone(), inbox.clone(), finished.clone());
            let (ready, first) = mpsc::sync_channel(1);
            let spawn = std::thread::Builder::new().name("pressense-exact-tune-owner".into()).spawn(move || {
                let allowed = || !scope.canceled.load(Ordering::Acquire) && guard() && !scope.canceled.load(Ordering::Acquire);
                let mut retained = None;
                let result: io::Result<()> = (|| {
                    if !allowed() { return Err(io::ErrorKind::PermissionDenied.into()); }
                    let (process, job, pending) = crate::view_peer::launch_tune(false)?;
                    retained = Some((process, job));
                    scope.attach(pending.cancel());
                    let (process, _) = retained.as_ref().ok_or_else(invalid)?;
                    let pipe = pending.accept(process)?;
                    let start = crate::view_peer::native_tick();
                    let left = until.saturating_duration_since(Instant::now()).as_millis().min(5000);
                    if left == 0 { return Err(io::ErrorKind::TimedOut.into()); }
                    let startup_tick = start.saturating_add(left as u64);
                    let mut pipe = pipe.with_deadline(startup_tick);
                    let startup_allowed = || Instant::now() < until && allowed() && Instant::now() < until;
                    if !startup_allowed() { return Err(io::ErrorKind::PermissionDenied.into()); }
                    let epoch = target.lock().map_err(|_| invalid())?.set_view(true).ok_or_else(invalid)?;
                    pipe.write_all(&epoch.to_le_bytes())?;
                    pipe.write_all(&startup_tick.to_le_bytes())?;
                    crate::setup_health_peer::authorize_saved_tune(&mut pipe, &source, &startup_allowed, owner_receipt)?;
                    if !startup_allowed() { return Err(io::ErrorKind::PermissionDenied.into()); }
                    let stale_ms = stale.as_millis().min(10_000).max(200) as u64;
                    let mut ingress = Ingress::new(epoch, start, stale_ms).ok_or_else(invalid)?;
                    while allowed() {
                        if ingress.phase != Phase::Tracking && !startup_allowed() { break; }
                        let mut wire = [0; MAX_LINE];
                        let mut view = match ingress.phase {
                            Phase::Waiting => pipe.clone(),
                            Phase::Attached { at } => {
                                let elapsed = crate::view_peer::native_tick().saturating_sub(at);
                                if elapsed >= FIRST_REPORT_MS { break; }
                                let startup_left = until.saturating_duration_since(Instant::now()).as_millis();
                                if startup_left == 0 { break; }
                                pipe.clone().with_deadline(startup_tick.min(at.saturating_add(FIRST_REPORT_MS)))
                            }
                            Phase::Tracking => pipe.clone().with_timeout(stale_ms as u32),
                            Phase::Closed => break,
                        };
                        let size = read(&mut view, &mut wire)?;
                        let now = crate::view_peer::native_tick();
                        let accepted = ingress.receive(&wire[..size], now,
                            if ingress.phase == Phase::Tracking { allowed() } else { startup_allowed() });
                        if let Some(event) = accepted {
                            let at = Instant::now().checked_sub(Duration::from_millis(now - ingress.previous)).ok_or_else(invalid)?;
                            if allowed() {
                                let admitted = target.lock().map_err(|_| invalid())?.accept_wire(epoch, ingress.previous, at, event);
                                if admitted && matches!(event, Event::Sample(_)) { let _ = ready.try_send(()); }
                                wake();
                            }
                            if event == Event::Lost { break; }
                        } else if ingress.phase == Phase::Closed { break; }
                    }
                    Ok(())
                    // The sole owner pipe closes here before actual child/job retirement.
                })();
                let _ = result;
                drop(ready);
                ended.store(true, Ordering::Release);
                wake();
                retire_device(retained, 500);
                wake();
            });
            if let Err(error) = spawn {
                ACTIVE.store(false, Ordering::Release);
                return Err(error);
            }
            if first.recv_timeout(until.saturating_duration_since(Instant::now())).is_err()
                || Instant::now() >= until || finished.load(Ordering::Acquire) {
                stop.revoke();
                return Err(io::ErrorKind::TimedOut.into());
            }
            Ok(Self { stop, inbox, finished })
        }
    }

    pub(crate) fn child(args: &[OsString]) -> io::Result<()> {
        let fixture = args.first().is_some_and(|arg| arg == crate::view_peer::TUNE_FIXTURE);
        let (stream, owner) = crate::view_peer::connect_tune(args, fixture)?;
        let mut pipe = stream.with_timeout(5000);
        let mut epoch = [0u8; 8];
        pipe.read_exact(&mut epoch)?;
        let epoch = u64::from_le_bytes(epoch);
        let mut deadline = [0u8; 8];
        pipe.read_exact(&mut deadline)?;
        let deadline = u64::from_le_bytes(deadline);
        deadline.checked_sub(crate::view_peer::native_tick())
            .filter(|left| (1..=5000).contains(left)).ok_or_else(invalid)?;
        if epoch == 0 { return Err(invalid()); }
        if !fixture { return native_worker(pipe.with_deadline(deadline), owner, epoch, deadline); }
        if epoch == u64::MAX {
            // Paired fixture only: hold the process until the supervisor
            // requests owned job termination, no serial operation.
            return pipe.read_exact(&mut [0u8; 1]);
        }
        publish(&mut pipe, format!("PS2 {epoch} 100 attached").as_bytes())?;
        publish(&mut pipe, format!("PS2 {} 101 frame unknown -1 0 0 1 2 3 4 5 6 7 8 0 1 2 3 4 5 6 7 8", epoch + 1).as_bytes())?;
        publish(&mut pipe, format!("PS2 {epoch} 102 frame unknown -1 0 0 1 2 3 4 5 6 7 8 0 1 2 3 4 5 6 7 8").as_bytes())?;
        publish(&mut pipe, format!("PS2 {epoch} 103 lost").as_bytes())
    }

    fn linked_native_denial_fixture() -> bool {
        unsafe extern "C" fn denied(_: *mut c_void) -> u32 { 0 }
        unsafe extern "C" fn no_resolve(ctx: *mut c_void, _: *mut NativeRoute) -> u32 {
            unsafe { *ctx.cast::<u32>() += 1; }
            0
        }
        unsafe extern "C" fn no_emit(ctx: *mut c_void, _: *const u8, _: u32) -> u32 {
            unsafe { *ctx.cast::<u32>() += 1; }
            0
        }
        let mut unexpected = 0u32;
        let code = unsafe { pressense_private_windows_run_exact_tune(
            std::ptr::from_mut(&mut unexpected).cast(), no_resolve, denied, 1, no_emit,
        ) };
        code == 2 && unexpected == 0
    }

    pub(crate) fn fixture() -> io::Result<()> {
        if !linked_native_denial_fixture() { return Err(invalid()); }
        let (process, job, pending) = crate::view_peer::launch_tune(true)?;
        let mut pipe = pending.accept(&process)?.with_timeout(5000);
        let mut inbox = telemetry::Inbox::default();
        let epoch = inbox.set_view(true).ok_or_else(invalid)?;
        let mut ingress = Ingress::new(epoch, 80, 250).ok_or_else(invalid)?;
        pipe.write_all(&epoch.to_le_bytes())?;
        pipe.write_all(&crate::view_peer::native_tick().saturating_add(5000).to_le_bytes())?;
        for (index, expected) in [Some(Event::Attached), None,
            telemetry::parse(b"PS2 1 102 frame unknown -1 0 0 1 2 3 4 5 6 7 8 0 1 2 3 4 5 6 7 8").map(|(_, _, event)| event),
            Some(Event::Lost)].into_iter().enumerate()
        {
            let mut frame = [0; MAX_LINE];
            let size = read(&mut pipe, &mut frame)?;
            let accepted = ingress.receive(&frame[..size], 100 + index as u64, true);
            if accepted != expected { return Err(invalid()); }
            if let Some(event) = accepted {
                if !inbox.accept_wire(epoch, ingress.previous, Instant::now(), event) { return Err(invalid()); }
            }
            let expected_tracking = index == 2;
            if (inbox.sensor.view(Instant::now(), Duration::from_millis(250)).0 == telemetry::Link::Tracking) != expected_tracking { return Err(invalid()); }
        }
        drop(pipe);
        let mut code = 0;
        if unsafe { WaitForSingleObject(process.as_raw_handle(), 3000) } != WAIT_OBJECT_0
            || unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } == 0
            || code != 0 || !crate::view_peer::health_job_empty(&job)
        {
            return Err(invalid());
        }
        let (stuck, job, pending) = crate::view_peer::launch_tune(true)?;
        let mut pipe = pending.accept(&stuck)?.with_timeout(3000);
        pipe.write_all(&u64::MAX.to_le_bytes())?;
        pipe.write_all(&crate::view_peer::native_tick().saturating_add(5000).to_le_bytes())?;
        crate::view_peer::request_job_stop(&job);
        if unsafe { WaitForSingleObject(stuck.as_raw_handle(), 3000) } != WAIT_OBJECT_0
            || !crate::view_peer::health_job_empty(&job) {
            return Err(invalid());
        }
        Ok(())
    }
}
