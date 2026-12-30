//! Process-scoped playback claims. No trace, native API, or preference writer.
use crate::hdr_etw_fixture::Signal;
use std::{collections::{BTreeMap, BTreeSet}, time::{Duration, Instant}};

const WINDOW: Duration = Duration::from_secs(5);
const COOLDOWN: Duration = Duration::from_secs(10);
const MAX_PRODUCERS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Producer {
    pub(crate) pid: u32,
    pub(crate) birth: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Vote { Pending, Matched, Held }

enum Phase {
    Provisional { recipients: BTreeSet<String>, expires: Instant },
    Waiting { recipients: BTreeSet<String>, expires: Instant },
    Anchored { display: String, ambiguous: bool },
    Outside,
    TimedOut,
    Spent,
}

struct Episode {
    sample: u64,
    phase: Phase,
    ambiguous_seed: bool,
    initialized: bool,
    first: bool,
    frames: bool,
    overlap: bool,
    ending: Option<Instant>,
    // Early Dolby activation is positive, but setup may abort before input.
    startup_until: Option<Instant>,
    late: Option<Early>,
}
impl Episode {
    fn deadline(&self) -> Option<Instant> {
        self.ending.into_iter().chain(self.startup_until).min()
    }
}

struct Early { sample: u64, display: String, ambiguous: bool }
const EARLY_MAX_AGE: u64 = 30_000_000; // FILETIME ticks (~3 seconds)

#[derive(Default)]
pub(crate) struct Detector {
    producers: BTreeMap<Producer, Episode>,
    early: BTreeMap<Producer, Early>,
    next_open: Option<Instant>,
    healthy: bool,
}

impl Detector {
    pub(crate) fn ready(&mut self) { self.healthy = true; }
    pub(crate) fn lose(&mut self) {
        self.healthy = false;
        self.early.clear();
        for e in self.producers.values_mut() {
            e.ending = None;
            e.late = None;
            e.overlap = true;
            if let Phase::Anchored { ambiguous, .. } = &mut e.phase { *ambiguous = true; }
        }
    }

    // Matches the published DolbyVisionPlugin lifecycle. The caller has
    // verified the ETW source, local session, exact live process and any
    // monitor path. No window title or application census participates.
    pub(crate) fn renderer(
        &mut self, id: Producer, sample: u64, signal: Signal, targets: &BTreeSet<String>,
        now: Instant, supplemental: impl FnOnce() -> bool,
    ) {
        // The worker can deliver a queued packet before servicing its timer.
        // Retire old affinity before comparing timestamps or cancelling an End.
        self.expire(now);
        if !self.healthy || id.pid == 0 || id.birth == 0 || sample < id.birth || targets.is_empty()
            || self.producers.get(&id).is_some_and(|e| sample <= e.sample)
        { return; }
        match signal {
            Signal::DisplayPath(key) => {
                if let Some(e) = self.producers.get_mut(&id) {
                    // A single renderer with positive frame evidence can move
                    // between outputs, including off a managed screen. Conflicting
                    // startup hints or overlapping streams cannot transfer a claim.
                    if !e.ambiguous_seed && !e.overlap && e.ending.is_none() {
                        if e.frames && matches!(e.phase, Phase::Anchored { ambiguous: false, .. } | Phase::Outside) {
                            e.sample = sample;
                            e.phase = if targets.contains(&key) {
                                Phase::Anchored { display: key, ambiguous: false }
                            } else { Phase::Outside };
                            return;
                        }
                        if matches!(e.phase, Phase::TimedOut) && supplemental() {
                            // Optional exact executable: a late path AND a new
                            // frame may identify one display. Never repeat fanout.
                            let late = e.late.get_or_insert_with(|| Early { sample, display: key.clone(), ambiguous: false });
                            late.ambiguous |= late.display != key;
                            late.sample = sample;
                            e.sample = sample;
                            return;
                        }
                    }
                }
                self.hint(id, sample, &key, now);
            }
            Signal::End => {
                self.early.remove(&id);
                let Some(e) = self.producers.get_mut(&id) else { return; };
                if e.overlap || e.ambiguous_seed || matches!(e.phase, Phase::Anchored { ambiguous: true, .. }) {
                    self.ambiguous_end(id, sample);
                } else {
                    e.sample = sample;
                    e.late = None;
                    e.ending.get_or_insert(now + WINDOW);
                }
            }
            Signal::Initialize | Signal::OutputReady | Signal::Active | Signal::Heartbeat => {
                if !self.tracks(id) { self.positive_start(id, sample, targets.clone(), now); }
                let Some(e) = self.producers.get_mut(&id) else { return; };
                let restarting = e.ending.take().is_some();
                if restarting {
                    // Renegotiation or consecutive episodes within five seconds.
                    e.first = false;
                    e.initialized = false;
                }
                e.sample = sample;
                if matches!(signal, Signal::Initialize | Signal::OutputReady) && (!e.frames || restarting)
                    && !matches!(e.phase, Phase::Spent | Phase::TimedOut | Phase::Outside) {
                    // Exact StreamActive messages switch immediately. Repeated
                    // negotiation cannot keep a frame-less startup alive.
                    e.startup_until.get_or_insert(now + WINDOW);
                }
                if signal == Signal::Initialize {
                    e.overlap |= e.initialized || e.first;
                    e.initialized = true;
                }
                if signal == Signal::Active {
                    e.overlap |= e.first;
                    e.first = true;
                }
                if e.overlap {
                    e.late = None;
                    if let Phase::Anchored { ambiguous, .. } = &mut e.phase { *ambiguous = true; }
                }
                if matches!(signal, Signal::Active | Signal::Heartbeat) {
                    e.frames = true;
                    e.startup_until = None;
                    if let Some(hint) = e.late.take() {
                        if !hint.ambiguous && !e.overlap && sample - hint.sample <= EARLY_MAX_AGE
                            && targets.contains(&hint.display) && supplemental() {
                            e.phase = Phase::Anchored { display: hint.display, ambiguous: false };
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn positive_start(
        &mut self, identity: Producer, sample: u64, recipients: BTreeSet<String>, now: Instant,
    ) {
        if !self.healthy || identity.pid == 0 || identity.birth == 0 || sample < identity.birth
            || self.producers.contains_key(&identity) || self.producers.len() >= MAX_PRODUCERS
            || recipients.is_empty() || recipients.len() > 16
        { return; }
        self.early.retain(|_, hint| sample.checked_sub(hint.sample).is_some_and(|age| age <= EARLY_MAX_AGE));
        let early = self.early.remove(&identity);
        let ambiguous_seed = early.as_ref().is_some_and(|hint| hint.ambiguous);
        let phase = match early.filter(|hint| !hint.ambiguous) {
            Some(hint) if recipients.contains(&hint.display) => Phase::Anchored { display: hint.display, ambiguous: false },
            Some(_) => Phase::Outside, // Known, unselected output.
            None if self.next_open.is_some_and(|before| now < before) =>
                Phase::Waiting { recipients, expires: now + WINDOW },
            None => {
                self.next_open = Some(now + COOLDOWN);
                Phase::Provisional { recipients, expires: now + WINDOW }
            }
        };
        self.producers.insert(identity, Episode { sample, phase, ambiguous_seed, initialized: false,
            first: false, frames: false, overlap: false, ending: None, startup_until: None, late: None });
    }

    pub(crate) fn hint(&mut self, identity: Producer, sample: u64, display: &str, now: Instant) {
        if !self.healthy { return; }
        let Some(episode) = self.producers.get_mut(&identity) else {
            if identity.pid == 0 || identity.birth == 0 || sample < identity.birth || display.len() > 1024 { return; }
            self.early.retain(|_, h| sample.checked_sub(h.sample).is_none_or(|age| age <= EARLY_MAX_AGE));
            if self.early.len() >= MAX_PRODUCERS && !self.early.contains_key(&identity) { return; }
            let early = self.early.entry(identity).or_insert_with(|| Early { sample, display: display.to_owned(), ambiguous: false });
            if sample >= early.sample {
                early.ambiguous |= early.display != display;
                early.sample = sample;
            }
            return;
        };
        if sample <= episode.sample { return; }
        episode.sample = sample;
        match &mut episode.phase {
            Phase::Provisional { recipients, expires } | Phase::Waiting { recipients, expires }
                if !episode.ambiguous_seed && !episode.overlap && now < *expires => {
                episode.phase = if recipients.contains(display) {
                    Phase::Anchored { display: display.to_owned(), ambiguous: false }
                } else {
                    // A validated exact non-selected output ends speculation
                    // without granting authority over that output.
                    Phase::Outside
                };
            }
            Phase::Anchored { display: anchored, ambiguous } if anchored != display => { *ambiguous = true; }
            _ => {}
        }
    }

    /// Published end messages have no distinct renderer identity. Do not
    /// relinquish a monitor on a process-scoped end of uncertain ownership.
    pub(crate) fn ambiguous_end(&mut self, identity: Producer, sample: u64) {
        if !self.healthy { return; }
        let Some(episode) = self.producers.get_mut(&identity) else { return; };
        if sample <= episode.sample { return; }
        episode.sample = sample;
        episode.ending = None;
        episode.overlap = true;
        if let Phase::Anchored { ambiguous, .. } = &mut episode.phase { *ambiguous = true; }
    }

    pub(crate) fn process_exited(&mut self, identity: Producer) {
        self.producers.remove(&identity);
        self.early.remove(&identity);
    }

    pub(crate) fn tracks(&self, identity: Producer) -> bool { self.producers.contains_key(&identity) }

    pub(crate) fn retire_display(&mut self, id: &str) {
        for episode in self.producers.values_mut() {
            if episode.late.as_ref().is_some_and(|hint| hint.display == id) { episode.late = None; }
            match &mut episode.phase {
                Phase::Provisional { recipients, .. } | Phase::Waiting { recipients, .. } => { recipients.remove(id); }
                Phase::Anchored { display, .. } if display == id => episode.phase = Phase::Spent,
                _ => {}
            }
        }
    }

    pub(crate) fn expire(&mut self, now: Instant) {
        for episode in self.producers.values_mut() {
            if matches!(episode.phase, Phase::Provisional { expires, .. } | Phase::Waiting { expires, .. } if now >= expires) {
                // Keep the consumed fanout budget. Only the existing exact
                // supplemental path plus a fresh frame may recover it.
                episode.phase = Phase::TimedOut;
                episode.startup_until = None;
            }
        }
        self.producers.retain(|_, e| e.deadline().is_none_or(|until| now < until));
    }

    pub(crate) fn next_wait_deadline(&self) -> Option<Instant> {
        self.producers.values().filter_map(|episode| match episode.phase {
            Phase::Waiting { expires, .. } => Some(expires),
            _ => None,
        }).chain(self.producers.values().filter_map(Episode::deadline)).min()
    }

    pub(crate) fn next_expiry(&self) -> Option<Instant> {
        self.producers.values().filter_map(|episode| match episode.phase {
            Phase::Provisional { expires, .. } => Some(expires),
            _ => None,
        }).min()
    }

    pub(crate) fn vote(&self, target: &str, now: Instant) -> Option<Vote> {
        let mut best = None;
        for e in self.producers.values() {
            if e.deadline().is_some_and(|until| now >= until) { continue; }
            match &e.phase {
                Phase::Anchored { display, ambiguous } if display == target => {
                    let vote = if *ambiguous || !self.healthy { Vote::Held } else { Vote::Matched };
                    if best != Some(Vote::Matched) || vote == Vote::Matched { best = Some(vote); }
                }
                Phase::Provisional { recipients, expires } if now < *expires && recipients.contains(target) => {
                    if best.is_none() { best = Some(Vote::Pending); }
                }
                _ => {}
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn set(x: &[&str]) -> BTreeSet<String> { x.iter().map(|s| s.to_string()).collect() }
    const A: Producer = Producer { pid: 10, birth: 100 };
    const B: Producer = Producer { pid: 11, birth: 100 };

    #[test]
    fn hdr_queued_activity_cannot_revive_an_expired_display() {
        let start = Instant::now();
        let targets = set(&["a", "b"]);
        for delay in [4999_u64, 5000, 5001] {
            let mut d = Detector::default();
            d.ready();
            let end = start + Duration::from_secs(1);
            let queued = end + Duration::from_millis(delay);
            d.renderer(A, 101, Signal::DisplayPath("a".into()), &targets, start, || false);
            d.renderer(A, 102, Signal::Active, &targets, start, || false);
            d.renderer(A, 103, Signal::End, &targets, end, || false);
            assert_eq!(d.next_wait_deadline(), Some(end + WINDOW));
            // The real worker can drain the packet before its scheduled expiry tick.
            d.renderer(A, 104, Signal::Heartbeat, &targets, queued, || false);
            d.expire(queued);
            if delay < 5000 {
                assert_eq!(d.vote("a", queued), Some(Vote::Matched));
                assert_eq!(d.vote("b", queued), None);
                assert!(d.next_wait_deadline().is_none());
            } else {
                assert_eq!(d.vote("a", queued), Some(Vote::Pending));
                assert_eq!(d.vote("b", queued), Some(Vote::Pending));
                d.renderer(A, 105, Signal::DisplayPath("b".into()), &targets, queued, || false);
                assert_eq!(d.vote("a", queued), None);
                assert_eq!(d.vote("b", queued), Some(Vote::Matched));
            }
            assert_eq!(d.vote("unselected", queued), None);
        }
    }

    #[test]
    fn hdr_queued_early_start_is_immediate_but_an_aborted_start_cannot_hold_a_display() {
        let start = Instant::now();
        let targets = set(&["a", "b"]);
        for signal in [Signal::Initialize, Signal::OutputReady] {
            let mut d = Detector::default();
            d.ready();
            d.renderer(A, 101, Signal::DisplayPath("a".into()), &targets, start, || false);
            d.renderer(A, 102, signal, &targets, start, || false);
            assert_eq!(d.vote("a", start), Some(Vote::Matched));
            assert_eq!(d.vote("b", start), None);
            let before = start + WINDOW - Duration::from_millis(1);
            d.renderer(A, 103, Signal::OutputReady, &targets, before, || false);
            assert_eq!(d.vote("a", before), Some(Vote::Matched));
            assert_eq!(d.next_wait_deadline(), Some(start + WINDOW));
            assert_eq!(d.vote("a", start + WINDOW), None);
            d.expire(start + WINDOW);
            assert_eq!(d.vote("a", start + WINDOW), None);
        }
    }

    #[test]
    fn hdr_provisional_lease_is_healthy_selected_once_and_bounded() {
        let mut d=Detector::default();
        let now=Instant::now();
        d.positive_start(A,101,set(&["panel-1","panel-2"]),now);
        assert!(d.vote("panel-1",now).is_none());
        d.ready();
        d.positive_start(A,101,set(&["panel-1","panel-2"]),now);
        assert_eq!(d.vote("panel-1",now),Some(Vote::Pending));
        assert!(d.vote("other",now).is_none());
        d.positive_start(A,102,set(&["other"]),now+Duration::from_secs(1));
        assert_eq!(d.next_expiry(),Some(now+WINDOW));
        d.expire(now+WINDOW);
        assert!(d.vote("panel-1",now+WINDOW).is_none());
        d.positive_start(A,103,set(&["panel-1"]),now+COOLDOWN);
        assert!(d.vote("panel-1",now+COOLDOWN).is_none());
    }

    #[test]
    fn hdr_fresh_hint_only_narrows_and_ambiguous_end_cannot_release_a_renderer() {
        let mut d=Detector::default();
        let now=Instant::now();
        d.ready();
        d.positive_start(A,105,set(&["a","b"]),now);
        d.hint(A,104,"a",now);
        assert_eq!(d.vote("a",now),Some(Vote::Pending));
        d.hint(A,107,"b",now);
        assert!(d.vote("a",now).is_none());
        assert_eq!(d.vote("b",now),Some(Vote::Matched));
        d.hint(A,108,"a",now);
        d.ambiguous_end(A,109);
        assert!(d.vote("a",now).is_none());
        assert_eq!(d.vote("b",now),Some(Vote::Held));
        d.process_exited(Producer { pid: A.pid, birth: A.birth + 1 });
        assert_eq!(d.vote("b",now),Some(Vote::Held));
        d.process_exited(A);
        assert!(d.vote("b",now).is_none());
    }

    #[test]
    fn hdr_other_live_producer_retains_vote_and_loss_does_not_expand() {
        let mut d=Detector::default();
        let now=Instant::now();
        d.ready();
        d.positive_start(A,101,set(&["a","b"]),now);
        d.hint(A,102,"a",now);
        let later=now+COOLDOWN;
        d.positive_start(B,201,set(&["a"]),later);
        d.hint(B,202,"a",later);
        d.lose();
        d.hint(B,203,"b",later);
        d.process_exited(A);
        assert_eq!(d.vote("a",later),Some(Vote::Held));
        assert!(d.vote("b",later).is_none());
        d.retire_display("a");
        assert!(d.vote("a",later).is_none());
    }

    #[test]
    fn hdr_documented_hint_before_first_frame_can_bind_one_target_without_fanout() {
        let now=Instant::now();
        let mut d=Detector::default();
        d.ready();
        d.hint(A,101,"b",now);
        assert!(d.vote("a",now).is_none() && d.vote("b",now).is_none());
        d.positive_start(A,102,set(&["a","b"]),now);
        assert!(d.tracks(A));
        assert_eq!(d.vote("b",now),Some(Vote::Matched));
        assert!(d.vote("a",now).is_none());
        d.process_exited(A);
        assert!(d.vote("b",now).is_none());
    }

    #[test]
    fn hdr_competing_prestart_hints_never_establish_a_sustained_display() {
        let now=Instant::now();
        let mut d=Detector::default();
        d.ready();
        d.hint(A,101,"a",now);
        d.hint(A,102,"b",now);
        d.positive_start(A,103,set(&["a","b"]),now);
        d.hint(A,104,"b",now);
        assert_eq!(d.vote("b",now),Some(Vote::Pending));
        d.expire(now+WINDOW);
        assert!(d.vote("b",now+WINDOW).is_none());
    }

    #[test]
    fn hdr_precisely_anchored_parallel_players_are_not_rate_limited() {
        let mut d=Detector::default();
        let now=Instant::now();
        d.ready();
        let c=Producer{pid:12,birth:100};
        // Start a truly provisional claim to fill the global cooldown.
        d.positive_start(c,101,set(&["a","b"]),now);
        d.hint(A,102,"a",now);
        d.positive_start(A,103,set(&["a","b"]),now);
        d.hint(B,104,"a",now);
        d.positive_start(B,105,set(&["a","b"]),now);
        assert_eq!(d.vote("a",now),Some(Vote::Matched));
        assert_eq!(d.vote("b",now),Some(Vote::Pending));
        d.process_exited(c);
        assert!(d.vote("b",now).is_none());
        d.process_exited(A);
        assert_eq!(d.vote("a",now),Some(Vote::Matched));
        d.process_exited(B);
        assert!(d.vote("a",now).is_none());
    }

    #[test]
    fn hdr_exact_late_unselected_display_ends_the_provisional_lease() {
        let mut d=Detector::default();
        let now=Instant::now();
        d.ready();
        d.positive_start(A,101,set(&["a","b"]),now);
        assert_eq!(d.vote("a",now),Some(Vote::Pending));
        assert_eq!(d.vote("b",now),Some(Vote::Pending));
        d.hint(A,102,"unselected-c",now);
        for display in ["a","b","unselected-c"] {
            assert!(d.vote(display,now).is_none());
        }
        assert!(d.next_expiry().is_none());
        d.hint(A,103,"b",now);
        assert!(d.vote("b",now).is_none());
    }
}
