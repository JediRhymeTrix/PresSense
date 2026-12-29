//! Owner-only Holdout stream envelope. No renderer, stdout or operator-supplied recordings.
use std::io::{self, Read, Write};

pub(crate) const FIRST_MS: u64 = 1500;
const LIMIT_MS: u64 = 30 * 60 * 1000;
const MAX_FRAMES: usize = 49_900;
const PHASES: [&str; 6] = ["sit", "lean", "depart", "away", "approach", "return"];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Event {
    Attached,
    Engineering { width: usize, bytes: [u8; 45] },
    Finished,
    Lost,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Packet {
    pub epoch: u64,
    pub tick: u64,
    pub event: Event,
}
fn invalid() -> io::Error { io::ErrorKind::InvalidData.into() }

impl Packet {
    pub(crate) fn read(mut source: impl Read) -> io::Result<Self> {
        let mut header = [0u8; 18];
        source.read_exact(&mut header)?;
        let epoch = u64::from_le_bytes(header[..8].try_into().unwrap());
        let tick = u64::from_le_bytes(header[8..16].try_into().unwrap());
        if epoch == 0 { return Err(invalid()); }
        let event = match (header[16], header[17]) {
            (1, 0) => Event::Attached,
            (2, width @ (43 | 45)) => {
                let width = width as usize;
                let mut bytes = [0; 45];
                source.read_exact(&mut bytes[..width])?;
                if crate::calibrated_model::decode_report(&bytes[..width]).is_none() { return Err(invalid()); }
                Event::Engineering { width, bytes }
            }
            (3, 0) => Event::Finished,
            (4, 0) => Event::Lost,
            _ => return Err(invalid()),
        };
        Ok(Self { epoch, tick, event })
    }

    pub(crate) fn write(&self, mut sink: impl Write) -> io::Result<()> {
        let (kind, body) = match &self.event {
            Event::Attached => (1u8, &[][..]),
            Event::Engineering { width, bytes } if matches!(*width, 43 | 45) => (2, &bytes[..*width]),
            Event::Finished => (3, &[][..]),
            Event::Lost => (4, &[][..]),
            _ => return Err(invalid()),
        };
        let mut output = [0u8; 63];
        output[..8].copy_from_slice(&self.epoch.to_le_bytes());
        output[8..16].copy_from_slice(&self.tick.to_le_bytes());
        output[16] = kind;
        output[17] = body.len() as u8;
        output[18..18 + body.len()].copy_from_slice(body);
        sink.write_all(&output[..18 + body.len()])
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum State { AwaitingAttach, AwaitingFirst, Collecting, Finishing, Finished, Rejected }

pub(crate) struct Capture<W> {
    output: W,
    epoch: u64,
    opened: u64,
    stale: u64,
    durations: [u64; 6],
    state: State,
    attached: Option<u64>,
    started: Option<u64>,
    mark: u64,
    stage: usize,
    last: Option<u64>,
    frames: usize,
}

impl<W: Write> Capture<W> {
    pub(crate) fn new(output: W, epoch: u64, opened: u64, draft: &crate::tuning_model::Draft) -> io::Result<Self> {
        if epoch == 0 || crate::validation::freeze_budget_error(draft).is_some() { return Err(invalid()); }
        Ok(Self {
            output, epoch, opened, stale: draft.stale.clamp(200, 10_000), durations: crate::validation::holdout_minimums(draft),
            state: State::AwaitingAttach, attached: None, started: None, mark: 0, stage: 0, last: None, frames: 0,
        })
    }

    pub(crate) fn state(&self) -> State { self.state }

    pub(crate) fn revoke(&mut self) { self.state = State::Rejected; }

    pub(crate) fn left(&self, now: u64) -> Option<u64> {
        (self.state == State::Collecting).then(||
            self.durations[self.stage].saturating_sub(now.saturating_sub(self.mark)))
    }

    pub(crate) fn advance(&mut self, now: u64, permitted: bool) -> io::Result<bool> {
        if !permitted { self.revoke(); return Err(invalid()); }
        if self.left(now) != Some(0) { return Ok(false); }
        let start = self.started.ok_or_else(invalid)?;
        if now > start.saturating_add(LIMIT_MS) || self.last.is_none_or(|last| now.saturating_sub(last) > self.stale) {
            self.revoke();
            return Err(invalid());
        }
        if self.stage + 1 == PHASES.len() {
            self.state = State::Finishing;
            return Ok(true);
        }
        self.stage += 1;
        self.mark = now;
        writeln!(self.output, "# label {} {}", now - start, PHASES[self.stage])?;
        Ok(true)
    }

    pub(crate) fn accept(&mut self, packet: Packet, now: u64, permitted: bool) -> io::Result<()> {
        let result = self.accept_inner(packet, now, permitted);
        if result.is_err() { self.revoke(); }
        result
    }

    fn accept_inner(&mut self, packet: Packet, now: u64, permitted: bool) -> io::Result<()> {
        let Packet { epoch, tick, event } = packet;
        if !permitted || epoch != self.epoch || tick < self.opened || tick > now
            || self.last.is_some_and(|last| tick < last) {
            return Err(invalid());
        }
        match (self.state, event) {
            (State::AwaitingAttach, Event::Attached) => {
                if now - tick >= FIRST_MS { return Err(invalid()); }
                self.attached = Some(tick);
                self.state = State::AwaitingFirst;
            }
            (State::AwaitingFirst | State::Collecting | State::Finishing, Event::Engineering { width, bytes }) => {
                if !matches!(width, 43 | 45) || self.frames >= MAX_FRAMES || now - tick > self.stale
                    || self.last.is_some_and(|last| tick - last > self.stale)
                    || crate::calibrated_model::decode_report(&bytes[..width]).is_none() { return Err(invalid()); }
                if self.state == State::AwaitingFirst {
                    let attached = self.attached.ok_or_else(invalid)?;
                    if tick < attached || now - attached >= FIRST_MS { return Err(invalid()); }
                    self.started = Some(tick);
                    self.mark = tick;
                    self.state = State::Collecting;
                    self.output.write_all(b"# PresSense continuous holdout 1
0 disconnect
# label 0 sit
0 connect
")?;
                }
                let relative = tick - self.started.ok_or_else(invalid)?;
                if relative >= LIMIT_MS { return Err(invalid()); }
                let mut encoded = [0u8; 90];
                hex::encode_to_slice(&bytes[..width], &mut encoded[..width * 2]).map_err(|_| invalid())?;
                let hex = std::str::from_utf8(&encoded[..width * 2]).map_err(|_| invalid())?;
                writeln!(self.output, "{relative} {hex}")?;
                self.frames += 1;
                self.last = Some(tick);
            }
            (State::Finishing, Event::Finished) => {
                let start = self.started.ok_or_else(invalid)?;
                if tick.saturating_sub(self.mark) < self.durations[self.stage] || tick - start >= LIMIT_MS
                    || self.last.is_none_or(|last| tick - last > self.stale) { return Err(invalid()); }
                let end = tick - start;
                writeln!(self.output, "{end} tick
# end {end}")?;
                self.output.flush()?;
                self.state = State::Finished;
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }

    // Composition must additionally observe successful terminal process
    // status, exact job retirement and unchanged owner scope before scoring.
    pub(crate) fn into_finished(self) -> Option<W> {
        (self.state == State::Finished).then_some(self.output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const REPORT: &str = "f4f3f2f1230001aa038c003f98002d9600080802043f0a071404070100012d0e050707080603015500f8f7f6f5";
    fn report(tick: u64) -> Packet {
        let data = hex::decode(REPORT).unwrap();
        let mut bytes = [0; 45];
        bytes[..data.len()].copy_from_slice(&data);
        Packet { epoch: 5, tick, event: Event::Engineering { width: data.len(), bytes } }
    }
    fn attach() -> Packet { Packet { epoch: 5, tick: 100, event: Event::Attached } }

    #[test]
    fn exact_envelope_is_not_preview_and_late_first_frame_cannot_begin() {
        let sample = report(101);
        let mut wire = Vec::new();
        sample.write(&mut wire).unwrap();
        assert_eq!(Packet::read(&wire[..]).unwrap(), sample);
        assert!(Packet::read(&wire[..wire.len()-1]).is_err());
        let mut capture = Capture::new(Vec::new(), 5, 80, &crate::tuning_model::Draft::load("")).unwrap();
        capture.accept(attach(), 100, true).unwrap();
        assert!(capture.accept(sample, 1600, true).is_err());
        assert_eq!(capture.state(), State::Rejected);
        assert!(capture.into_finished().is_none());
    }

    #[test]
    fn explicit_complete_flow_uses_the_existing_replay_envelope_and_phase_minima() {
        let draft = crate::tuning_model::Draft::load("");
        let mut capture = Capture::new(Vec::new(), 5, 80, &draft).unwrap();
        capture.accept(attach(), 100, true).unwrap();
        capture.accept(report(101), 101, true).unwrap();
        let durations = crate::validation::holdout_minimums(&draft);
        let mut time = 101;
        for duration in durations {
            let end = time + duration;
            assert!(!capture.advance(end-1, true).unwrap());
            while time < end {
                time = (time + 100).min(end);
                capture.accept(report(time), time, true).unwrap();
            }
            assert!(capture.advance(end, true).unwrap());
        }
        assert_eq!(capture.state(), State::Finishing);
        capture.accept(Packet { epoch: 5, tick: time + 1, event: Event::Finished }, time + 1, true).unwrap();
        let replay = String::from_utf8(capture.into_finished().unwrap()).unwrap();
        let (bounds, rows) = crate::posture_holdout::decode_native_capture(&replay, 5).unwrap();
        assert_eq!(bounds.marks_ms[6], time - 100);
        assert!(rows.len() > 40);
    }

    #[test]
    fn first_complete_post_proof_frame_can_share_attached_tick() {
        let mut capture = Capture::new(Vec::new(), 5, 80, &crate::tuning_model::Draft::load("")).unwrap();
        capture.accept(attach(), 100, true).unwrap();
        capture.accept(report(100), 100, true).unwrap();
        assert_eq!(capture.state(), State::Collecting);
    }

    #[test]
    fn premature_finish_wrong_epoch_and_revocation_never_complete() {
        for event in [Packet { epoch: 5, tick: 101, event: Event::Finished },
            Packet { epoch: 7, ..report(101) }, report(101)] {
            let mut capture = Capture::new(Vec::new(), 5, 80, &crate::tuning_model::Draft::load("")).unwrap();
            capture.accept(attach(), 100, true).unwrap();
            let permit = event != report(101);
            assert!(capture.accept(event, 101, permit).is_err());
            assert!(capture.into_finished().is_none());
        }
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) mod paired {
    use super::*;
    use std::{ffi::OsString, os::windows::io::AsRawHandle};
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0,
        System::Threading::{GetExitCodeProcess, WaitForSingleObject}};

    use crate::setup_health_peer::{NativeRoute, NativeSession};
    use crate::view_peer::{Stream, native_tick};
    use std::{ffi::c_void, os::windows::io::OwnedHandle, sync::{Arc, atomic::{AtomicU8, Ordering}}};

    unsafe extern "C" {
        fn pressense_private_windows_run_exact_holdout(
            context: *mut c_void,
            resolve: unsafe extern "C" fn(*mut c_void, *mut NativeRoute) -> u32,
            control: unsafe extern "C" fn(*mut c_void) -> u32,
            epoch: u64,
            emit: unsafe extern "C" fn(*mut c_void, u64, u64, u32, *const u8, u32) -> u32,
        ) -> u32;
    }

    struct Callbacks {
        session: NativeSession,
        stream: Stream,
        command: Arc<AtomicU8>,
        first_deadline: u64,
        attached: bool,
        has_first: bool,
        done: bool,
        reader: Option<std::thread::JoinHandle<()>>,
    }

    unsafe extern "C" fn resolve(context: *mut c_void, output: *mut NativeRoute) -> u32 {
        let callback = unsafe { &mut *context.cast::<Callbacks>() };
        if callback.command.load(Ordering::Acquire) != 1 { return 0; }
        unsafe { crate::setup_health_peer::native_resolve(std::ptr::from_mut(&mut callback.session).cast(), output) }
    }

    // Give exactly one pending Finish to the dedicated reader after the
    // first accepted report. Once consumed, surplus bytes again revoke.
    fn reader_owns_next_control(reader: bool, command: u8) -> bool { reader && command == 1 }
    fn read_finish(mut input: impl Read) -> u8 {
        let mut byte = [0];
        if input.read_exact(&mut byte).is_ok() && byte == [2] { 2 } else { 0 }
    }


    unsafe extern "C" fn control(context: *mut c_void) -> u32 {
        let callback = unsafe { &*context.cast::<Callbacks>() };
        let command = callback.command.load(Ordering::Acquire);
        if !callback.session.current_with_control(reader_owns_next_control(callback.reader.is_some(), command)) { return 0; }
        if command == 2 && !callback.has_first { return 0; }
        u32::from(command)
    }

    unsafe extern "C" fn emit(context: *mut c_void, epoch: u64, tick: u64, kind: u32,
        data: *const u8, width: u32) -> u32 {
        let callback = unsafe { &mut *context.cast::<Callbacks>() };
        let command = callback.command.load(Ordering::Acquire);
        if callback.done || !callback.session.current_with_control(reader_owns_next_control(callback.reader.is_some(), command)) || tick > native_tick() || command == 0 { return 0; }
        let event = match (kind, width) {
            (1, 0) if command == 1 && !callback.attached => {
                callback.first_deadline = callback.first_deadline.min(tick.saturating_add(FIRST_MS));
                Event::Attached
            }
            (2, 43 | 45) if callback.attached && (command == 1 || callback.has_first) && !data.is_null() => {
                let width = width as usize;
                let mut bytes = [0; 45];
                bytes[..width].copy_from_slice(unsafe { std::slice::from_raw_parts(data, width) });
                Event::Engineering { width, bytes }
            }
            (3, 0) if command == 2 && callback.has_first => Event::Finished,
            (4, 0) if callback.attached => Event::Lost,
            _ => return 0,
        };
        let mut writer = if callback.has_first { callback.stream.clone().with_timeout(250) }
            else { callback.stream.clone().with_deadline(callback.first_deadline) };
        let current = callback.command.load(Ordering::Acquire);
        let finishing_in_flight = kind == 2 && callback.has_first && command == 1 && current == 2;
        if (current != command && !finishing_in_flight) || !callback.session.current_with_control(reader_owns_next_control(callback.reader.is_some(), current))
            || (Packet { epoch, tick, event }).write(&mut writer).is_err()
        { return 0; }
        match kind {
            1 => {
                let mut stream = callback.stream.clone();
                let command = callback.command.clone();
                let Ok(reader) = std::thread::Builder::new().name("pressense-holdout-control".into()).spawn(move || {
                    command.store(read_finish(&mut stream), Ordering::Release);
                }) else { return 0; };
                callback.reader = Some(reader);
                callback.attached = true;
            },
            2 if !callback.has_first => {
                if native_tick() >= callback.first_deadline { return 0; }
                callback.has_first = true;
                callback.session.mark_stream_established();
            }
            3 => callback.done = true,
            _ => {}
        }
        1
    }

    fn native_child(pipe: Stream, owner: OwnedHandle, epoch: u64, deadline: u64) -> io::Result<()> {
        let command = Arc::new(AtomicU8::new(1));
        let mut callback = Callbacks { session: NativeSession::new_tune(pipe.clone().with_deadline(deadline), owner, deadline),
            stream: pipe.clone(), command: command.clone(), first_deadline: deadline,
            attached: false, has_first: false, done: false, reader: None };
        // The same pipe also carries the grant read. Only start reading Finish
        // after the native resolution/proof invokes its first Attached event.
        let code = unsafe { pressense_private_windows_run_exact_holdout(
            std::ptr::from_mut(&mut callback).cast(), resolve, control, epoch, emit) };
        let finished = code == 0 && callback.done && callback.command.load(Ordering::Acquire) == 2
            && callback.session.current();
        pipe.cancel().signal();
        if let Some(reader) = callback.reader.take() { reader.join().map_err(|_| invalid())?; }
        if finished { Ok(()) } else { Err(invalid()) }
    }

    pub(crate) fn child(args: &[OsString]) -> io::Result<()> {
        let fixture = args.first().is_some_and(|arg| arg == crate::view_peer::HOLDOUT_FIXTURE);
        let (stream, owner) = crate::view_peer::connect_holdout(args, fixture)?;
        let mut pipe = stream.clone().with_timeout(5000);
        let mut input = [0u8; 8];
        pipe.read_exact(&mut input)?;
        let epoch = u64::from_le_bytes(input);
        if epoch == 0 { return Err(invalid()); }
        if !fixture {
            pipe.read_exact(&mut input)?;
            let deadline = u64::from_le_bytes(input);
            deadline.checked_sub(native_tick()).filter(|left| (1..=5000).contains(left)).ok_or_else(invalid)?;
            return native_child(stream, owner, epoch, deadline);
        }
        let tick = 100;
        Packet { epoch, tick, event: Event::Attached }.write(&mut pipe)?;
        let sample = hex::decode("f4f3f2f1230001aa038c003f98002d9600080802043f0a071404070100012d0e050707080603015500f8f7f6f5")
            .map_err(|_| invalid())?;
        let mut bytes = [0; 45];
        bytes[..sample.len()].copy_from_slice(&sample);
        Packet { epoch, tick: tick+1, event: Event::Engineering { width: sample.len(), bytes } }.write(&mut pipe)?;
        // Exercise the same exclusive Finish decoder and a genuine child
        // exit over the authenticated OS pipe without entering the native ABI.
        let command = read_finish(&mut pipe);
        if command != 2 || reader_owns_next_control(true, command) { return Err(invalid()); }
        if epoch == 2 {
            return Packet { epoch, tick: tick+2, event: Event::Finished }.write(&mut pipe);
        }
        if read_finish(&mut pipe) != 0 { return Err(invalid()); }
        // Surplus is deliberately malformed and may not become a recording.
        Packet { epoch, tick: tick+2, event: Event::Lost }.write(&mut pipe)
    }

    /// Usable only after the exact native child acknowledges Finish and
    /// exits normally with an empty job. Synthetic transcript cannot mint it.
    pub(crate) struct RetiredCapture(std::fs::File);

    impl RetiredCapture {
        pub(crate) fn review(self, frozen: &crate::posture_holdout::FrozenPosture,
            stop: &std::sync::mpsc::Receiver<()>) -> Result<crate::posture_holdout::Score, String> {
            let Self(mut recording) = self;
            crate::validation::review_learned(&mut recording, frozen, stop)
        }
    }

    use crate::tuning::view_tune_pipe::paired::{StopPortal, reserve_device, retire_device};
    use std::time::{Duration, Instant};

    #[derive(Default)]
    pub(crate) struct Guided {
        advance: AtomicU8,
    }
    impl Guided {
        pub(crate) fn advance(&self, stage: u8) -> bool {
            stage < 6 && self.advance.compare_exchange(0, stage + 1, Ordering::AcqRel, Ordering::Acquire).is_ok()
        }
        fn take_advance(&self, stage: usize) -> bool {
            self.advance.swap(0, Ordering::AcqRel) == stage as u8 + 1
        }
    }

    #[cfg(test)]
    #[test]
    fn tune_holdout_queued_finish_gets_one_reader_exception_only() {
        assert!(!reader_owns_next_control(false, 1), "bootstrap still checks surplus bytes");
        assert!(reader_owns_next_control(true, 1), "queued Finish before consume isn't a disconnect");
        assert!(!reader_owns_next_control(true, 2), "surplus after accepted Finish must revoke");
        assert!(!reader_owns_next_control(true, 0), "malformed input revokes");
    }

    #[cfg(test)]
    #[test]
    fn tune_holdout_advance_cannot_cross_postures_or_repeat() {
        let guided = Guided::default();
        assert!(guided.advance(1));
        assert!(!guided.advance(1));
        assert!(!guided.take_advance(2));
        assert!(!guided.take_advance(1));
        assert!(guided.advance(2));
        assert!(guided.take_advance(2));
        assert!(!guided.take_advance(2));
        assert!(!guided.advance(6));
    }

    #[derive(Clone, Copy)]
    pub(crate) struct Progress {
        pub stage: usize,
        pub left_ms: u64,
    }

    // Blocking procedure: owner schedules this off the resident pump. The
    // worker exclusively owns the verified device slot until positive reap.
    pub(crate) fn run_owner(
        source: &crate::setup_health_peer::SavedTuneSource,
        draft: &crate::tuning_model::Draft,
        epoch: u64,
        until: Instant,
        stop: &StopPortal,
        guard: &dyn Fn() -> bool,
        owner_receipt: impl FnOnce() -> Option<crate::view_tune_connection::PinnedSourceFiles>,
        guided: &Guided,
        report: impl Fn(Progress),
    ) -> io::Result<RetiredCapture> {
        let allowed = || !stop.canceled() && guard() && !stop.canceled();
        if epoch == 0 || !allowed() || Instant::now() >= until || !reserve_device() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut retained = None;
        let result = (|| {
            let (process, job, peer) = crate::view_peer::launch_holdout(false)?;
            retained = Some((process, job));
            stop.attach(peer.cancel());
            let (process, job) = retained.as_ref().ok_or_else(invalid)?;
            let pipe = peer.accept(process)?;
            let opened = native_tick();
            let left = until.saturating_duration_since(Instant::now()).as_millis().min(5000);
            if left == 0 { return Err(io::ErrorKind::TimedOut.into()); }
            let startup = opened.saturating_add(left as u64);
            let mut boot = pipe.clone().with_deadline(startup);
            let boot_allowed = || Instant::now() < until && allowed() && native_tick() < startup;
            if !boot_allowed() { return Err(io::ErrorKind::PermissionDenied.into()); }
            boot.write_all(&epoch.to_le_bytes())?;
            boot.write_all(&startup.to_le_bytes())?;
            crate::setup_health_peer::authorize_saved_tune(&mut boot, source, &boot_allowed, owner_receipt)?;
            let mut capture = Capture::new(tempfile::tempfile()?, epoch, opened, draft)?;
            let mut finish_deadline = None;
            while capture.state() != State::Finished {
                if !allowed() { return Err(io::ErrorKind::PermissionDenied.into()); }
                let mut wire = match capture.state() {
                    State::AwaitingAttach => pipe.clone().with_deadline(startup),
                    State::AwaitingFirst => pipe.clone().with_deadline(startup.min(
                        capture.attached.ok_or_else(invalid)?.saturating_add(FIRST_MS))),
                    State::Collecting => pipe.clone().with_deadline(capture.last.ok_or_else(invalid)?
                        .saturating_add(capture.stale).saturating_add(1)),
                    State::Finishing => pipe.clone().with_deadline(finish_deadline.ok_or_else(invalid)?),
                    _ => return Err(invalid()),
                };
                let packet = Packet::read(&mut wire)?;
                let now = native_tick();
                if matches!(capture.state(), State::AwaitingAttach | State::AwaitingFirst)
                    && !boot_allowed() { return Err(io::ErrorKind::TimedOut.into()); }
                capture.accept(packet, now, allowed())?;
                if capture.state() == State::Collecting {
                    let left = capture.left(now).ok_or_else(invalid)?;
                    report(Progress { stage: capture.stage, left_ms: left });
                    if guided.take_advance(capture.stage)
                        && capture.advance(now, allowed())? {
                        if capture.state() == State::Finishing {
                            let deadline = now.saturating_add(1000);
                            let mut sender = pipe.clone().with_deadline(deadline);
                            if !allowed() { return Err(io::ErrorKind::PermissionDenied.into()); }
                            sender.write_all(&[2])?;
                            finish_deadline = Some(deadline);
                        } else {
                            report(Progress { stage: capture.stage, left_ms: capture.durations[capture.stage] });
                        }
                    }
                }
            }
            let terminal = Instant::now() + Duration::from_millis(750);
            if unsafe { WaitForSingleObject(process.as_raw_handle(), 750) } != WAIT_OBJECT_0 {
                return Err(invalid());
            }
            let mut code = 1;
            if unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } == 0 || code != 0 {
                return Err(invalid());
            }
            while !crate::view_peer::health_job_empty(job) {
                if Instant::now() >= terminal || !allowed() { return Err(invalid()); }
                std::thread::sleep(Duration::from_millis(10));
            }
            if !allowed() { return Err(io::ErrorKind::PermissionDenied.into()); }
            capture.into_finished().map(RetiredCapture).ok_or_else(invalid)
        })();
        if !retire_device(retained, 0) { return Err(io::ErrorKind::WouldBlock.into()); }
        if !allowed() { return Err(io::ErrorKind::PermissionDenied.into()); }
        result
    }

    pub(crate) fn fixture() -> io::Result<()> {
        unsafe extern "C" fn deny(_: *mut c_void) -> u32 { 0 }
        unsafe extern "C" fn must_not_resolve(_: *mut c_void, _: *mut NativeRoute) -> u32 {
            std::process::abort()
        }
        unsafe extern "C" fn must_not_emit(_: *mut c_void, _: u64, _: u64, _: u32,
            _: *const u8, _: u32) -> u32 { std::process::abort() }
        // Link and exercise native admission without permitting class watch,
        // serial open or report publication, independently of the fake peer.
        if unsafe { pressense_private_windows_run_exact_holdout(std::ptr::null_mut(),
            must_not_resolve, deny, 1, must_not_emit) } != 2 { return Err(invalid()); }
        fixture_session(1)?;
        fixture_session(2)
    }

    fn fixture_session(epoch: u64) -> io::Result<()> {
        let (process, job, pending) = crate::view_peer::launch_holdout(true)?;
        let mut pipe = pending.accept(&process)?.with_timeout(5000);
        pipe.write_all(&epoch.to_le_bytes())?;
        let mut writer = Capture::new(Vec::new(), epoch, 80, &crate::tuning_model::Draft::load(""))?;
        writer.accept(Packet::read(&mut pipe)?, 100, true)?;
        writer.accept(Packet::read(&mut pipe)?, 101, true)?;
        pipe.write_all(if epoch == 2 { &[2] } else { &[2, 9] })?;
        let terminal = Packet::read(&mut pipe)?;
        if terminal.event != (if epoch == 2 { Event::Finished } else { Event::Lost })
            || writer.state() != State::Collecting || writer.accept(terminal, 102, true).is_ok()
            || writer.into_finished().is_some()
        { return Err(invalid()); }
        drop(pipe);
        let mut code = 0;
        if unsafe { WaitForSingleObject(process.as_raw_handle(), 3000) } != WAIT_OBJECT_0
            || unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } == 0
            || code != 0 || !crate::view_peer::health_job_empty(&job)
        { return Err(invalid()); }
        Ok(())
    }
}
