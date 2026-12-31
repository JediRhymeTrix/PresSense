//! Default-off, local playback runtime. Never supplies a known-idle HDR10 vote
//! from process-level EventWriteString. Only opted-in, eligible displays arm it.
use crate::{
    hdr_etw_fixture::{parse_signal, Signal},
    hdr_etw_windows::EtwSubscription,
    hdr_playback::{Detector, Producer, Vote},
    hdr_preference::{Content, PlaybackSource},
    hdr_process_windows::{interactive_console, PlaybackProcess},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

const MAX_BATCH: usize = 32;
const PROCESS_RECHECK: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct Runtime {
    trace: Option<EtwSubscription<Signal>>,
    detector: Detector,
    held: BTreeMap<Producer, PlaybackProcess>,
    previous_targets: BTreeSet<String>,
    released: BTreeSet<String>,
    voted: BTreeSet<String>,
    next_recheck: Option<Instant>,
    failure: Option<PlaybackSource>,
}

impl Runtime {
    fn opened(&mut self, result: std::io::Result<EtwSubscription<Signal>>) {
        match result {
            Ok(trace) => { self.trace = Some(trace); self.detector.ready(); }
            Err(error) => {
                self.failure = Some(if error.kind() == std::io::ErrorKind::PermissionDenied {
                    PlaybackSource::PermissionDenied
                } else { PlaybackSource::Unavailable });
                self.detector.lose();
            }
        }
    }

    pub(crate) fn refresh(
        &mut self, targets: BTreeSet<String>, players: &[String],
        context: Option<Arc<dyn Fn() + Send + Sync>>,
        retry: bool, now: Instant,
    ) {
        let old = self.voted.clone();
        // Display enumeration can take place between the worker tick and this drain.
        let mut now = now.max(Instant::now());
        self.detector.expire(now);
        if retry { self.failure = None; }
        for target in self.previous_targets.difference(&targets) { self.detector.retire_display(target); }
        self.previous_targets = targets;
        if self.previous_targets.is_empty() {
            self.trace = None;
            self.held.clear();
            self.detector = Detector::default();
            self.next_recheck = None;
            self.failure = None;
        } else if !interactive_console() {
            self.trace = None;
            self.failure = Some(PlaybackSource::SessionBlocked);
            self.detector.lose();
        } else if self.failure.is_none() && self.trace.is_none() {
            if let Some(repaint) = context.clone() {
                self.opened(EtwSubscription::start_with_notify(parse_signal, repaint));
            }
        }

        // The wait callback only schedules a refresh. Signalled exit on the
        // held process object, not a missing PID or stale name, retires it.
        let mut failed = false;
        self.held.retain(|id, process| {
            if process.exited() {
                self.detector.process_exited(*id);
                return false;
            }
            if !process.live() { failed = true; }
            true
        });
        if let Some(trace) = &self.trace {
            for _ in 0..MAX_BATCH {
                if failed { break; }
                let packet = match trace.try_receive() {
                    Ok(Some(packet)) => packet,
                    Ok(None) => break,
                    Err(_) => { failed = true; break; }
                };
                let stamp = packet.filetime;
                let pid = packet.pid;
                let held = self.held.iter().find(|(id, p)| id.pid == pid && id.birth <= stamp && p.live());
                // A fresh path may precede the first positive input. Verify
                // the event PID even then, but never keep a path-only process.
                let mut fresh = None;
                let process = if let Some((_, process)) = held {
                    process
                } else {
                    if self.held.len() >= 16 { continue; }
                    let Some(candidate) = PlaybackProcess::verify(pid, stamp) else { continue; };
                    fresh.insert(candidate)
                };
                if let Signal::DisplayPath(key) = &packet.value {
                    if !crate::hdr_preference_windows::known_exact_target(key) { continue; }
                }
                let id = process.id;
                if !process.live() { continue; }
                now = now.max(Instant::now());
                self.detector.renderer(id, stamp, packet.value, &self.previous_targets, now,
                    || process.supplemental(players));
                if let Some(mut process) = fresh.filter(|_| self.detector.tracks(id)) {
                    if let Some(wake) = context.clone() { process.watch_exit(wake); }
                    self.held.insert(id, process);
                }
            }
        }
        if failed {
            self.trace = None;
            self.failure = Some(PlaybackSource::Lost);
            self.detector.lose();
        }
        self.held.retain(|id, process| {
            if !self.detector.tracks(*id) { return false; }
            if !process.exited() { return true; }
            self.detector.process_exited(*id);
            false
        });
        // Rare wait-registration failure falls back to the same bounded
        // held-handle check. Heartbeats must not postpone an existing check.
        self.next_recheck = self.held.values().any(|p| !p.watching()).then(|| {
            self.next_recheck.filter(|&due| due > now).unwrap_or(now + PROCESS_RECHECK)
        });
        self.voted = self.previous_targets.iter().filter(|id| self.detector.vote(id, now).is_some()).cloned().collect();
        self.released.extend(old.difference(&self.voted).cloned());
        self.released.retain(|id| !self.voted.contains(id));
    }

    pub(crate) fn content(&self, id: &str, now: Instant) -> Content {
        match self.detector.vote(id, now) {
            Some(Vote::Pending) if self.trace.is_some() => Content::Pending,
            Some(Vote::Matched) if self.trace.is_some() => Content::Playing,
            Some(_) => Content::Held,
            None if self.released.contains(id) => Content::Released,
            None => Content::Unknown,
        }
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.next_recheck.into_iter().chain(self.detector.next_expiry()).chain(self.detector.next_wait_deadline()).min()
    }

    pub(crate) fn targets(&self, id: &str) -> bool { self.previous_targets.contains(id) }

    pub(crate) fn settle_release(&mut self, id: &str) { self.released.remove(id); }

    pub(crate) fn trace_guard(&self) -> Option<Arc<std::sync::atomic::AtomicBool>> {
        self.trace.as_ref().map(|trace| trace.loss_flag())
    }

    pub(crate) fn provisional_expiry(&self) -> Option<Instant> { self.detector.next_expiry() }

    pub(crate) fn source(&self) -> PlaybackSource {
        self.failure.unwrap_or(if self.trace.is_some() { PlaybackSource::Listening } else { PlaybackSource::Inactive })
    }
}

// Public protocol examples described in DoviSwitch's documentation.
// Runs inside the packaged self-test, using the same parser and detector as
// the listener, without starting Windows tracing or touching any display.
pub(crate) fn offline_reference() -> bool {
    const A: &str = r"\\?\display#unit#a#{id}";
    const B: &str = r"\\?\display#unit#b#{id}";
    const HINT: &str = r"[SettingsHelper.cpp:118] GetDisplayMonitorInfo: ---DisplayMonitor--- DeviceId= [\\?\DISPLAY#UNIT#A#{id}], PanelId = [UNIT]";
    const MOVE: &str = r"[RendererEffect.cpp:585] CRendererEffect::RuntimeClassInitialize: Attribute change: CURRENT_DISPLAY_PATH_GUID, value = \\?\DISPLAY#UNIT#B#{id}";
    const INIT: &str = "[RendererEffect.cpp:323] CRendererEffect::InitDoviComponents: InitDoviComponents";
    const OUTPUT: &str = "[RendererEffect.cpp:1081] CRendererEffect::SetOutputType: API End SetOutputType";
    const FIRST: &str = "[RendererEffect.cpp:1469] CRendererEffect::ProcessInput: 1st call";
    const FRAME: &str = "[RendererEffect.cpp:1580] CRendererEffect::ProcessInput: displayMode=0";
    const END: &str = "[RendererEffect.cpp:1276] CRendererEffect::ProcessMessage: MFT_MESSAGE_NOTIFY_END_STREAMING";
    let targets = BTreeSet::from([A.to_owned(), B.to_owned()]);
    let id = Producer { pid: 77, birth: 10 };
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let event = |d: &mut Detector, ms, text: &str, selected: bool| {
        let body = text.encode_utf16().chain([0]).collect::<Vec<_>>();
        let Some(signal) = parse_signal(&body) else { return false; };
        d.renderer(id, 100 + ms * 10_000, signal, &targets, at(ms), || selected);
        true
    };
    let mut d = Detector::default();
    d.ready();
    if event(&mut d, 0, "[other] HDR10", true)
        || !event(&mut d, 1, HINT, false) || d.vote(A, at(1)).is_some()
        || !event(&mut d, 2, INIT, false) || d.vote(A, at(2)) != Some(Vote::Matched)
        || !event(&mut d, 3, OUTPUT, false) || !event(&mut d, 4, FIRST, false)
        || !event(&mut d, 5, MOVE, false) || d.vote(A, at(5)).is_some()
        || d.vote(B, at(5)) != Some(Vote::Matched) || !event(&mut d, 10, END, false)
        || d.next_wait_deadline() != Some(at(5010)) || !event(&mut d, 4000, FRAME, false)
        || d.next_wait_deadline().is_some() || !event(&mut d, 4010, END, false)
    { return false; }
    d.expire(at(9009));
    if d.vote(B, at(9009)) != Some(Vote::Matched) { return false; }
    d.expire(at(9010));
    if d.tracks(id) { return false; }
    if !event(&mut d, 9011, MOVE, false) || !event(&mut d, 9012, FIRST, false)
        || !event(&mut d, 9013, END, false) { return false; }
    // Drain a new route and stream before the timer callback. The old
    // anchor on B must expire first, even when both packets are queued.
    if !event(&mut d, 14013, HINT, false) || d.tracks(id)
        || !event(&mut d, 14014, OUTPUT, false) || d.vote(A, at(14014)) != Some(Vote::Matched)
        || d.vote(B, at(14014)).is_some() || d.next_wait_deadline() != Some(at(19014))
    { return false; }
    d.expire(at(19014));
    if d.vote(A, at(19014)).is_some() { return false; }
    for selected in [false, true] {
        let mut d = Detector::default();
        d.ready();
        if !event(&mut d, 0, FIRST, selected)
            || d.vote(A, start) != Some(Vote::Pending) || d.vote(B, start) != Some(Vote::Pending)
            || d.vote("unselected", start).is_some() { return false; }
        d.expire(at(5000));
        if !event(&mut d, 6000, HINT, selected) || d.vote(A, at(6000)).is_some()
            || !event(&mut d, 6500, FRAME, selected)
            || d.vote(A, at(6500)) != selected.then_some(Vote::Matched)
            || d.vote(B, at(6500)).is_some() { return false; }
        d.process_exited(id);
        if d.vote(A, at(6500)).is_some() { return false; }
    }
    true
}

#[test]
fn hdr_documented_renderer_sequence_and_optional_exact_player() {
    use crate::hdr_process_windows::matches_player;
    let path = r"C:\Apps\Player.exe".encode_utf16().collect::<Vec<_>>();
    assert!(offline_reference());
    assert!(!matches_player(&[], &path));
    assert!(!matches_player(&[r"D:\Apps\Player.exe".into()], &path));
    assert!(matches_player(&[r"c:\apps\PLAYER.EXE".into()], &path));
}

#[test]
fn hdr_disabled_denied_and_unavailable_never_supply_a_playback_vote() {
    let mut runtime = Runtime::default();
    let now = Instant::now();
    assert_eq!(runtime.source(), PlaybackSource::Inactive);
    for (code, status) in [(5, PlaybackSource::PermissionDenied), (50, PlaybackSource::Unavailable)] {
        // Actual Windows error mapping without opening a trace.
        runtime.opened(Err(std::io::Error::from_raw_os_error(code)));
        assert_eq!(runtime.source(), status);
        assert_eq!(runtime.content("a", now), Content::Unknown);
        assert!(runtime.deadline().is_none() && runtime.trace_guard().is_none());
        runtime.refresh(BTreeSet::new(), &[], None, false, now);
        assert_eq!(runtime.source(), PlaybackSource::Inactive);
    }
}
