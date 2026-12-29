//! Closed, typed reader for native Developer Event v1 records.
//! This is separate from PS2 telemetry and has no authorization side effects.
include!(concat!(env!("OUT_DIR"), "/developer_event_registry.rs"));

const MAX_WIRE_BYTES: usize = 192;
const VERSION: &str = "PSE1";

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Trigger { Away, Return, Recovery, EarlyEvidence, Manual, Policy }

impl Trigger {
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Away => "away", Self::Return => "return", Self::Recovery => "recovery",
            Self::EarlyEvidence => "early_evidence", Self::Manual => "manual", Self::Policy => "policy",
        }
    }

    fn from_wire(wire: &str) -> Option<Self> {
        [Self::Away, Self::Return, Self::Recovery, Self::EarlyEvidence, Self::Manual, Self::Policy]
            .into_iter().find(|trigger| trigger.wire() == wire)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Scope { Session, SelectedOutputs, Output }
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum EventPayload {
    Away, Return,
    Display { action: DisplayAction, trigger: Trigger, scope: Scope },
    HdrPreference { verified: bool, previous: HdrFormat, preference: HdrFormat, trigger: HdrTrigger },
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HdrFormat { Hdr10, DolbyVision }

#[derive(Debug, Clone, Copy, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HdrTrigger { Manual, AppRule, PlaybackMatch, PlaybackPending, Restore }

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Event {
    pub stream_epoch: u64,
    pub sequence: u64,
    pub monotonic_ms: u64,
    pub dropped: u64,
    pub payload: EventPayload,
}

fn decimal(s: &str) -> Option<u64> {
    if s.is_empty() || (s.len() > 1 && s.starts_with('0')) || !s.bytes().all(|b| b.is_ascii_digit()) { return None; }
    s.parse().ok()
}

// Called only with a row from the existing bounded native reader. Accept the
// single Windows text-mode CRLF and do not accept fragments/binary input.
pub fn line_from_pipe(bytes: &[u8]) -> Option<&str> {
    if !bytes.starts_with(b"PSE1 ") || bytes.len() > MAX_WIRE_BYTES + 2 { return None; }
    let row = bytes.strip_suffix(b"\n")?;
    let row = row.strip_suffix(b"\r").unwrap_or(row);
    if row.len() > MAX_WIRE_BYTES { return None; }
    std::str::from_utf8(row).ok()
}
/// A private producer can revoke its already granted scope, never open or
/// advance it. This is not a consumer event and can't enter recorded history.
pub fn retired_scope(bytes: &[u8]) -> Option<u64> {
    scope_notice(bytes, "PSE0 ", " retired")
}

pub fn ready_scope(bytes: &[u8]) -> Option<u64> {
    scope_notice(bytes, "PSER1 ", " ready")
}

fn scope_notice(bytes: &[u8], prefix: &str, suffix: &str) -> Option<u64> {
    if bytes.len() > 40 { return None; }
    let line = bytes.strip_suffix(b"\n")?;
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let epoch = std::str::from_utf8(line).ok()?.strip_prefix(prefix)?.strip_suffix(suffix)?;
    decimal(epoch).filter(|n| *n != 0)
}
pub fn parse(line: &str) -> Option<Event> {
    if line.len() > MAX_WIRE_BYTES || !line.bytes().all(|b| b == b' ' || b.is_ascii_graphic()) { return None; }
    let mut fields = line.split(' ');
    if fields.next()? != VERSION { return None; }
    let stream_epoch = decimal(fields.next()?)?;
    let sequence = decimal(fields.next()?)?;
    if stream_epoch == 0 || sequence == 0 { return None; }
    let monotonic_ms = decimal(fields.next()?)?;
    let dropped = decimal(fields.next()?)?;
    let name = EventName::from_wire(fields.next()?)?;
    if !name.declared(EventSurface::Developer) { return None; }
    let payload = match name {
        EventName::PresenceAway => EventPayload::Away,
        EventName::PresenceReturn => EventPayload::Return,
        EventName::HdrPreferenceWillChange | EventName::HdrPreferenceChanged => return None,
        EventName::DisplayWillRun => EventPayload::Display {
            action: DisplayAction::from_wire(fields.next()?)?,
            trigger: Trigger::from_wire(fields.next()?)?,
            scope: match fields.next()? { "session" => Scope::Session, "selected" => Scope::SelectedOutputs, "output" => Scope::Output, _ => return None },
        },
    };
    if fields.next().is_some() { return None; }
    Some(Event { stream_epoch, sequence, monotonic_ms, dropped, payload })
}

/// The owner chooses the epoch; receiving a record never opens/changes a stream.
/// A rejected record does not advance the accepted sequence or loss counter.
#[derive(Default)]
pub struct InboxGate {
    expected_epoch: Option<u64>,
    last_owner_epoch: u64,
    accepted_sequence: u64,
    dropped: u64,
}
impl InboxGate {
    pub fn expect(&mut self, epoch: Option<u64>) {
        if let Some(next) = epoch {
            // Only a fresh owner-issued generation can permit earlier sequence
            // numbers, including after a disable. Reconciliation is idempotent.
            if next <= self.last_owner_epoch { return; }
            self.last_owner_epoch = next;
        }
        self.expected_epoch = epoch;
        self.accepted_sequence = 0;
        self.dropped = 0;
    }
    pub fn accept(&mut self, line: &str) -> Option<Event> {
        let item = parse(line)?;
        if Some(item.stream_epoch) != self.expected_epoch || item.sequence <= self.accepted_sequence || item.dropped < self.dropped { return None; }
        self.accepted_sequence = item.sequence;
        self.dropped = item.dropped;
        Some(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_types_are_closed_and_versioned() {
        assert_eq!(EventName::ALL.len(), 5);
        for name in EventName::ALL {
            assert_eq!(EventName::from_wire(name.wire()), Some(*name));
            for surface in [EventSurface::Settings, EventSurface::CliRead, EventSurface::McpRead, EventSurface::Developer, EventSurface::Webhook] {
                assert!(name.declared(surface));
            }
        }
        for action in DisplayAction::ALL { assert_eq!(DisplayAction::from_wire(action.wire()), Some(*action)); }
        let asymmetric = 0b10101; // Settings, MCP read and Webhook only.
        assert!(EventSurface::Settings.in_mask(asymmetric));
        assert!(!EventSurface::CliRead.in_mask(asymmetric));
        assert!(EventSurface::McpRead.in_mask(asymmetric));
        assert!(!EventSurface::Developer.in_mask(asymmetric));
        assert!(EventSurface::Webhook.in_mask(asymmetric));
        assert!(EventName::from_wire("radar.raw").is_none());
        assert!(EventName::from_wire("display.action.did_run").is_none());
    }

    #[test]
    fn decoder_accepts_only_scalar_versioned_grammar() {
        let away = parse("PSE1 1 1 0 0 presence.away.confirmed").unwrap();
        assert_eq!(away.payload, EventPayload::Away);
        let pre = parse("PSE1 1 2 1 0 display.action.will_run screensaver_start away selected").unwrap();
        assert_eq!(pre.payload, EventPayload::Display { action: DisplayAction::SaverStart, trigger: Trigger::Away, scope: Scope::SelectedOutputs });
        for (kind, trigger) in [("wake", "early_evidence"), ("wake", "manual"), ("shade_restore", "policy")] {
            let event = parse(&format!("PSE1 7 4 323 0 display.action.will_run {kind} {trigger} output")).unwrap();
            let EventPayload::Display { trigger: parsed, .. } = event.payload else { panic!("exact typed action"); };
            assert_eq!(parsed.wire(), trigger);
        }
        for line in [
            "PSE2 1 1 0 0 presence.away.confirmed", "PSE1 0 1 0 0 presence.away.confirmed",
            "PSE1 1 01 0 0 presence.away.confirmed", "PSE1 1 0 0 0 presence.away.confirmed",
            "PSE1 1 +1 0 0 presence.away.confirmed", "PSE1 1 18446744073709551616 0 0 presence.away.confirmed",
            "PSE1 1 1 0 0 presence.away.confirmed image", "PSE1 1 1 0 0 display.action.will_run sleep return nowhere",
            "PSE1 1 1 0 0 display.action.will_run sleep\ta w", "PSE1 1 1 0 0 radar.raw",
            "PSE1 1 1 0 0 display.action.will_run output_path away selected",
            "PSE1 1 1 0 0 presence.away.confirmed ", "PSE1 1 1 0 0 presence.away.confirmed\r",
        ] { assert!(parse(line).is_none(), "allowed malformed wire report: {line}"); }
        assert!(parse(&"x".repeat(MAX_WIRE_BYTES + 1)).is_none());
    }

    #[test]
    fn foreign_late_and_replayed_records_never_open_a_stream() {
        let mut inbox = InboxGate::default();
        let valid = "PSE1 8 1 0 1 presence.away.confirmed";
        assert!(inbox.accept(valid).is_none());
        inbox.expect(Some(8));
        assert!(inbox.accept("PSE1 7 2 0 1 presence.return.confirmed").is_none());
        assert_eq!(inbox.accept(valid).unwrap().dropped, 1);
        inbox.expect(Some(8));
        inbox.expect(Some(7));
        inbox.expect(Some(0));
        assert!(inbox.accept(valid).is_none());
        assert!(inbox.accept("PSE1 8 2 0 0 presence.return.confirmed").is_none());
        assert!(inbox.accept("PSE1 8 2 0 1 presence.return.confirmed").is_some());
        inbox.expect(None);
        assert!(inbox.accept("PSE1 8 3 0 1 presence.return.confirmed").is_none());
        inbox.expect(Some(8));
        assert!(inbox.accept(valid).is_none());
        inbox.expect(Some(9));
        assert!(inbox.accept("PSE1 8 3 0 1 presence.return.confirmed").is_none());
        assert!(inbox.accept("PSE1 9 1 0 0 presence.away.confirmed").is_some());
    }
}


#[test]
fn private_pipe_record_is_complete_and_bounded_before_decode() {
    let plain = b"PSE1 3 1 0 0 presence.away.confirmed";
    assert!(line_from_pipe(plain).is_none());
    for ending in [b"\r\n".as_slice(), b"\n".as_slice()] {
        let mut row = plain.to_vec();
        row.extend_from_slice(ending);
        assert!(parse(line_from_pipe(&row).unwrap()).is_some());
        row[9] = 255;
        assert!(line_from_pipe(&row).is_none());
    }
    assert!(line_from_pipe(b"PS2 3 1 lost\n").is_none());
    let mut oversized = plain.to_vec();
    oversized.resize(194, b'a');
    oversized.push(b'\n');
    assert!(line_from_pipe(&oversized).is_none());
}