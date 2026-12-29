//! Default-off, local qualification runtime. Never supplies a known-idle HDR10 vote
//! from process-level EventWriteString, and does not activate without enrollment.
use crate::{
    hdr_etw_fixture::{parse_signal, Signal},
    hdr_etw_windows::EtwSubscription,
    hdr_playback::{Detector, Producer, Vote},
    hdr_preference::Content,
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
    denied: bool,
}

impl Runtime {
    pub(crate) fn refresh(
        &mut self, targets: BTreeSet<String>, players: &[String],
        context: Option<Arc<dyn Fn() + Send + Sync>>,
        retry: bool, now: Instant,
    ) {
        let old = self.voted.clone();
        if retry { self.denied = false; }
        for target in self.previous_targets.difference(&targets) { self.detector.retire_display(target); }
        self.previous_targets = targets;
        if self.previous_targets.is_empty() || players.is_empty() {
            self.trace = None;
            self.held.clear();
            self.detector = Detector::default();
            self.next_recheck = None;
            self.denied = false;
        } else if !interactive_console() {
            self.trace = None;
            self.denied = true;
            self.detector.lose();
        } else if !self.denied && self.trace.is_none() {
            if let Some(repaint) = context {
                match EtwSubscription::start_with_notify(|words| parse_signal(words).filter(|value| !matches!(value, Signal::Heartbeat)), repaint) {
                    Ok(trace) => { self.trace = Some(trace); self.detector.ready(); }
                    Err(_) => { self.denied = true; self.detector.lose(); }
                }
            }
        }

        self.held.retain(|identity, process| {
            if players.contains(&process.path) { return true; }
            self.detector.process_exited(*identity);
            false
        });
        if self.held.is_empty() { self.next_recheck = None; }
        if self.next_recheck.is_some_and(|at| now >= at) {
            let (detector, denied) = (&mut self.detector, &mut self.denied);
            self.held.retain(|id, process| {
                if process.exited() || !players.contains(&process.path) {
                    detector.process_exited(*id);
                    false
                } else {
                    if !process.live() { detector.lose(); *denied = true; }
                    true
                }
            });
            if self.denied { self.trace = None; }
            self.next_recheck = (!self.held.is_empty()).then_some(now + PROCESS_RECHECK);
        }

        let mut failed = false;
        if let Some(trace) = &self.trace {
            for _ in 0..MAX_BATCH {
                let packet = match trace.try_receive() {
                    Ok(Some(packet)) => packet,
                    Ok(None) => break,
                    Err(_) => { failed = true; break; }
                };
                if matches!(packet.value, Signal::Heartbeat) { continue; }
                if matches!(packet.value, Signal::Active) {
                    if self.held.len() >= 16 { continue; }
                    let Some(process) = PlaybackProcess::verify(packet.pid, packet.filetime, players) else { continue; };
                    let id = process.id;
                    self.detector.positive_start(id, packet.filetime, self.previous_targets.clone(), now);
                    if self.detector.tracks(id) {
                        self.held.entry(id).or_insert(process);
                        if self.next_recheck.is_none() { self.next_recheck = Some(now + PROCESS_RECHECK); }
                    }
                    continue;
                }
                let Some((id, process)) = self.held.iter().find(|(id, process)| {
                    id.pid == packet.pid && id.birth <= packet.filetime && process.live()
                }) else {
                    if let Signal::DisplayPath(key) = packet.value {
                        if let Some(process) = PlaybackProcess::verify(packet.pid, packet.filetime, players) {
                            if crate::hdr_preference_windows::known_exact_target(&key) {
                                self.detector.hint(process.id, packet.filetime, &key, now);
                            }
                        }
                    }
                    continue;
                };
                if !players.contains(&process.path) { continue; }
                match packet.value {
                    Signal::DisplayPath(key) if crate::hdr_preference_windows::known_exact_target(&key) =>
                        self.detector.hint(*id, packet.filetime, &key, now),
                    Signal::End => self.detector.ambiguous_end(*id, packet.filetime),
                    _ => {}
                }
            }
        }
        if failed {
            self.trace = None;
            self.denied = true;
            self.detector.lose();
        }
        self.detector.expire(now);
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

    pub(crate) fn settle_release(&mut self, id: &str) { self.released.remove(id); }

    pub(crate) fn trace_guard(&self) -> Option<Arc<std::sync::atomic::AtomicBool>> {
        self.trace.as_ref().map(|trace| trace.loss_flag())
    }

    pub(crate) fn provisional_expiry(&self) -> Option<Instant> { self.detector.next_expiry() }

    pub(crate) fn available(&self) -> bool { self.trace.is_some() }
}
