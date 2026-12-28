//! Private view-channel framing and owner-side generation admission.
//! Not an entrypoint: no production mode starts a child with this module yet.
use std::io::{self, Read, Write};
use std::num::{NonZeroU32, NonZeroU64};

const MAX_PAYLOAD: usize = 64 * 1024;
const VERSION: u8 = 1;
const HEADER_LEN: usize = 14;

#[repr(u8)]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Kind {
    Ready = 1,
    Closed = 2,
}

#[derive(Debug, PartialEq, Eq)]
struct Frame {
    generation: NonZeroU64,
    kind: Kind,
}

impl Frame {
    fn write(&self, mut stream: impl Write) -> io::Result<()> {
        let mut header = [0; HEADER_LEN];
        header[0] = VERSION;
        header[1..9].copy_from_slice(&self.generation.get().to_le_bytes());
        header[9] = self.kind as u8;
        stream.write_all(&header)
    }

    fn read(mut stream: impl Read) -> io::Result<Option<Self>> {
        let mut header = [0; HEADER_LEN];
        if stream.read(&mut header[..1])? == 0 {
            return Ok(None);
        }
        stream.read_exact(&mut header[1..])?;
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid view frame");
        let generation = NonZeroU64::new(u64::from_le_bytes(header[1..9].try_into().unwrap()))
            .ok_or_else(invalid)?;
        let len = u32::from_le_bytes(header[10..14].try_into().unwrap()) as usize;
        if header[0] != VERSION || len > MAX_PAYLOAD || len != 0 {
            return Err(invalid());
        }
        let kind = match header[9] {
            1 => Kind::Ready,
            2 => Kind::Closed,
            _ => return Err(invalid()),
        };
        Ok(Some(Self { generation, kind }))
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
struct ViewIdentity {
    generation: NonZeroU64,
    pid: NonZeroU32,
}

enum ViewState {
    Starting,
    Ready,
    Closing,
}

#[derive(Default)]
struct ViewSlot {
    last_generation: u64,
    active: Option<(ViewIdentity, ViewState)>,
}

impl ViewSlot {
    fn attach(&mut self, pid: NonZeroU32) -> Option<ViewIdentity> {
        if self.active.is_some() {
            return None;
        }
        let generation = NonZeroU64::new(self.last_generation.checked_add(1)?)?;
        self.last_generation = generation.get();
        let identity = ViewIdentity { generation, pid };
        self.active = Some((identity, ViewState::Starting));
        Some(identity)
    }

    // Source is assigned by the owner's private transport, never by frame data.
    fn admit(&mut self, source: ViewIdentity, frame: Frame) -> bool {
        let Some((active, state)) = self.active.as_mut() else {
            return false;
        };
        if *active != source || frame.generation != source.generation || matches!(state, ViewState::Closing) {
            return false;
        }
        match frame.kind {
            Kind::Ready if matches!(state, ViewState::Starting) => *state = ViewState::Ready,
            Kind::Ready => return false,
            // Invalidate the generation immediately; actual handle/process
            // cleanup is always the responsibility of its external supervisor.
            Kind::Closed => *state = ViewState::Closing,
        }
        true
    }

    fn disconnected(&mut self, source: ViewIdentity) {
        if let Some((active, state)) = &mut self.active {
            if *active == source {
                *state = ViewState::Closing;
            }
        }
    }

    // Call only after observing exit on the actual child handle retained by
    // the supervisor. A channel message or matching PID alone is insufficient.
    fn reaped(&mut self, source: ViewIdentity) {
        if self.active.as_ref().is_some_and(|(active, _)| *active == source) {
            self.active = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: ViewIdentity, kind: Kind) -> Frame {
        Frame { generation: id.generation, kind }
    }

    #[test]
    fn framing_round_trip_and_fail_closed() {
        let msg = Frame { generation: 42.try_into().unwrap(), kind: Kind::Ready };
        let mut bytes = Vec::new();
        msg.write(&mut bytes).unwrap();
        assert_eq!(Frame::read(bytes.as_slice()).unwrap(), Some(msg));
        assert_eq!(Frame::read(&[][..]).unwrap(), None);
        assert_eq!(Frame::read(&bytes[..8]).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        let mut bad = bytes.clone();
        bad[9] = 255;
        assert_eq!(Frame::read(&bad[..]).unwrap_err().kind(), io::ErrorKind::InvalidData);
        bytes[10] = 1;
        assert_eq!(Frame::read(&bytes[..]).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn close_and_reattach_reject_old_source_even_if_pid_reused() {
        let mut state = ViewSlot::default();
        let pid = 12.try_into().unwrap();
        let first = state.attach(pid).unwrap();
        assert!(state.attach(pid).is_none());
        assert!(state.admit(first, frame(first, Kind::Ready)));
        assert!(!state.admit(first, frame(first, Kind::Ready)));
        assert!(state.admit(first, frame(first, Kind::Closed)));
        assert!(state.attach(pid).is_none());
        assert!(!state.admit(first, frame(first, Kind::Ready)));
        state.reaped(first);
        let second = state.attach(pid).unwrap();
        assert_ne!(first, second);
        state.disconnected(first);
        state.reaped(first);
        assert!(!state.admit(first, frame(second, Kind::Ready)));
        assert!(!state.admit(second, frame(first, Kind::Ready)));
        assert!(state.admit(second, frame(second, Kind::Ready)));
        state.disconnected(second);
        assert!(state.attach(pid).is_none());
        state.reaped(second);
        assert!(state.attach(pid).is_some());
    }
}

#[cfg(all(test, windows))]
mod child_probe {
    // Standalone test executable only; never used by the shipped desktop.
    use super::*;
    use std::{
        os::windows::process::CommandExt,
        process::{Child, Command, Stdio},
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    const PROBE_ENV: &str = "PRESSENSE_VIEW_SESSION_TEST_CHILD";
    const REQUEST: [u8; 8] = *b"ps-view1";
    const DEADLINE: Duration = Duration::from_secs(7);

    struct Reap(Child);

    impl Drop for Reap {
        fn drop(&mut self) {
            if matches!(self.0.try_wait(), Ok(Some(_))) {
                return;
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn child_frame(mut stream: impl Read) -> io::Result<Frame> {
        let mut record = [0; HEADER_LEN];
        // libtest writes its own wrapper to stdout. Protocol goes to stderr.
        // The probe protocol itself cannot emit over two fixed-size records.
        stream.read_exact(&mut record[..HEADER_LEN])?;
        Frame::read(&record[..HEADER_LEN])?.ok_or(io::ErrorKind::UnexpectedEof.into())
    }

    #[test]
    fn endpoint() {
        if std::env::var_os(PROBE_ENV).is_none() {
            return;
        }
        let input = io::stdin();
        let mut input = input.lock();
        let mut packet = [0; 16];
        input.read_exact(&mut packet).unwrap();
        assert_eq!(packet[..8], REQUEST);
        let generation = NonZeroU64::new(u64::from_le_bytes(packet[8..].try_into().unwrap()))
            .unwrap();
        let mut out = io::stderr().lock();
        Frame { generation, kind: Kind::Ready }.write(&mut out).unwrap();
        out.flush().unwrap();
        // The parent demonstrates EOF, not keyboard input, terminates the child.
        assert_eq!(input.read(&mut [0]).unwrap(), 0);
        Frame { generation, kind: Kind::Closed }.write(&mut out).unwrap();
        out.flush().unwrap();
    }

    #[test]
    fn isolated_child_acknowledges_start_exits_on_parent_eof_and_reopens() {
        if std::env::var_os(PROBE_ENV).is_some() {
            return;
        }
        let mut slot = ViewSlot::default();
        for _ in 0..2 {
            let (_, module) = module_path!().split_once("::").unwrap();
            let endpoint = format!("{module}::endpoint");
            let child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", endpoint.as_str(), "--nocapture"])
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .env_clear()
                .env(PROBE_ENV, "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut child = Reap(child);
            let limit = Instant::now() + DEADLINE;
            let identity = slot.attach(child.0.id().try_into().unwrap()).unwrap();
            let mut to_child = child.0.stdin.take().unwrap();
            let mut from_child = child.0.stderr.take().unwrap();
            let (tx, rx) = mpsc::sync_channel(2);
            let reader = thread::spawn(move || {
                for _ in 0..2 {
                    if tx.send(child_frame(&mut from_child)).is_err() {
                        break;
                    }
                }
            });
            to_child.write_all(&REQUEST).unwrap();
            to_child.write_all(&identity.generation.get().to_le_bytes()).unwrap();
            let receive = || {
                rx.recv_timeout(limit.saturating_duration_since(Instant::now()))
                    .expect("child deadline")
                    .expect("valid child frame")
            };
            let ready = receive();
            assert_eq!(ready.kind, Kind::Ready);
            assert!(slot.admit(identity, ready));
            drop(to_child);
            let closed = receive();
            assert_eq!(closed.kind, Kind::Closed);
            assert!(slot.admit(identity, closed));
            assert!(slot.attach(identity.pid).is_none());
            loop {
                if let Some(status) = child.0.try_wait().unwrap() {
                    assert!(status.success());
                    break;
                }
                assert!(Instant::now() < limit, "child did not exit on EOF");
                thread::sleep(Duration::from_millis(10));
            }
            reader.join().unwrap();
            slot.reaped(identity);
        }
    }
}

// Presentation only: no replay, trace, telemetry evidence or control API can
// read this buffer. The owner supplies a verified source epoch (or None).
#[derive(Clone, Copy)]
struct DisplaySample<T> {
    source: NonZeroU64,
    accepted: std::time::Instant,
    value: T,
}

struct ViewFeed<T> {
    source: Option<NonZeroU64>,
    focused: Option<NonZeroU64>,
    last: Option<DisplaySample<T>>,
    dirty: bool,
}

impl<T: Copy> ViewFeed<T> {
    fn new() -> Self {
        Self { source: None, focused: None, last: None, dirty: false }
    }

    fn source(&mut self, verified: Option<NonZeroU64>) {
        if verified != self.source {
            self.source = verified;
            self.last = None;
            self.dirty = self.focused.is_some();
        }
    }

    fn focus(&mut self, generation: NonZeroU64) {
        if self.focused != Some(generation) {
            self.focused = Some(generation);
            self.dirty = true;
        }
    }

    fn blur(&mut self, generation: NonZeroU64) {
        if self.focused == Some(generation) {
            self.focused = None;
            self.dirty = false;
        }
    }

    /// Accept only the current source; return true only for the first queued
    /// update, so a blocked renderer cannot induce a backlog of wakes/data.
    fn accept(&mut self, sample: DisplaySample<T>) -> bool {
        if self.source != Some(sample.source)
            || self.last.is_some_and(|last| last.accepted >= sample.accepted)
        {
            return false;
        }
        self.last = Some(sample);
        self.focused.is_some() && !std::mem::replace(&mut self.dirty, true)
    }

    /// Outer None means no delivery; inner None explicitly clears old display.
    fn take(
        &mut self,
        generation: NonZeroU64,
        now: std::time::Instant,
        stale: std::time::Duration,
    ) -> Option<Option<DisplaySample<T>>> {
        if self.focused != Some(generation) || !self.dirty {
            return None;
        }
        self.dirty = false;
        Some(self.last.filter(|sample| {
            now.checked_duration_since(sample.accepted).is_some_and(|age| age < stale)
        }))
    }
}

#[test]
fn foreground_presentation_seeds_fresh_only_and_coalesces_without_old_frames() {
    use std::time::{Duration, Instant};
    let (first, second, source, rebound) = (
        1.try_into().unwrap(), 2.try_into().unwrap(),
        7.try_into().unwrap(), 8.try_into().unwrap(),
    );
    let epoch = Instant::now();
    let ms = |t| Duration::from_millis(t);
    let sample = |source, t| DisplaySample { source, accepted: epoch + ms(t), value: t };
    let mut feed = ViewFeed::new();
    feed.source(Some(source));
    assert!(!feed.accept(sample(source, 1))); // Background means no view wake.
    feed.focus(first);
    assert_eq!(feed.take(first, epoch + ms(2), ms(10)).unwrap().unwrap().value, 1);
    feed.focus(first); // unrelated duplicate focus notification
    assert!(feed.take(first, epoch + ms(2), ms(10)).is_none());
    assert!(feed.accept(sample(source, 3)));
    assert!(!feed.accept(sample(source, 4)));
    assert!(!feed.accept(sample(source, 2)));
    assert_eq!(feed.take(first, epoch + ms(5), ms(10)).unwrap().unwrap().value, 4);
    feed.blur(first);
    assert!(!feed.accept(sample(source, 6)));
    feed.focus(second);
    feed.blur(first); // delayed blur of destroyed view
    assert!(feed.take(first, epoch + ms(16), ms(10)).is_none());
    assert!(feed.take(second, epoch + ms(16), ms(10)).unwrap().is_none());
    feed.source(None);
    assert!(!feed.accept(sample(source, 17)));
    assert!(feed.take(second, epoch + ms(17), ms(10)).unwrap().is_none());
    feed.source(Some(rebound));
    assert!(!feed.accept(sample(source, 18)));
    assert!(!feed.accept(sample(rebound, 19))); // source-clear already queued
    assert_eq!(feed.take(second, epoch + ms(20), ms(10)).unwrap().unwrap().value, 19);
}
