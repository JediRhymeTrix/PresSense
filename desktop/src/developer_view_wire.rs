//! The paired Settings renderer may stage one concrete Developer intent.
//! Never put this wire in generic debug/proposals. A saved destination never
//! crosses back; Projection is entirely scalar and safe for snapshots.
use crate::{
    developer_event_store::ReaderAccess,
    developer_event_wire::EventName,
    developer_settings::{Availability, LocalReader, Snapshot, UiEdit},
};
use std::io::{self, Read, Write};

pub(crate) const TAG: u8 = b'V';
const VERSION: u8 = 1;
const HEADER: usize = 43; // tag, version, five u64, kind
const MAX_ENDPOINT_BYTES: usize = 1024;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Scope {
    pub generation: u64,
    pub focus: u64,
    pub pane: u64,
}

pub(crate) enum Operation {
    Open,
    Edit(UiEdit),
    Review,
    Confirm(u64),
    Discard,
}

pub(crate) struct Request {
    pub scope: Scope,
    pub id: u64,
    pub revision: u64,
    pub operation: Operation,
}

fn bad() -> io::Error { io::ErrorKind::InvalidData.into() }
fn boolean(byte: u8) -> io::Result<bool> {
    match byte { 0 => Ok(false), 1 => Ok(true), _ => Err(bad()) }
}
fn byte(input: &mut impl Read) -> io::Result<u8> {
    let mut data = [0];
    input.read_exact(&mut data)?;
    Ok(data[0])
}
fn event(raw: u8) -> io::Result<EventName> {
    EventName::ALL.get(usize::from(raw)).copied().ok_or_else(bad)
}
fn id_event(value: EventName) -> io::Result<u8> {
    EventName::ALL.iter().position(|event| *event == value)
        .and_then(|id| u8::try_from(id).ok()).ok_or_else(bad)
}
fn reader(raw: u8) -> io::Result<LocalReader> {
    match raw { 0 => Ok(LocalReader::Cli), 1 => Ok(LocalReader::Mcp), 2 => Ok(LocalReader::DeveloperStream), _ => Err(bad()) }
}

impl Request {
    pub(crate) fn read(mut input: impl Read) -> io::Result<Self> {
        let mut header = [0; HEADER];
        input.read_exact(&mut header)?;
        if header[..2] != [TAG, VERSION] { return Err(bad()); }
        let word = |i: usize| u64::from_le_bytes(header[i..i + 8].try_into().expect("fixed typed frame"));
        let scope = Scope { generation: word(2), focus: word(10), pane: word(18) };
        let id = word(26);
        let revision = word(34);
        if scope.generation == 0 || scope.focus == 0 || scope.pane == 0 || id == 0 { return Err(bad()); }
        let operation = match header[42] {
            0 if revision == 0 => Operation::Open,
            0 => return Err(bad()),
            1 => Operation::Edit(UiEdit::AllowEvents(boolean(byte(&mut input)?)?)),
            2 => Operation::Edit(UiEdit::SetLocalReader { reader: reader(byte(&mut input)?)?, enabled: boolean(byte(&mut input)?)? }),
            3 => {
                let event = event(byte(&mut input)?)?;
                let allow_same_host = boolean(byte(&mut input)?)?;
                let mut size = [0u8; 2];
                input.read_exact(&mut size)?;
                let size = usize::from(u16::from_le_bytes(size));
                if size == 0 || size > MAX_ENDPOINT_BYTES { return Err(bad()); }
                let mut endpoint = vec![0; size];
                input.read_exact(&mut endpoint)?;
                let exact_endpoint = String::from_utf8(endpoint).map_err(|_| bad())?;
                Operation::Edit(UiEdit::ReplaceWebhook { event, exact_endpoint, allow_same_host })
            }
            4 => Operation::Edit(UiEdit::RemoveWebhook(event(byte(&mut input)?)?)),
            5 => Operation::Review,
            6 => {
                let mut ticket = [0u8; 8];
                input.read_exact(&mut ticket)?;
                let ticket = u64::from_le_bytes(ticket);
                if ticket == 0 { return Err(bad()); }
                Operation::Confirm(ticket)
            }
            7 => Operation::Discard,
            _ => return Err(bad()),
        };
        if !matches!(operation, Operation::Open) && revision == 0 { return Err(bad()); }
        Ok(Self { scope, id, revision, operation })
    }

    pub(crate) fn write(&self, mut output: impl Write) -> io::Result<()> {
        let mut frame = Vec::with_capacity(HEADER + 12);
        frame.extend_from_slice(&[TAG, VERSION]);
        for value in [self.scope.generation, self.scope.focus, self.scope.pane, self.id] {
            if value == 0 { return Err(bad()); }
            frame.extend_from_slice(&value.to_le_bytes());
        }
        if matches!(self.operation, Operation::Open) != (self.revision == 0) { return Err(bad()); }
        frame.extend_from_slice(&self.revision.to_le_bytes());
        match &self.operation {
            Operation::Open => frame.push(0),
            Operation::Edit(UiEdit::AllowEvents(value)) => frame.extend_from_slice(&[1, u8::from(*value)]),
            Operation::Edit(UiEdit::SetLocalReader { reader, enabled }) => frame.extend_from_slice(&[
                2, match reader { LocalReader::Cli => 0, LocalReader::Mcp => 1, LocalReader::DeveloperStream => 2 }, u8::from(*enabled)]),
            Operation::Edit(UiEdit::ReplaceWebhook { event, exact_endpoint, allow_same_host }) => {
                let bytes = exact_endpoint.as_bytes();
                if bytes.is_empty() || bytes.len() > MAX_ENDPOINT_BYTES { return Err(bad()); }
                frame.extend_from_slice(&[3, id_event(*event)?, u8::from(*allow_same_host)]);
                frame.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
                output.write_all(&frame)?;
                // Do not duplicate a newly entered token in the frame/header.
                return output.write_all(bytes);
            }
            Operation::Edit(UiEdit::RemoveWebhook(event)) => frame.extend_from_slice(&[4, id_event(*event)?]),
            Operation::Review => frame.push(5),
            Operation::Confirm(ticket) => {
                if *ticket == 0 { return Err(bad()); }
                frame.push(6);
                frame.extend_from_slice(&ticket.to_le_bytes());
            }
            Operation::Discard => frame.push(7),
        }
        output.write_all(&frame)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) enum Feedback {
    #[default]
    Closed,
    Checking,
    Editing,
    Review,
    Saving,
    Saved,
    Unavailable,
    Conflict,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Projection {
    pub revision: u64,
    pub request: u64,
    pub pane: u64,
    pub enabled: bool,
    pub configured: u8,
    pub readers: u8,
    pub live: bool,
    pub changed: bool,
    pub review: Option<u64>,
    pub feedback: Feedback,
}

impl Projection {
    pub(crate) fn update(&mut self, view: &Snapshot) {
        self.revision = view.revision;
        self.enabled = view.enabled;
        self.readers = u8::from(view.local.cli) | (u8::from(view.local.mcp) << 1) |
            (u8::from(view.local.developer_stream) << 2);
        self.configured = view.routes.iter().filter(|(_, enabled)| *enabled).fold(0, |mask, (event, _)| {
            mask | id_event(*event).ok().and_then(|id| 1u8.checked_shl(u32::from(id))).unwrap_or(0)
        });
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        let has_destinations = self.configured != 0 || self.readers != 0;
        let availability = if !self.enabled { Availability::Off }
            else if !has_destinations { Availability::NoDestination }
            else if self.live { Availability::Ready } else { Availability::SourceUnavailable };
        Snapshot {
            revision: self.revision, enabled: self.enabled,
            local: ReaderAccess {
                cli: self.readers & 1 != 0, mcp: self.readers & 2 != 0, developer_stream: self.readers & 4 != 0,
            },
            routes: EventName::ALL.iter().copied().enumerate().map(|(i, event)| {
                (event, self.configured & 1u8.checked_shl(i as u32).unwrap_or(0) != 0)
            }).collect(),
            availability, transport_supported: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn req(operation: Operation) -> Request {
        Request { scope: Scope { generation: 9, focus: 11, pane: 7 }, id: 25, revision: 3, operation }
    }

    #[test]
    fn developer_split_secret_can_only_appear_in_bounded_explicit_edit() {
        let mut bytes = Vec::new();
        req(Operation::Edit(UiEdit::ReplaceWebhook {
            event: EventName::PresenceAway, exact_endpoint: "https://example.net/fixture-secret".into(), allow_same_host: false,
        })).write(&mut bytes).unwrap();
        let request = Request::read(&bytes[..]).unwrap();
        assert!(request.scope.generation == 9 && request.scope.focus == 11 && request.scope.pane == 7);
        assert!(matches!(request.operation, Operation::Edit(UiEdit::ReplaceWebhook { event: EventName::PresenceAway, .. })));
        assert!(Request::read(&bytes[..bytes.len()-1]).is_err());
        for corrupt in [(0, 0), (1, 2), (42, 99), (43, 255), (44, 2), (46, 5)] {
            let mut hostile = bytes.clone();
            hostile[corrupt.0] = corrupt.1;
            assert!(Request::read(&hostile[..]).is_err());
        }
        assert!(req(Operation::Edit(UiEdit::ReplaceWebhook { event: EventName::PresenceAway,
            exact_endpoint: "x".repeat(MAX_ENDPOINT_BYTES + 1), allow_same_host: false,
        })).write(Vec::new()).is_err());
        assert!(req(Operation::Confirm(0)).write(Vec::new()).is_err());
        assert!(req(Operation::Open).write(Vec::new()).is_err());
    }

    #[test]
    fn developer_split_projection_has_no_endpoint_or_action_grant() {
        let v = Projection { configured: 1, readers: 2, enabled: true, ..Projection::default() };
        let j = serde_json::to_value(&v).unwrap();
        assert_eq!(j["configured"], 1);
        assert_eq!(j["readers"], 2);
        assert!(j.get("endpoint").is_none() && j.get("whitelist").is_none());
        let view = v.snapshot();
        assert_eq!(view.availability, Availability::SourceUnavailable);
        assert!(!view.local.cli && view.local.mcp);
        assert!(view.routes.contains(&(EventName::PresenceAway, true)));
    }
}
