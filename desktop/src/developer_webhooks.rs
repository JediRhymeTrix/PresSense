//! Dedicated, bounded webhook delivery lane. It does not run on the owner or
//! actuator thread. This module is not wired to a live HTTP implementation.
use crate::{
    developer_endpoint::Endpoint,
    developer_event_store::{event_name, payload},
    developer_event_wire::{Event, EventName, EventSurface},
};
use std::{
    future::poll_fn,
    num::NonZeroU64,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::{Acquire, Release, Relaxed}},
        mpsc::{self, SyncSender, TrySendError},
        Arc, Mutex,
    },
    task::{Poll, Waker},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const CAPACITY: usize = 16;
pub(crate) const MAX_AGE: Duration = Duration::from_secs(5);
const ATTEMPT_LIMIT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Rules([Option<Endpoint>; EventName::ALL.len()]);

impl Rules {
    pub fn is_empty(&self) -> bool { self.0.iter().all(Option::is_none) }

    pub fn set(&mut self, name: EventName, endpoint: Endpoint) -> bool {
        if !name.declared(EventSurface::Webhook) { return false; }
        self.0[Self::index(name)] = Some(endpoint);
        true
    }

    fn index(name: EventName) -> usize {
        match name {
            EventName::PresenceAway => 0,
            EventName::PresenceReturn => 1,
            EventName::DisplayWillRun => 2,
            EventName::HdrPreferenceWillChange => 3,
            EventName::HdrPreferenceChanged => 4,
        }
    }
}

/// Wakes the one in-flight delivery future without polling, including when
/// the queue retires while DNS/TLS is awaiting input. Cancellation can't undo
/// bytes already sent. Registration rechecks inside the lock to avoid races.
#[derive(Default)]
pub struct Cancellation {
    flag: AtomicBool,
    waiter: Mutex<Option<Waker>>,
    session_current: Option<fn() -> bool>,
}

impl Cancellation {
    pub fn is_cancelled(&self) -> bool {
        if self.flag.load(Acquire) { return true; }
        // Never poll for this. An already permitted worker rechecks the
        // local session just at outward admission points; loss is sticky.
        if self.session_current.is_some_and(|check| !check()) {
            self.flag.store(true, Release);
            return true;
        }
        self.flag.load(Acquire)
    }

    pub fn cancel(&self) {
        self.flag.store(true, Release);
        let wake = self.waiter.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(wake) = wake { wake.wake(); }
    }

    pub async fn cancelled(&self) {
        poll_fn(|ctx| {
            if self.is_cancelled() { return Poll::Ready(()); }
            let mut slot = self.waiter.lock().unwrap_or_else(|e| e.into_inner());
            if self.is_cancelled() { return Poll::Ready(()); }
            if !slot.as_ref().is_some_and(|old| old.will_wake(ctx.waker())) {
                *slot = Some(ctx.waker().clone());
            }
            Poll::Pending
        }).await
    }

    pub fn forget_waiter(&self) {
        self.waiter.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

/// Exact request only. A transport must enforce the absolute deadline (including
/// name lookup), honor the cancel lease, and neither redirect nor retry.
pub trait Transport: Send + 'static {
    fn post(&mut self, endpoint: &Endpoint, body: &[u8], deadline: Instant, cancelled: &Cancellation) -> Result<(), Failure>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure { Unsupported, Cancelled, Io, Timeout, Rejected }

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Admission { Disabled, Retiring, Stale, Unmatched, Full, Queued }

#[derive(Default)]
struct Counters {
    dropped_full: AtomicUsize,
    expired: AtomicUsize,
    delivered: AtomicUsize,
    failed: AtomicUsize,
}

#[derive(Default, Debug, Clone, Copy, Eq, PartialEq)]
pub struct Stats {
    pub dropped_full: usize,
    pub expired: usize,
    pub delivered: usize,
    pub failed: usize,
}

struct Job { event: Event, occurred: Instant }

struct Worker {
    epoch: NonZeroU64,
    enabled: [bool; EventName::ALL.len()],
    cancel: Arc<Cancellation>,
    stats: Arc<Counters>,
    input: Option<SyncSender<Job>>,
    thread: JoinHandle<()>,
}

#[derive(Default)]
pub struct Webhooks {
    last_epoch: u64,
    worker: Option<Worker>,
}

impl Webhooks {
    /// No rule means no queue, thread, transport construction or network use.
    /// If the old transport is still returning, refuse a new activation rather
    /// than leave unbounded or overlapping workers.
    pub fn start<T: Transport>(
        &mut self,
        epoch: NonZeroU64,
        rules: Rules,
        transport: impl FnOnce() -> T + Send + 'static,
    ) -> std::io::Result<bool> {
        self.start_with_fence(epoch, rules, transport, None)
    }

    pub fn start_with_fence<T: Transport>(
        &mut self, epoch: NonZeroU64, rules: Rules, transport: impl FnOnce() -> T + Send + 'static,
        session_current: Option<fn() -> bool>,
    ) -> std::io::Result<bool> {
        self.reap();
        if self.worker.is_some() || epoch.get() <= self.last_epoch || rules.is_empty() {
            return Ok(false);
        }
        let enabled = std::array::from_fn(|i| rules.0[i].is_some());
        let (input, jobs) = mpsc::sync_channel::<Job>(CAPACITY);
        let cancel = Arc::new(Cancellation { session_current, ..Cancellation::default() });
        let stats = Arc::new(Counters::default());
        let worker_cancel = Arc::clone(&cancel);
        let worker_stats = Arc::clone(&stats);
        let thread = thread::Builder::new().name("presense-webhooks".into()).spawn(move || {
            let mut factory = Some(transport);
            let mut client = None;
            while let Ok(job) = jobs.recv() {
                if worker_cancel.is_cancelled() { break; }
                let now = Instant::now();
                let expiry = job.occurred + MAX_AGE;
                if now >= expiry {
                    worker_stats.expired.fetch_add(1, Relaxed);
                    continue;
                }
                let Some(endpoint) = &rules.0[Rules::index(event_name(job.event))] else { continue; };
                let Ok(body) = serde_json::to_vec(&payload(job.event)) else {
                    worker_stats.failed.fetch_add(1, Relaxed);
                    continue;
                };
                // No network is touched until a newly accepted, matched event.
                let client = client.get_or_insert_with(|| factory.take().expect("single transport factory")());
                if worker_cancel.is_cancelled() { break; }
                let outcome = client.post(endpoint, &body, expiry.min(now + ATTEMPT_LIMIT), &worker_cancel);
                if outcome.is_ok() { worker_stats.delivered.fetch_add(1, Relaxed); }
                else { worker_stats.failed.fetch_add(1, Relaxed); }
            }
        })?;
        self.last_epoch = epoch.get();
        self.worker = Some(Worker { epoch, enabled, cancel, stats, input: Some(input), thread });
        Ok(true)
    }

    /// Single producer, ordered fresh input only; never called on the native
    /// dispatch path. Drop newest under pressure. Caller never waits for HTTP.
    pub fn submit(&self, event: Event, occurred: Instant) -> Admission {
        let Some(w) = &self.worker else { return Admission::Disabled; };
        let Some(input) = &w.input else { return Admission::Retiring; };
        if event.stream_epoch != w.epoch.get() { return Admission::Stale; }
        if !w.enabled[Rules::index(event_name(event))] { return Admission::Unmatched; }
        match input.try_send(Job { event, occurred }) {
            Ok(()) => Admission::Queued,
            Err(TrySendError::Full(_)) => {
                w.stats.dropped_full.fetch_add(1, Relaxed);
                Admission::Full
            }
            Err(TrySendError::Disconnected(_)) => Admission::Retiring,
        }
    }

    /// Cancel queued work, not bytes already sent. An in-flight transport may
    /// run up to its deadline. Do not start another until it actually reaps.
    pub fn stop(&mut self) {
        if let Some(w) = &mut self.worker {
            w.cancel.cancel();
            w.input.take();
        }
    }

    pub(crate) fn ready_for_replacement(&mut self) -> bool {
        self.reap();
        self.worker.is_none()
    }

    pub fn reap(&mut self) {
        if self.worker.as_ref().is_some_and(|w| w.thread.is_finished()) {
            if let Some(w) = self.worker.take() { let _ = w.thread.join(); }
        }
    }

    #[cfg(all(windows, feature = "developer-webhooks-transport"))]
    pub(crate) fn delivery_stats(&self) -> Option<Stats> {
        self.worker.as_ref().map(|_| self.stats())
    }

    pub fn stats(&self) -> Stats {
        self.worker.as_ref().map_or_else(Stats::default, |w| Stats {
            dropped_full: w.stats.dropped_full.load(Relaxed),
            expired: w.stats.expired.load(Relaxed),
            delivered: w.stats.delivered.load(Relaxed),
            failed: w.stats.failed.load(Relaxed),
        })
    }
}
impl Drop for Webhooks { fn drop(&mut self) { self.stop(); } }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::developer_event_wire::parse;
    use std::sync::mpsc::{channel, Receiver, Sender};

    type Report = (String, Duration);
    struct Fake { output: Sender<Report>, release: Receiver<()> }
    impl Transport for Fake {
        fn post(&mut self, _: &Endpoint, body: &[u8], deadline: Instant, cancelled: &Cancellation) -> Result<(), Failure> {
            self.output.send((String::from_utf8(body.to_vec()).unwrap(), deadline.saturating_duration_since(Instant::now()))).unwrap();
            let _ = self.release.recv_timeout(Duration::from_secs(3));
            if cancelled.is_cancelled() { Err(Failure::Cancelled) } else { Ok(()) }
        }
    }
    fn epoch(n: u64) -> NonZeroU64 { NonZeroU64::new(n).unwrap() }
    fn event(e: u64, seq: u64, name: &str) -> Event { parse(&format!("PSE1 {e} {seq} 0 0 {name}")).unwrap() }
    fn rules() -> Rules {
        let mut r = Rules::default();
        assert!(r.set(EventName::PresenceAway, Endpoint::parse("http://127.0.0.1:8123/private-target", true).unwrap()));
        r
    }
    fn factory() -> Fake { panic!("transport must not be constructed") }

    #[test]
    fn local_session_scope_loss_refuses_network_without_another_native_row() {
        use std::sync::atomic::AtomicBool;
        static LOCAL: AtomicBool = AtomicBool::new(true);
        fn allowed() -> bool { LOCAL.load(Acquire) }
        LOCAL.store(false, Release);
        let mut queue = Webhooks::default();
        let (factory_seen, proof) = mpsc::sync_channel(1);
        queue.start_with_fence(epoch(1), rules(), move || -> Fake {
            let _ = factory_seen.try_send(());
            panic!("session denied: real transport factory may not run")
        }, Some(allowed)).unwrap();
        assert_eq!(queue.submit(event(1, 1, "presence.away.confirmed"), Instant::now()), Admission::Queued);
        assert!(proof.recv_timeout(Duration::from_secs(1)).is_err());
        let cancel = Cancellation { session_current: Some(allowed), ..Cancellation::default() };
        assert!(cancel.is_cancelled());
        LOCAL.store(true, Release);
        assert!(cancel.is_cancelled(), "unlock must not restore an old delivery lease");
    }

    #[test]
    fn no_transport_for_disabled_unmatched_or_stale() {
        let mut w = Webhooks::default();
        assert!(!w.start(epoch(1), Rules::default(), factory).unwrap());
        let now = Instant::now();
        assert_eq!(w.submit(event(1,1,"presence.away.confirmed"), now), Admission::Disabled);
        assert!(w.start(epoch(1), rules(), factory).unwrap());
        assert_eq!(w.submit(event(2,1,"presence.away.confirmed"), now), Admission::Stale);
        assert_eq!(w.submit(event(1,1,"presence.return.confirmed"), now), Admission::Unmatched);
        w.stop();
    }

    #[test]
    fn max_backlog_drop_newest_retire_without_egress_or_worker_growth() {
        let (output, observed) = channel();
        let (release, permit) = channel();
        let mut w = Webhooks::default();
        w.start(epoch(3), rules(), move || Fake { output, release: permit }).unwrap();
        let send = |w: &Webhooks, i| w.submit(event(3,i,"presence.away.confirmed"), Instant::now());
        assert_eq!(send(&w, 1), Admission::Queued);
        let (body, budget) = observed.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(budget <= ATTEMPT_LIMIT && !budget.is_zero());
        assert!(body.contains("presence.away.confirmed") && !body.contains("private-target"));
        for i in 2..=CAPACITY+1 { assert_eq!(send(&w, i as u64), Admission::Queued); }
        assert_eq!(send(&w, 1 + (CAPACITY + 1) as u64), Admission::Full);
        assert_eq!(w.stats().dropped_full, 1);
        w.stop();
        assert_eq!(send(&w, 99), Admission::Retiring);
        assert!(!w.start(epoch(4), rules(), factory).unwrap());
        release.send(()).unwrap();
        assert!(observed.recv_timeout(Duration::from_secs(1)).is_err());
        let deadline = Instant::now() + Duration::from_secs(1);
        while w.worker.is_some() && Instant::now() < deadline { w.reap(); thread::yield_now(); }
        assert!(w.worker.is_none() && w.start(epoch(4), rules(), factory).unwrap());
    }

    #[test]
    fn expired_records_never_create_transport() {
        let mut w = Webhooks::default();
        w.start(epoch(1), rules(), factory).unwrap();
        let past = Instant::now() - MAX_AGE;
        assert_eq!(w.submit(event(1, 1, "presence.away.confirmed"), past), Admission::Queued);
        let deadline = Instant::now() + Duration::from_secs(1);
        while w.stats().expired == 0 && Instant::now() < deadline { thread::yield_now(); }
        assert_eq!(w.stats().expired, 1);
    }
}
