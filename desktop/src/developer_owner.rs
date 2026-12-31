//! One resident lifecycle combining read-only history, epoch filtering and
//! optional delivery for newly witnessed events. No helper or persistence here;
//! those must be attached by the real owner with independently verified scope.
use crate::{
    developer_event_store::{Cursor, Denial, OwnerEvents},
    developer_event_wire::EventSurface,
    developer_settings::{Availability, Plan},
    developer_webhooks::{Admission, Stats, Transport, Webhooks, MAX_AGE},
};
use std::{num::NonZeroU64, time::{Duration, Instant}};

/// Host-issued binding from the verified live source and committed profile
/// revision. These numbers must never come from a producer row, preview or IPC
/// read. This adapter checks equality, not authenticity of their issuer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LiveScope {
    pub stream_epoch: NonZeroU64,
    pub source_generation: NonZeroU64,
    pub committed_revision: NonZeroU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Activation { Active(Availability), Inert(Availability), Retiring, Stale, Unavailable }

/// Trusted same-clock observation supplied by an independently verified live
/// helper path (e.g. Windows GetTickCount64 in both processes). Not read from
/// event bytes. Unsupported timebases must not activate remote routing.
#[derive(Clone, Copy)]
pub struct OriginClock {
    pub native_now_ms: u64,
    pub at: Instant,
}

#[derive(Default)]
pub struct DeveloperOwner {
    active: Option<LiveScope>,
    last: u64,
    events: OwnerEvents,
    latest_native_ms: Option<u64>,
    hooks: Webhooks,
}

impl DeveloperOwner {
    /// Call during actual owner commit/reconciliation, not from render or
    /// either read method. None is source unavailable. An older request never
    /// revokes the current lease or grants it a second activation.
    pub fn activate<T: Transport>(
        &mut self,
        scope: Option<LiveScope>,
        plan: Plan,
        make_transport: impl FnOnce() -> T + Send + 'static,
    ) -> Activation {
        self.activate_scoped(scope, plan, make_transport, None)
    }

    pub(crate) fn activate_scoped<T: Transport>(
        &mut self, scope: Option<LiveScope>, plan: Plan,
        make_transport: impl FnOnce() -> T + Send + 'static,
        session_current: Option<fn() -> bool>,
    ) -> Activation {
        let availability = plan.availability(scope.is_some());
        let Some(scope) = scope else {
            self.retire();
            return Activation::Inert(availability);
        };
        let epoch = scope.stream_epoch.get();
        if epoch <= self.last { return Activation::Stale; }
        self.last = epoch; // consume every attempt, including worker retirement or refusal
        self.retire();
        if !matches!(availability, Availability::Ready | Availability::SourceReadyWebhookUnavailable) {
            return Activation::Inert(availability);
        }
        if !plan.hooks.is_empty() {
            match self.hooks.start_with_fence(scope.stream_epoch, plan.hooks, make_transport, session_current) {
                Ok(true) => (),
                Ok(false) => return Activation::Retiring,
                Err(_) => return Activation::Unavailable,
            }
        }
        if !self.events.enable(scope.stream_epoch, plan.readers) {
            self.hooks.stop();
            return Activation::Unavailable;
        }
        self.active = Some(scope);
        Activation::Active(availability)
    }

    pub fn retire(&mut self) {
        self.active = None;
        self.latest_native_ms = None;
        self.events.disable();
        self.hooks.stop();
        self.hooks.reap();
    }

    pub(crate) fn retire_if_current(&mut self, scope: LiveScope) {
        if self.active == Some(scope) { self.retire(); }
    }

    // Single trusted pipe receiver only. The host provides its authenticated
    // binding separately from untrusted bytes; an old worker can't make a new
    // scope by changing a printed epoch. No history read triggers this path.
    pub fn receive(&mut self, scope: LiveScope, bytes: &[u8], clock: OriginClock) -> Option<Admission> {
        if self.active != Some(scope) { return None; }
        if crate::developer_event_wire::retired_scope(bytes) == Some(scope.stream_epoch.get()) {
            self.retire();
            return None;
        }
        let record = self.events.ingest_pipe(bytes)?;
        // The local cursor can retain a record for diagnostics. Only a fresh,
        // nonfuture and ordered origin timestamp may reach the sender.
        let Some(age_ms) = clock.native_now_ms.checked_sub(record.monotonic_ms) else {
            return Some(Admission::Stale);
        };
        if self.latest_native_ms.is_some_and(|seen| record.monotonic_ms < seen) {
            return Some(Admission::Stale);
        }
        self.latest_native_ms = Some(record.monotonic_ms);
        let age = Duration::from_millis(age_ms);
        if age >= MAX_AGE { return Some(Admission::Stale); }
        let Some(occurred) = clock.at.checked_sub(age) else { return Some(Admission::Stale); };
        Some(self.hooks.submit(record, occurred))
    }

    pub(crate) fn publish_hdr(&mut self, scope: LiveScope,
        payload: crate::developer_event_wire::EventPayload, clock: OriginClock,
    ) -> Option<Admission> {
        if self.active != Some(scope) { return None; }
        let record = self.events.local_hdr(scope.stream_epoch, clock.native_now_ms, payload)?;
        Some(self.hooks.submit(record, clock.at))
    }

    pub fn open_cursor(&self, surface: EventSurface) -> Result<Cursor, Denial> {
        self.events.open_cursor(surface)
    }

    pub fn read(
        &self, surface: EventSurface, cursor: Cursor, limit: usize,
    ) -> Result<serde_json::Value, Denial> {
        self.events.read(surface, cursor, limit)
    }

    pub(crate) fn observing(&self) -> bool { self.active.is_some() }

    pub(crate) fn ready_for_replacement(&mut self) -> bool {
        self.active.is_none() && self.hooks.ready_for_replacement()
    }

    #[cfg(all(windows, feature = "developer-webhooks-transport"))]
    pub(crate) fn losses(&self) -> Option<(u64, u64, u64)> { self.events.losses() }

    #[cfg(all(windows, feature = "developer-webhooks-transport"))]
    pub(crate) fn delivery_stats(&self) -> Option<Stats> { self.hooks.delivery_stats() }

    pub fn stats(&self) -> Stats { self.hooks.stats() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{developer_endpoint::Endpoint, developer_settings::Settings, developer_webhooks::{Cancellation, Failure}};
    struct NoTransport;
    impl Transport for NoTransport {
        fn post(&mut self, _: &Endpoint, _: &[u8], _: Instant, _: &Cancellation) -> Result<(), Failure> {
            panic!("no webhook egress in a local reader fixture")
        }
    }
    fn never() -> NoTransport { panic!("transport created with no endpoint") }
    fn id(n: u64) -> NonZeroU64 { NonZeroU64::new(n).unwrap() }
    fn now() -> OriginClock { OriginClock { native_now_ms: 10, at: Instant::now() } }
    fn scope(e: u64, source: u64, rev: u64) -> LiveScope {
        LiveScope { stream_epoch: id(e), source_generation: id(source), committed_revision: id(rev) }
    }
    fn plan() -> Plan {
        Settings::parse(br#"{"schema":1,"enabled":true,"readers":{"cli":true,"mcp":false,"developer_stream":false},"webhooks":[]}"#)
            .unwrap().plan(false).unwrap()
    }
    const CLI: EventSurface = EventSurface::CliRead;
    fn event(epoch: u64, sequence: u64) -> Vec<u8> {
        format!("PSE1 {epoch} {sequence} 5 0 presence.away.confirmed\n").into_bytes()
    }

    #[test]
    fn unverified_or_retired_source_cannot_use_a_valid_printed_epoch() {
        let mut owner = DeveloperOwner::default();
        let prior = scope(1, 1, 1);
        let fresh = scope(2, 9, 1);
        let now = now();
        assert_eq!(owner.activate(None, plan(), never), Activation::Inert(Availability::SourceUnavailable));
        assert_eq!(owner.receive(prior, &event(1,1), now), None);
        assert_eq!(owner.activate(prior.into(), plan(), never), Activation::Active(Availability::Ready));
        let old_cursor = owner.open_cursor(CLI).unwrap();
        assert_eq!(owner.activate(fresh.into(), plan(), never), Activation::Active(Availability::Ready));
        let cursor = owner.open_cursor(CLI).unwrap();
        assert_eq!(owner.receive(prior, &event(2,1), now), None);
        assert_eq!(owner.receive(scope(2,9,2), &event(2,1), now), None);
        assert_eq!(owner.receive(fresh, &event(2,1), now), Some(Admission::Disabled));
        assert_eq!(owner.activate(prior.into(), plan(), never), Activation::Stale);
        assert_eq!(owner.read(CLI, old_cursor, 2), Err(Denial::Retired));
        let page = owner.read(CLI, cursor, 2).unwrap();
        assert_eq!(page["events"][0]["event"], "presence.away.confirmed");
        assert_eq!(owner.stats(), Stats::default());
        assert_eq!(owner.open_cursor(EventSurface::McpRead), Err(Denial::LocalReadNotEnabled));
        assert_eq!(owner.receive(fresh, b"PSE0 1 retired
", now), None);
        assert!(owner.open_cursor(CLI).is_ok());
        assert_eq!(owner.receive(fresh, b"PSE0 2 retired
", now), None);
        assert_eq!(owner.receive(fresh, &event(2,2), now), None);
        assert_eq!(owner.open_cursor(CLI), Err(Denial::Disabled));
    }

    #[test]
    fn failed_handoff_requires_a_newer_owner_epoch_not_an_implicit_retry() {
        use std::sync::mpsc::{channel, Receiver, Sender};
        use std::time::Duration;
        struct Block { started: Sender<()>, finish: Receiver<()> }
        impl Transport for Block {
            fn post(&mut self, _: &Endpoint, _: &[u8], _: Instant, _: &Cancellation) -> Result<(), Failure> {
                self.started.send(()).unwrap();
                let _ = self.finish.recv_timeout(Duration::from_secs(2));
                Ok(())
            }
        }
        fn hook_plan() -> Plan {
            Settings::parse(br#"{"schema":1,"enabled":true,"readers":{"cli":false,"mcp":false,"developer_stream":false},"webhooks":[{"event":"presence.away.confirmed","url":"https://example.net/hook","allow_same_host":false}]}"#)
                .unwrap().plan(true).unwrap()
        }

        let mut owner = DeveloperOwner::default();
        let (started, observed_start) = channel();
        let (release, finish) = channel();
        let first = scope(1,1,1);
        assert_eq!(owner.activate(first.into(), hook_plan(), move || Block { started, finish }),
                   Activation::Active(Availability::Ready));
        assert_eq!(owner.receive(first, &event(1,1), now()), Some(Admission::Queued));
        observed_start.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(owner.activate(scope(3,1,2).into(), hook_plan(), never), Activation::Retiring);
        assert_eq!(owner.activate(scope(2,1,2).into(), hook_plan(), never), Activation::Stale);
        assert_eq!(owner.activate(scope(3,1,2).into(), hook_plan(), never), Activation::Stale);
        assert_eq!(owner.receive(first, &event(1,2), now()), None);
        release.send(()).unwrap();
    }

    #[test]
    fn original_native_age_never_refreshes_webhook_ttl_or_poisons_fresh_order() {
        use std::sync::mpsc::{channel, Sender};
        struct Receipt(Sender<Vec<u8>>);
        impl Transport for Receipt {
            fn post(&mut self, _: &Endpoint, body: &[u8], _: Instant, _: &Cancellation) -> Result<(), Failure> {
                self.0.send(body.to_vec()).unwrap();
                Ok(())
            }
        }
        let plan = Settings::parse(br#"{"schema":1,"enabled":true,"readers":{"cli":true,"mcp":false,"developer_stream":false},"webhooks":[{"event":"presence.away.confirmed","url":"https://example.net/hook","allow_same_host":false}]}"#)
            .unwrap().plan(true).unwrap();
        let (observations, sent) = channel();
        let mut owner=DeveloperOwner::default();
        let current=scope(1,1,1);
        let clock=OriginClock {native_now_ms:10_000, at:Instant::now()};
        let row=|seq,time| format!("PSE1 1 {seq} {time} 0 presence.away.confirmed\n");
        assert!(matches!(owner.activate(current.into(),plan,move||Receipt(observations)),Activation::Active(_)));
        let cursor=owner.open_cursor(CLI).unwrap();
        assert_eq!(owner.receive(current,row(1,5_000).as_bytes(),clock),Some(Admission::Stale));
        assert_eq!(owner.receive(current,row(2,10_001).as_bytes(),clock),Some(Admission::Stale));
        assert_eq!(owner.receive(current,row(3,9_000).as_bytes(),clock),Some(Admission::Queued));
        assert_eq!(owner.receive(current,row(4,8_999).as_bytes(),clock),Some(Admission::Stale));
        assert_eq!(owner.read(CLI,cursor,8).unwrap()["events"].as_array().unwrap().len(),4);
        let one: serde_json::Value=serde_json::from_slice(&sent.recv_timeout(Duration::from_secs(1)).unwrap()).unwrap();
        assert_eq!(one["sequence"],"3");
        assert!(sent.recv_timeout(Duration::from_millis(30)).is_err());
    }

    #[test]
    fn disabled_plan_does_not_keep_writable_or_readable_state() {
        let mut owner = DeveloperOwner::default();
        let prior = scope(1,1,1);
        assert!(matches!(owner.activate(prior.into(), plan(), never), Activation::Active(_)));
        let fresh = scope(2,1,2);
        assert_eq!(owner.activate(fresh.into(), Settings::default().plan(true).unwrap(), never), Activation::Inert(Availability::Off));
        assert_eq!(owner.receive(prior, &event(1,1), now()), None);
        assert_eq!(owner.activate(prior.into(), plan(), never), Activation::Stale);
        assert_eq!(owner.open_cursor(CLI), Err(Denial::Disabled));
    }
}
