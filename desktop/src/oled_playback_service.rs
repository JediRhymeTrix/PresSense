//! Owner-private, lazy supervisor. Never waits for a suspended native service.
//! An unretired job retains its slot even after local authorization is revoked.
#![allow(dead_code)]
use std::{
    sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering}},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
const MAX_VERSION: u64 = u64::MAX >> 2;
const STARTUP: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Status { Unavailable = 0, NotPlaying = 1, Playing = 2 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ArmResult { Started, PendingRetirement, Unavailable }

#[derive(Default)]
pub(crate) struct ArmOnce { finished: bool }
impl ArmOnce {
    pub(crate) fn step(&mut self, admit: impl FnOnce() -> ArmResult) {
        if !self.finished { self.finished = admit() != ArmResult::PendingRetirement; }
    }
    pub(crate) fn reset(&mut self) { self.finished = false; }
}

pub(crate) struct Lane {
    word: AtomicU64,
    canceled: AtomicBool,
    initialized: AtomicBool,
    deadline: Instant,
}

impl Lane {
    fn new(deadline: Instant) -> Self {
        Self { word: AtomicU64::new(4), canceled: false.into(),
            initialized: false.into(), deadline }
    }
    /// Native callback must invalidate synchronously, before scheduling service.
    pub(crate) fn invalidate(&self) -> u64 {
        let mut old = self.word.load(Ordering::Acquire);
        loop {
            let version = old >> 2;
            if version == 0 || self.canceled() { return 0; }
            let next = if version == MAX_VERSION { 0 } else { (version + 1) << 2 };
            match self.word.compare_exchange_weak(old, next, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return next >> 2,
                Err(actual) => old = actual,
            }
        }
    }
    pub(crate) fn version(&self) -> u64 { self.word.load(Ordering::Acquire) >> 2 }
    pub(crate) fn canceled(&self) -> bool { self.canceled.load(Ordering::Acquire) }
    /// Race-safe stale results cannot restore positive authorization. Only
    /// a complete census may publish known playing/not-playing for its version.
    pub(crate) fn publish(&self, version: u64, status: Status, now: Instant) -> bool {
        if version == 0 || version >= MAX_VERSION || self.canceled()
            || (!self.initialized.load(Ordering::Acquire) && now >= self.deadline) {
            return false;
        }
        if status == Status::Unavailable { return false; }
        // Give a complete sample its own version. The gate can already have
        // consumed this dirty version as Unavailable while provider work ran.
        if self.word.compare_exchange(version << 2, ((version + 1) << 2) | status as u64,
            Ordering::AcqRel, Ordering::Acquire).is_err() { return false; }
        self.initialized.store(true, Ordering::Release);
        true
    }
    fn revoke(&self) {
        self.canceled.store(true, Ordering::Release);
        self.word.store(0, Ordering::Release);
    }
}

struct Job {
    scope: u64,
    lane: Arc<Lane>,
    thread: JoinHandle<()>,
    wake_cancel: Box<dyn Fn() + Send>,
}

#[derive(Clone)]
pub(crate) struct Proof { lane: Arc<Lane>, version: u64 }
impl Proof {
    pub(crate) fn current(&self) -> bool {
        !self.lane.canceled() &&
            self.lane.word.load(Ordering::Acquire) == (self.version << 2) | Status::Playing as u64
    }
}
#[derive(Default)]
pub(crate) struct Slot { job: Option<Job> }
impl Slot {
    /// The owner holds exactly one Slot for its entire lifetime (not one per
    /// output or Rules pane). No closures run and no job exists while disabled.
    pub(crate) fn arm(&mut self, scope: u64, now: Instant,
        wake_cancel: impl Fn() + Send + 'static,
        run: impl FnOnce(Arc<Lane>) + Send + 'static) -> bool {
        self.reap();
        if scope == 0 || self.job.is_some() { return false; }
        let Some(deadline) = now.checked_add(STARTUP) else { return false; };
        let lane = Arc::new(Lane::new(deadline));
        let worker = Arc::clone(&lane);
        let Ok(thread) = thread::Builder::new().name("oled-playback-observer".into())
            .spawn(move || { if !worker.canceled() { run(worker); } })
            else { return false; };
        self.job = Some(Job { scope, lane, thread, wake_cancel: Box::new(wake_cancel) });
        true
    }
    pub(crate) fn disarm(&self) {
        if let Some(job) = &self.job {
            if !job.lane.canceled() {
                job.lane.revoke();
                // Contract: signal a native wait object only. Never join,
                // unsubscribe or run a provider call in the effect owner.
                (job.wake_cancel)();
            }
        }
    }
    pub(crate) fn reap(&mut self) {
        if self.job.as_ref().is_some_and(|job| job.thread.is_finished()) {
            // No join wait. A real driver must not return until registrations
            // are retired or only inert callbacks with weak ownership remain.
            self.job.take();
        }
    }
    pub(crate) fn observe(&self, scope: u64, now: Instant) -> (u64, Status) {
        let Some(job) = &self.job else { return (0, Status::Unavailable); };
        if job.scope != scope || job.lane.canceled() || job.thread.is_finished() {
            return (0, Status::Unavailable);
        }
        if !job.lane.initialized.load(Ordering::Acquire) && now >= job.lane.deadline {
            self.disarm();
            return (0, Status::Unavailable);
        }
        let word = job.lane.word.load(Ordering::Acquire);
        let status = match word & 3 {
            1 => Status::NotPlaying, 2 => Status::Playing, _ => Status::Unavailable,
        };
        (word >> 2, status)
    }
    pub(crate) fn proof(&self, scope: u64, now: Instant, version: u64) -> Option<Proof> {
        if !self.current(scope, now, version) { return None; }
        Some(Proof { lane: self.job.as_ref()?.lane.clone(), version })
    }
    pub(crate) fn current(&self, scope: u64, now: Instant, version: u64) -> bool {
        version != 0 && self.observe(scope, now) == (version, Status::Playing)
    }
}
impl Drop for Slot { fn drop(&mut self) { self.disarm(); } }

#[cfg(windows)]
#[path = "oled_playback_service_windows.rs"]
mod native;
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    #[test]
    fn default_does_not_start_and_expired_startup_is_quarantined() {
        let mut slot = Slot::default();
        let now = Instant::now();
        assert_eq!(slot.observe(1, now), (0, Status::Unavailable));
        assert!(slot.job.is_none());
        let (release, blocked) = channel();
        let (ready, entered) = channel();
        assert!(slot.arm(1, now, || {}, move |lane| {
            ready.send(lane.clone()).unwrap();
            blocked.recv().unwrap();
        }));
        let lane = entered.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(slot.observe(1, now + STARTUP), (0, Status::Unavailable));
        assert!(lane.canceled());
        assert!(!slot.arm(2, now, || panic!("quarantined"), |_| panic!("second worker")));
        assert!(!lane.publish(1, Status::Playing, now));
        release.send(()).unwrap();
    }
    #[test]
    fn stale_result_and_overflow_cannot_renew_authority() {
        let now = Instant::now();
        let lane = Lane::new(now + STARTUP);
        assert!(lane.publish(1, Status::Playing, now));
        assert_eq!(lane.version(), 2);
        assert_eq!(lane.invalidate(), 3);
        assert!(!lane.publish(1, Status::Playing, now));
        assert!(lane.publish(3, Status::NotPlaying, now));
        lane.word.store(MAX_VERSION << 2, Ordering::Release);
        assert_eq!(lane.invalidate(), 0);
        assert!(!lane.publish(MAX_VERSION, Status::Playing, now));
    }
    #[test]
    fn retire_locally_before_late_worker_or_callback() {
        let mut slot = Slot::default();
        let now = Instant::now();
        let (release, blocked) = channel();
        let (ready, entered) = channel();
        let (wake, woke) = channel();
        assert!(slot.arm(1, now, move || { wake.send(()).unwrap(); }, move |lane| {
            ready.send(lane).unwrap();
            blocked.recv().unwrap();
        }));
        let lane = entered.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(lane.publish(1, Status::Playing, now));
        assert!(slot.current(1, now, 2));
        assert!(!slot.current(2, now, 2));
        slot.disarm();
        assert!(woke.try_recv().is_ok());
        assert!(!slot.current(1, now, 2));
        slot.disarm();
        assert!(woke.try_recv().is_err());
        assert_eq!(lane.invalidate(), 0);
        release.send(()).unwrap();
    }
    #[test]
    fn terminal_failure_revokes_before_stalled_cleanup_retires() {
        let mut slot = Slot::default();
        let now = Instant::now();
        let (terminate, request) = channel();
        let (retire, cleanup) = channel();
        let (ready, entered) = channel();
        let (revoked, confirmed) = channel();
        assert!(slot.arm(1, now, || {}, move |lane| {
            assert!(lane.publish(1, Status::Playing, now));
            ready.send(()).unwrap();
            request.recv().unwrap();
            lane.revoke(); // Native wait failed; cleanup has not begun retiring.
            revoked.send(()).unwrap();
            cleanup.recv().unwrap();
        }));
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(slot.current(1, now, 2));
        terminate.send(()).unwrap();
        confirmed.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!slot.current(1, now, 2));
        assert!(!slot.arm(2, now, || {}, |_| panic!("cleanup is still quarantined")));
        retire.send(()).unwrap();
    }

    #[test]
    fn armed_scope_waits_for_retirement_but_does_not_retry_real_failure() {
        let mut admission = ArmOnce::default();
        let mut actual_starts = 0;
        for _ in 0..3 {
            admission.step(|| ArmResult::PendingRetirement); // Existing cadence; no provider start.
        }
        admission.step(|| { actual_starts += 1; ArmResult::Started });
        admission.step(|| panic!("second start in accepted scope"));
        assert_eq!(actual_starts, 1);
        admission.reset();
        admission.step(|| ArmResult::Unavailable);
        admission.step(|| panic!("authoritative startup failure is not retried"));
    }
}
