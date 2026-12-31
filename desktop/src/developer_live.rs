//! Inherited pipe lease for exactly one trusted Live helper. Native readiness
//! is necessary, never sufficient: only the owner can issue a LiveScope and
//! replace or retire it. This module performs no source discovery or IPC.
use crate::{
    developer_event_store::{Cursor, Denial},
    developer_event_wire::{ready_scope, retired_scope, EventSurface},
    developer_owner::{Activation, DeveloperOwner, LiveScope, OriginClock},
    developer_settings::{Availability, Plan},
    developer_webhooks::{Admission, Transport},
};
use std::sync::{Arc, Mutex};

struct State {
    owner: DeveloperOwner,
    highest: u64,
    current: Option<LiveScope>,
    generation: Option<u64>,
    saving: bool,
    #[cfg(all(windows, feature = "developer-webhooks-transport"))]
    cursors: Vec<Subscription>,
    #[cfg(all(windows, feature = "developer-webhooks-transport"))]
    hdr_drops: Option<Arc<std::sync::atomic::AtomicU64>>,
}

#[cfg(all(windows, feature = "developer-webhooks-transport"))]
struct Subscription {
    token: String,
    surface: EventSurface,
    next: Cursor,
    expires: std::time::Instant,
}

#[cfg(all(windows, feature = "developer-webhooks-transport"))]
#[derive(Clone)]
pub(crate) struct HdrScope {
    scope: LiveScope,
    drops: Arc<std::sync::atomic::AtomicU64>,
}

#[derive(Clone)]
pub(crate) struct LiveEvents(Arc<Mutex<State>>);

impl Default for LiveEvents {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(State {
            owner: DeveloperOwner::default(), highest: 0, current: None,
            generation: Some(1), saving: false,
            #[cfg(all(windows, feature = "developer-webhooks-transport"))]
            cursors: Vec::new(),
            #[cfg(all(windows, feature = "developer-webhooks-transport"))]
            hdr_drops: None,
        })))
    }
}

impl LiveEvents {
    // Do not create a cursor, request configuration or look inside an endpoint.
    #[cfg(all(windows, feature = "developer-webhooks-transport"))]
    pub(crate) fn diagnostics(&self, saved_destinations: Option<usize>) -> Option<crate::diagnostics::Developer> {
        let state = self.0.try_lock().ok()?;
        let mut result = crate::diagnostics::Developer {
            source_active: state.owner.observing(), saving: state.saving, saved_destinations,
            ..Default::default()
        };
        if result.source_active {
            if let Some((native, wire, evicted)) = state.owner.losses() {
                result.native_dropped = Some(native);
                result.wire_missing = Some(wire);
                result.history_evicted = Some(evicted);
            }
            result.hdr_dropped = state.hdr_drops.as_ref().map(|v| v.load(std::sync::atomic::Ordering::Relaxed));
            if let Some(stats) = state.owner.delivery_stats() {
                result.delivered = Some(stats.delivered);
                result.failed = Some(stats.failed);
                result.expired = Some(stats.expired);
                result.queue_full = Some(stats.dropped_full);
            }
        }
        Some(result)
    }

    pub(crate) fn launch_mark(&self) -> Option<u64> {
        let state = self.0.lock().ok()?;
        if state.saving { return None; }
        state.generation
    }

    /// A single owner-wide gate exists before the first Start. Save closes
    /// the gate and retires pending and active observers synchronously.
    /// Its guard stays held until the actual worker has returned.
    pub(crate) fn begin_config_save(&self) -> Option<ConfigSave> {
        let mut state = self.0.lock().ok()?;
        if state.saving || state.generation.is_none() { return None; }
        state.saving = true;
        state.invalidate();
        Some(ConfigSave { events: self.clone(), generation: state.generation })
    }

    /// After trusted scope + pins and positive session proof, but before E.
    /// No capability/new stream allocation for an off or unsupported plan.
    pub(crate) fn prepare<T: Transport>(
        &self, mark: u64, scope: LiveScope, plan: Plan, sender: impl FnOnce() -> T + Send + 'static,
    ) -> Option<HelperLease<T>> {
        self.prepare_scoped(mark, scope, plan, sender, None)
    }

    pub(crate) fn prepare_scoped<T: Transport>(
        &self, mark: u64, scope: LiveScope, plan: Plan,
        sender: impl FnOnce() -> T + Send + 'static, session_current: Option<fn() -> bool>,
    ) -> Option<HelperLease<T>> {
        if !matches!(plan.availability(true),
            Availability::Ready | Availability::SourceReadyWebhookUnavailable) { return None; }
        let mut state = self.0.lock().ok()?;
        if state.saving || state.generation != Some(mark) || state.current.is_some()
            || scope.stream_epoch.get() <= state.highest || !state.owner.ready_for_replacement() {
            return None;
        }
        state.highest = scope.stream_epoch.get();
        state.current = Some(scope);
        #[cfg(all(windows, feature = "developer-webhooks-transport"))]
        { state.hdr_drops = Some(Arc::new(std::sync::atomic::AtomicU64::new(0))); }
        Some(HelperLease { events: self.clone(), scope, session_current, pending: Some((plan, Box::new(sender))) })
    }

    /// Called on owner stop/pause, session boundary, configuration commits and
    /// helper replacement before assigning a new authorized epoch.
    pub(crate) fn revoke(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.invalidate();
        }
    }

    #[cfg(all(windows, feature = "developer-webhooks-transport"))]
    pub(crate) fn read_local(&self, surface: EventSurface, token: Option<&str>) -> Result<serde_json::Value, Denial> {
        use std::time::{Duration, Instant};
        const MAX_CURSORS: usize = 8;
        const MAX_PAGE: usize = 8; // below the paired owner's bounded reply size
        const LIFETIME: Duration = Duration::from_secs(300);
        let mut state = self.0.lock().map_err(|_| Denial::Disabled)?;
        // Open only at the current watermark; retained rows are never replayed
        // by an arbitrary underlying epoch or raw sequence supplied by a peer.
        let start = state.owner.open_cursor(surface)?;
        let hdr_dropped = state.hdr_drops.as_ref().map_or(0, |count| count.load(std::sync::atomic::Ordering::Relaxed));
        let now = Instant::now();
        state.cursors.retain(|c| c.next.epoch == start.epoch && now < c.expires);
        if let Some(token) = token {
            let i = state.cursors.iter().position(|c| c.surface == surface && c.token == token)
                .ok_or(Denial::Retired)?;
            let next = state.cursors[i].next;
            let mut page = state.owner.read(surface, next, MAX_PAGE)?;
            // Exact local producer known to emit this decimal field.
            let after = page["cursor"]["after"].as_str()
                .and_then(|v| v.parse().ok()).ok_or(Denial::Malformed)?;
            state.cursors[i].next.after = after;
            state.cursors[i].expires = now + LIFETIME;
            page["cursor"] = serde_json::json!(token);
            page["observed_loss"]["desktop_hdr_dropped"] = serde_json::json!(hdr_dropped.to_string());
            Ok(page)
        } else {
            let mut bytes = [0; 16];
            getrandom::getrandom(&mut bytes).map_err(|_| Denial::Disabled)?;
            let token = hex::encode(bytes);
            if state.cursors.iter().any(|c| c.token == token) { return Err(Denial::Disabled); }
            if state.cursors.len() >= MAX_CURSORS {
                let oldest = state.cursors.iter().enumerate().min_by_key(|(_, c)| c.expires)
                    .map(|(i, _)| i).ok_or(Denial::Disabled)?;
                state.cursors.remove(oldest);
            }
            let mut page = state.owner.read(surface, start, MAX_PAGE)?;
            state.cursors.push(Subscription { surface, token: token.clone(), next: start, expires: now + LIFETIME });
            page["cursor"] = serde_json::json!(token);
            page["observed_loss"]["desktop_hdr_dropped"] = serde_json::json!(hdr_dropped.to_string());
            Ok(page)
        }
    }

    #[cfg(all(windows, feature = "developer-webhooks-transport"))]
    pub(crate) fn hdr_scope(&self) -> Option<HdrScope> {
        let state = self.0.try_lock().ok()?;
        if state.saving || !state.owner.observing() { return None; }
        Some(HdrScope { scope: state.current?, drops: state.hdr_drops.as_ref()?.clone() })
    }

    #[cfg(all(windows, feature = "developer-webhooks-transport"))]
    pub(crate) fn publish_hdr(&self, scope: &HdrScope, payload: crate::developer_event_wire::EventPayload) {
        if !crate::owner::active() { return; }
        let Ok(mut state) = self.0.try_lock() else {
            use std::sync::atomic::Ordering::Relaxed;
            let _ = scope.drops.fetch_update(Relaxed, Relaxed, |value| value.checked_add(1));
            return;
        };
        if !state.saving && state.current == Some(scope.scope) {
            let clock = OriginClock {
                native_now_ms: unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() },
                at: std::time::Instant::now(),
            };
            let _ = state.owner.publish_hdr(scope.scope, payload, clock);
        }
    }

    pub(crate) fn observing(&self) -> bool {
        self.0.lock().is_ok_and(|state| state.owner.observing())
    }

    pub(crate) fn open_cursor(&self, surface: EventSurface) -> Result<Cursor, Denial> {
        self.0.lock().map_err(|_| Denial::Disabled)?.owner.open_cursor(surface)
    }

    pub(crate) fn read(&self, surface: EventSurface, cursor: Cursor, limit: usize)
        -> Result<serde_json::Value, Denial>
    {
        self.0.lock().map_err(|_| Denial::Disabled)?.owner.read(surface, cursor, limit)
    }
}

impl State {
    fn invalidate(&mut self) {
        self.generation = self.generation.and_then(|old| old.checked_add(1));
        self.current = None;
        self.owner.retire();
        #[cfg(all(windows, feature = "developer-webhooks-transport"))]
        { self.cursors.clear(); self.hdr_drops = None; }
    }
}

pub(crate) struct ConfigSave {
    events: LiveEvents,
    generation: Option<u64>,
}
impl ConfigSave {
    pub(crate) fn permits(&self) -> bool {
        self.generation.is_some() && self.events.0.lock()
            .is_ok_and(|state| state.saving && state.generation == self.generation)
    }
}
impl Drop for ConfigSave {
    fn drop(&mut self) {
        if let Ok(mut state) = self.events.0.lock() { state.saving = false; }
    }
}

#[derive(Clone)]
pub(crate) struct Retirement(LiveEvents, LiveScope);

impl Retirement {
    pub(crate) fn armed(&self) -> Option<u64> {
        let state = self.0.0.lock().ok()?;
        (state.current == Some(self.1) && !state.saving).then_some(self.1.stream_epoch.get())
    }

    pub(crate) fn revoke(&self) {
        if let Ok(mut state) = self.0.0.lock() {
            if state.current != Some(self.1) { return; }
            state.current = None;
            state.owner.retire_if_current(self.1);
            #[cfg(all(windows, feature = "developer-webhooks-transport"))]
            state.cursors.clear();
        }
    }
}

type Factory<T> = Box<dyn FnOnce() -> T + Send>;
pub(crate) struct HelperLease<T: Transport> {
    events: LiveEvents,
    scope: LiveScope,
    session_current: Option<fn() -> bool>,
    pending: Option<(Plan, Factory<T>)>,
}

impl<T: Transport> HelperLease<T> {
    pub(crate) fn epoch(&self) -> u64 { self.scope.stream_epoch.get() }
    pub(crate) fn retirement(&self) -> Retirement { Retirement(self.events.clone(), self.scope) }

    pub(crate) fn receive(&mut self, bytes: &[u8], clock: OriginClock) -> Option<Admission> {
        let mut state = self.events.0.lock().ok()?;
        if state.current != Some(self.scope) { self.pending = None; return None; }
        let epoch = self.scope.stream_epoch.get();
        if retired_scope(bytes) == Some(epoch) {
            state.current = None;
            state.owner.retire_if_current(self.scope);
            #[cfg(all(windows, feature = "developer-webhooks-transport"))]
            state.cursors.clear();
            self.pending = None;
            return None;
        }
        if ready_scope(bytes) == Some(epoch) {
            if let Some((plan, sender)) = self.pending.take() {
                if !matches!(state.owner.activate_scoped(Some(self.scope), plan, sender, self.session_current), Activation::Active(_)) {
                    state.current = None;
                }
            }
            return None;
        }
        if self.pending.is_some() { return None; }
        state.owner.receive(self.scope, bytes, clock)
    }
}

impl<T: Transport> Drop for HelperLease<T> {
    fn drop(&mut self) {
        self.retirement().revoke();
    }
}

#[cfg(all(windows, feature = "developer-webhooks-transport"))]
pub(crate) fn sample_origin_clock() -> OriginClock {
    // Capture Instant first so suspension or descheduling between the two
    // samples can only shorten, not refresh, the native event's lifetime.
    let at = std::time::Instant::now();
    // SAFETY: GetTickCount64 has no pointers or surrounding OS state.
    let native_now_ms = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
    OriginClock { native_now_ms, at }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{developer_endpoint::Endpoint, developer_settings::Settings, developer_webhooks::{Cancellation, Failure}};
    use std::{num::NonZeroU64, time::Instant};
    struct NoNetwork;
    impl Transport for NoNetwork {
        fn post(&mut self, _: &Endpoint, _: &[u8], _: Instant, _: &Cancellation) -> Result<(), Failure> {
            panic!("No network in inherited-pipe lifecycle fixtures");
        }
    }
    fn never() -> NoNetwork { panic!("No sender without destinations") }
    fn scope(epoch: u64) -> LiveScope {
        LiveScope {
            stream_epoch: NonZeroU64::new(epoch).unwrap(),
            source_generation: NonZeroU64::new(1).unwrap(),
            committed_revision: NonZeroU64::new(1).unwrap(),
        }
    }
    fn plan() -> Plan {
        Settings::parse(br#"{"schema":1,"enabled":true,"readers":{"cli":true,"mcp":false,"developer_stream":false},"webhooks":[]}"#)
            .unwrap().plan(false).unwrap()
    }
    fn test_clock() -> OriginClock { OriginClock { native_now_ms: 1000, at: Instant::now() } }
    const SURFACE: EventSurface = EventSurface::CliRead;

    #[cfg(all(windows, feature = "developer-webhooks-transport"))]
    #[test]
    fn diagnostics_reports_only_existing_counters_without_a_cursor_or_transport() {
        let events = LiveEvents::default();
        {
            let state = events.0.lock().unwrap();
            assert!(events.diagnostics(None).is_none());
            assert!(state.cursors.is_empty());
        }
        let empty = events.diagnostics(None).unwrap();
        assert!(!empty.source_active && empty.saved_destinations.is_none() && empty.delivered.is_none());
        let mut lease = events.prepare(events.launch_mark().unwrap(), scope(1), plan(), never).unwrap();
        lease.receive(b"PSER1 1 ready\n", test_clock());
        lease.receive(b"PSE1 1 1 999 0 presence.away.confirmed\n", test_clock());
        let live = events.diagnostics(Some(0)).unwrap();
        assert!(live.source_active && live.delivered.is_none());
        assert_eq!(live.native_dropped, Some(0));
        assert!(!serde_json::to_string(&live).unwrap().contains("presence"));
        assert!(events.0.lock().unwrap().cursors.is_empty());
        drop(lease);
        assert!(!events.diagnostics(None).unwrap().source_active);
    }

    #[test]
    fn only_an_exact_attached_helper_can_open_the_epoch() {
        let events = LiveEvents::default();
        let mut lease = events.prepare(events.launch_mark().unwrap(), scope(1), plan(), never).unwrap();
        assert_eq!(lease.epoch(), 1);
        let row = b"PSE1 1 1 999 0 presence.away.confirmed\n";
        for wrong in [&b"PSER1 2 ready\n"[..], &b"PSER1 01 ready\n"[..], &b"PSER1 1 ready extra\n"[..]] {
            assert_eq!(lease.receive(wrong, test_clock()), None);
        }
        assert_eq!(lease.receive(row, test_clock()), None);
        assert_eq!(events.open_cursor(SURFACE), Err(Denial::Disabled));
        assert!(events.prepare(events.launch_mark().unwrap(), scope(2), plan(), never).is_none());
        assert_eq!(lease.receive(b"PSER1 1 ready\r\n", test_clock()), None);
        let cursor = events.open_cursor(SURFACE).unwrap();
        assert_eq!(lease.receive(row, test_clock()), Some(Admission::Disabled));
        assert_eq!(lease.receive(b"PSER1 1 ready\n", test_clock()), None);
        assert_eq!(lease.receive(row, test_clock()), None);
        assert_eq!(events.read(SURFACE, cursor, 2).unwrap()["events"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn stale_link_eof_and_ready_cannot_revoke_or_open_a_successor() {
        let events = LiveEvents::default();
        let mut old = events.prepare(events.launch_mark().unwrap(), scope(1), plan(), never).unwrap();
        events.revoke();
        assert_eq!(old.receive(b"PSER1 1 ready\n", test_clock()), None);
        assert_eq!(events.open_cursor(SURFACE), Err(Denial::Disabled));
        assert!(events.prepare(events.launch_mark().unwrap(), scope(1), plan(), never).is_none());
        let mut current = events.prepare(events.launch_mark().unwrap(), scope(2), plan(), never).unwrap();
        assert_eq!(current.receive(b"PSER1 2 ready\n", test_clock()), None);
        drop(old);
        assert!(events.open_cursor(SURFACE).is_ok());
        assert_eq!(current.receive(b"PSE0 2 retired\n", test_clock()), None);
        assert_eq!(current.receive(b"PSER1 2 ready\n", test_clock()), None);
        assert_eq!(events.open_cursor(SURFACE), Err(Denial::Disabled));
    }

    #[cfg(all(windows, feature = "developer-webhooks-transport"))]
    #[test]
    fn developer_local_cursor_refuses_history_replay_cross_surface_and_prior_scope() {
        const MCP: EventSurface = EventSurface::McpRead;
        let events = LiveEvents::default();
        let allowed = Settings::parse(br#"{"schema":1,"enabled":true,"readers":{"cli":true,"mcp":true,"developer_stream":false},"webhooks":[]}"#)
            .unwrap();
        let mut lease = events.prepare(events.launch_mark().unwrap(), scope(1), allowed.plan(false).unwrap(), never).unwrap();
        lease.receive(b"PSER1 1 ready\n", test_clock());
        lease.receive(b"PSE1 1 1 999 0 presence.away.confirmed\n", test_clock());
        let page = events.read_local(SURFACE, None).unwrap();
        let token = page["cursor"].as_str().unwrap();
        assert_eq!(page["events"], serde_json::json!([]));
        assert_eq!(events.read_local(MCP, Some(token)), Err(Denial::Retired));
        assert_eq!(events.read_local(SURFACE, Some("00000000000000000000000000000000")), Err(Denial::Retired));
        lease.receive(b"PSE1 1 2 1000 0 presence.return.confirmed\n", test_clock());
        let page = events.read_local(SURFACE, Some(token)).unwrap();
        assert_eq!(page["events"][0]["event"], "presence.return.confirmed");
        assert_eq!(events.read_local(SURFACE, Some(token)).unwrap()["events"], serde_json::json!([]));
        drop(lease);
        let mut fresh = events.prepare(events.launch_mark().unwrap(), scope(2), allowed.plan(false).unwrap(), never).unwrap();
        fresh.receive(b"PSER1 2 ready\n", test_clock());
        assert_eq!(events.read_local(SURFACE, Some(token)), Err(Denial::Retired));
    }

    #[test]
    fn developer_config_save_fences_first_start_during_and_after_commit() {
        let events = LiveEvents::default();
        let old_mark = events.launch_mark().unwrap();
        let mut pending = events.prepare(old_mark, scope(1), plan(), never).unwrap();
        let guard = events.begin_config_save().unwrap();
        assert!(events.launch_mark().is_none());
        assert_eq!(pending.retirement().armed(), None);
        assert_eq!(pending.receive(b"PSER1 1 ready\n", test_clock()), None);
        assert_eq!(events.open_cursor(SURFACE), Err(Denial::Disabled));
        assert!(events.prepare(old_mark, scope(2), plan(), never).is_none());
        drop(guard);
        assert!(events.prepare(old_mark, scope(2), plan(), never).is_none());
        let current = events.launch_mark().unwrap();
        let mut next = events.prepare(current, scope(3), plan(), never).unwrap();
        assert_eq!(next.retirement().armed(), Some(3));
        next.receive(b"PSER1 3 ready\n", test_clock());
        events.revoke();
        assert_eq!(next.retirement().armed(), None);
        assert_eq!(events.open_cursor(SURFACE), Err(Denial::Disabled));
        assert!(events.prepare(current, scope(4), plan(), never).is_none());
    }

    #[test]
    fn developer_probe_never_arms_a_successor_while_old_transport_is_draining() {
        use std::sync::mpsc::{self, Receiver, Sender};
        use std::time::Duration;
        struct Held(Sender<()>, Receiver<()>);
        impl Transport for Held {
            fn post(&mut self, _: &Endpoint, _: &[u8], _: Instant, _: &Cancellation) -> Result<(), Failure> {
                self.0.send(()).unwrap();
                let _ = self.1.recv_timeout(Duration::from_secs(2));
                Ok(())
            }
        }
        let plan = Settings::parse(br#"{"schema":1,"enabled":true,"readers":{"cli":false,"mcp":false,"developer_stream":false},"webhooks":[{"event":"presence.away.confirmed","url":"https://example.net/private-test","allow_same_host":false}]}"#).unwrap().plan(true).unwrap();
        let events = LiveEvents::default();
        let (seen, started) = mpsc::channel();
        let (release, held) = mpsc::channel();
        let mut old = events.prepare(events.launch_mark().unwrap(), scope(1), plan, move || Held(seen, held)).unwrap();
        old.receive(b"PSER1 1 ready\n", test_clock());
        assert_eq!(old.receive(b"PSE1 1 1 999 0 presence.away.confirmed\n", test_clock()), Some(Admission::Queued));
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        events.revoke();
        assert!(events.prepare(events.launch_mark().unwrap(), scope(2), self::plan(), never).is_none());
        release.send(()).unwrap();
    }

    #[test]
    fn off_and_eof_leave_no_scope_or_reader() {
        let events = LiveEvents::default();
        assert!(events.prepare(events.launch_mark().unwrap(), scope(1), Settings::default().plan(true).unwrap(), never).is_none());
        let lease = events.prepare(events.launch_mark().unwrap(), scope(1), plan(), never).unwrap();
        drop(lease);
        let mut later = events.prepare(events.launch_mark().unwrap(), scope(2), plan(), never).unwrap();
        later.receive(b"PSER1 2 ready\n", test_clock());
        assert!(events.open_cursor(SURFACE).is_ok());
        drop(later);
        assert_eq!(events.open_cursor(SURFACE), Err(Denial::Disabled));
    }
}
