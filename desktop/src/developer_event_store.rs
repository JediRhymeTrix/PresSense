//! Memory-only event history and cursor for the authenticated desktop owner.
//! No caller can enable it by reading a cursor. There is no implicit replay on
//! connection and no webhook dispatch in this module.
use crate::developer_event_wire::{Event, EventName, EventPayload, EventSurface, InboxGate, Scope};
use serde_json::{json, Value};
use std::{collections::VecDeque, num::NonZeroU64};

const HISTORY_LIMIT: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cursor { pub epoch: u64, pub after: u64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Denial { Disabled, LocalReadNotEnabled, Retired, Malformed }

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReaderAccess {
    pub cli: bool,
    pub mcp: bool,
    pub developer_stream: bool,
}
impl ReaderAccess {
    fn any(self) -> bool {
        self.cli || self.mcp || self.developer_stream
    }
}

#[derive(Default)]
pub struct OwnerEvents {
    last_epoch: u64,
    enabled: Option<Box<Enabled>>,
}

struct Enabled {
    epoch: NonZeroU64,
    gate: InboxGate,
    readers: ReaderAccess,
    last_sequence: u64,
    native_dropped: u64,
    wire_missing: u64,
    history_evicted: u64,
    history: VecDeque<Event>,
}

impl OwnerEvents {
    // This method is for a trusted owner apply/restart only, never a reader
    // request, scope proposal, preview or a message read from a helper pipe.
    pub fn enable(&mut self, epoch: NonZeroU64, readers: ReaderAccess) -> bool {
        if epoch.get() <= self.last_epoch { return false; }
        self.last_epoch = epoch.get();
        let mut gate = InboxGate::default();
        gate.expect(Some(epoch.get()));
        self.enabled = Some(Box::new(Enabled { epoch, gate, readers,
            last_sequence: 0, native_dropped: 0, wire_missing: 0, history_evicted: 0,
            history: if readers.any() { VecDeque::with_capacity(HISTORY_LIMIT) } else { VecDeque::new() },
        }));
        true
    }

    pub fn disable(&mut self) { self.enabled = None; }

    // Call once per independently verified producer row. Return the newly
    // accepted event for a separate bounded sender; do not send from history.
    pub fn ingest_pipe(&mut self, bytes: &[u8]) -> Option<Event> {
        if self.enabled.is_none() { return None; }
        self.ingest(crate::developer_event_wire::line_from_pipe(bytes)?)
    }
    pub fn ingest(&mut self, line: &str) -> Option<Event> {
        let active = self.enabled.as_deref_mut()?;
        let event = active.gate.accept(line)?;
        active.native_dropped = event.dropped;
        active.wire_missing = active.wire_missing.saturating_add(event.sequence - active.last_sequence - 1);
        active.last_sequence = event.sequence;
        if active.readers.any() {
            if active.history.len() == HISTORY_LIMIT {
                active.history.pop_front();
                active.history_evicted = active.history_evicted.saturating_add(1);
            }
            active.history.push_back(event);
        }
        Some(event)
    }

    fn readable(&self, surface: EventSurface) -> Result<&Enabled, Denial> {
        let current = self.enabled.as_deref().ok_or(Denial::Disabled)?;
        let opted_in = match surface {
            EventSurface::CliRead => current.readers.cli,
            EventSurface::McpRead => current.readers.mcp,
            EventSurface::Developer => current.readers.developer_stream,
            _ => return Err(Denial::Malformed),
        };
        if !opted_in { return Err(Denial::LocalReadNotEnabled); }
        Ok(current)
    }

    /// New local subscribers start after the current watermark. Status and
    /// historical batches never masquerade as webhook-worthy new transitions.
    pub fn open_cursor(&self, surface: EventSurface) -> Result<Cursor, Denial> {
        let active = self.readable(surface)?;
        Ok(Cursor { epoch: active.epoch.get(), after: active.last_sequence })
    }

    pub fn read(&self, surface: EventSurface, cursor: Cursor, limit: usize) -> Result<Value, Denial> {
        let active = self.readable(surface)?;
        if cursor.epoch != active.epoch.get() { return Err(Denial::Retired); }
        if cursor.after > active.last_sequence || !(1..=HISTORY_LIMIT).contains(&limit) { return Err(Denial::Malformed); }
        let mut after = cursor.after;
        let mut records = Vec::with_capacity(limit);
        for event in active.history.iter().filter(|e| e.sequence > cursor.after) {
            after = event.sequence;
            let id = event_name(*event);
            if id.declared(surface) { records.push(payload(*event)); }
            if records.len() == limit { break; }
        }
        Ok(json!({"schema":1,"cursor":{"epoch":cursor.epoch.to_string(),"after":after.to_string()},
            "observed_loss":{"native_dropped":active.native_dropped.to_string(),"wire_missing":active.wire_missing.to_string(),
                "history_evicted":active.history_evicted.to_string()},"events":records}))
    }
}

pub(crate) fn event_name(event: Event) -> EventName {
    match event.payload {
        EventPayload::Away => EventName::PresenceAway,
        EventPayload::Return => EventName::PresenceReturn,
        EventPayload::Display { .. } => EventName::DisplayWillRun,
    }
}

// A closed scalar public projection shared with the pending webhook worker.
// No endpoint URL, target ID, process, user profile, path, sample or image can
// reach a serialized event. Sequence/time/epoch strings avoid 53-bit JSON loss.
pub fn payload(event: Event) -> Value {
    let action = match event.payload {
        EventPayload::Display { action, trigger, scope } => json!({"operation": action.wire(),
            "trigger": trigger.wire(),
            "scope": match scope { Scope::Session => "session", Scope::SelectedOutputs => "selected", Scope::Output => "output" },
        }),
        _ => Value::Null,
    };
    let mut data = json!({"schema":1,"event":event_name(event).wire(),"stream_epoch":event.stream_epoch.to_string(),
        "sequence":event.sequence.to_string(),"monotonic_ms":event.monotonic_ms.to_string()});
    if !action.is_null() { data["display_action"] = action; }
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    fn epoch(n: u64) -> NonZeroU64 { NonZeroU64::new(n).unwrap() }
    fn row(e: u64, i: u64, drop: u64) -> String { format!("PSE1 {e} {i} 0 {drop} presence.away.confirmed") }
    const SURFACE: EventSurface = EventSurface::CliRead;
    fn cli_only() -> ReaderAccess { ReaderAccess { cli: true, ..ReaderAccess::default() } }

    #[test]
    fn local_reader_never_enables_records_or_replays_when_opening() {
        let mut owner = OwnerEvents::default();
        assert!(owner.ingest_pipe(b"PSE1 1 1 0 0 presence.away.confirmed\r\n").is_none());
        assert_eq!(owner.open_cursor(SURFACE), Err(Denial::Disabled));
        assert!(owner.enable(epoch(1), ReaderAccess::default()));
        assert!(owner.ingest(&row(1, 1, 0)).is_some());
        assert_eq!(owner.open_cursor(SURFACE), Err(Denial::LocalReadNotEnabled));
        assert!(owner.enabled.as_ref().unwrap().history.capacity() == 0);
        assert!(owner.enable(epoch(2), cli_only()));
        assert!(owner.ingest_pipe(b"PSE1 2 1 0 0 presence.away.confirmed\r\n").is_some());
        let cursor = owner.open_cursor(SURFACE).unwrap();
        assert_eq!(cursor, Cursor { epoch: 2, after: 1 });
        assert_eq!(owner.read(SURFACE, cursor, 4).unwrap()["events"], json!([]));
        owner.ingest(&row(2, 2, 0)).unwrap();
        assert_eq!(owner.read(SURFACE, cursor, 4).unwrap()["events"][0]["sequence"], "2");
        assert!(owner.open_cursor(EventSurface::Webhook).is_err());
        assert_eq!(owner.open_cursor(EventSurface::McpRead), Err(Denial::LocalReadNotEnabled));
        assert_eq!(owner.open_cursor(EventSurface::Developer), Err(Denial::LocalReadNotEnabled));
    }

    #[test]
    fn bounded_history_and_loss_are_explicit_and_read_does_not_mutate() {
        let mut owner = OwnerEvents::default();
        assert!(owner.enable(epoch(8), cli_only()));
        let cursor = owner.open_cursor(SURFACE).unwrap();
        for i in 1..=35 { assert!(owner.ingest(&row(8, i, 6)).is_some()); }
        assert!(owner.ingest(&row(8, 37, 6)).is_some());
        let page = owner.read(SURFACE, cursor, 3).unwrap();
        assert_eq!(page, owner.read(SURFACE, cursor, 3).unwrap());
        assert_eq!(page["observed_loss"], json!({"native_dropped":"6","wire_missing":"1","history_evicted":"4"}));
        assert_eq!(page["events"][0]["sequence"], "5");
        assert_eq!(page["cursor"]["after"], "7");
        assert!(owner.read(SURFACE, cursor, HISTORY_LIMIT + 1).is_err());
        owner.disable();
        assert!(!owner.enable(epoch(8), cli_only()));
        assert!(owner.enable(epoch(9), cli_only()));
        assert_eq!(owner.read(SURFACE, cursor, 3), Err(Denial::Retired));
    }

    #[test]
    fn display_payload_reports_an_attempt_without_identifiers_or_outcome() {
        let mut owner = OwnerEvents::default();
        owner.enable(epoch(4), cli_only());
        let event = owner.ingest("PSE1 4 1 5 0 display.action.will_run sleep away session").unwrap();
        assert_eq!(payload(event), json!({"schema":1,"event":"display.action.will_run","stream_epoch":"4",
            "sequence":"1","monotonic_ms":"5","display_action":{"operation":"sleep","trigger":"away","scope":"session"}}));
    }
}
