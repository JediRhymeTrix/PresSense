//! Fixed-shape theme intent for the private view channel. Not dispatched yet.
use std::io::{self, Read, Write};

pub(crate) const TAG: u8 = 0x54;
const VERSION: u8 = 1;
const WIRE_BYTES: usize = 35;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Theme { System = 1, Light = 2, Dark = 3, Oled = 4 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub generation: u64,
    pub focus_epoch: u64,
    pub id: u64,
    pub expected_revision: u64,
    pub theme: Theme,
}

impl Request {
    pub fn write(self, mut stream: impl Write) -> io::Result<()> {
        let mut bytes = [0; WIRE_BYTES];
        bytes[0] = TAG;
        bytes[1] = VERSION;
        for (i, value) in [self.generation, self.focus_epoch, self.id, self.expected_revision].into_iter().enumerate() {
            let offset = 2 + i * 8;
            bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes[34] = self.theme as u8;
        stream.write_all(&bytes)
    }

    pub fn read(mut stream: impl Read) -> io::Result<Self> {
        let mut bytes = [0; WIRE_BYTES];
        stream.read_exact(&mut bytes)?;
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid theme intent");
        if bytes[..2] != [TAG, VERSION] { return Err(invalid()); }
        let field = |offset| u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("fixed wire layout"));
        let theme = match bytes[34] {
            1 => Theme::System, 2 => Theme::Light, 3 => Theme::Dark, 4 => Theme::Oled,
            _ => return Err(invalid()),
        };
        let request = Self { generation: field(2), focus_epoch: field(10), id: field(18),
            expected_revision: field(26), theme };
        if request.generation == 0 || request.focus_epoch == 0 || request.id == 0 ||
            request.expected_revision == 0 { return Err(invalid()); }
        Ok(request)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Committed {
    pub theme: Theme,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    pub request: u64,
    pub scope_epoch: u64,
    pub persisted_revision: Option<u64>,
}

impl Reply {
    pub fn matches(self, pending: Request, before: Committed, current: Committed) -> bool {
        if self.request != pending.id || self.scope_epoch != pending.focus_epoch ||
            before.revision != pending.expected_revision { return false; }
        let Some(revision) = self.persisted_revision else { return true; };
        let expected = if before.theme == pending.theme { Some(before.revision) }
            else { before.revision.checked_add(1) };
        expected == Some(revision) && current.revision == revision && current.theme == pending.theme
    }
}

/// A renderer request ID never decreases across focus epochs. A late
/// revoked job must not replace a newer click's terminal reply.
pub(crate) fn remember_reply(slot: &mut Option<Reply>, reply: Reply) {
    if slot.is_none_or(|current| current.request <= reply.request) { *slot = Some(reply); }
}

#[derive(Default)]
pub(crate) struct Inbox {
    pending: Option<Request>,
    last_id: u64,
}

impl Inbox {
    /// Bound to one authenticated channel. Refusing one request never
    /// overwrites another, and input precision is separate from authority.
    pub fn queue(&mut self, request: Request, generation: u64) -> bool {
        if self.pending.is_some() || request.generation != generation || request.id <= self.last_id {
            return false;
        }
        self.last_id = request.id;
        self.pending = Some(request);
        true
    }

    pub fn take_raw(&mut self) -> Option<Request> { self.pending.take() }

    /// The owner supplies verified foreground for the same child and edge.
    /// CAS and recheck before commit still belong to the app, not this inbox.
    pub fn take(&mut self, scope: Option<(u64, u64)>) -> Option<Request> {
        self.pending.take().filter(|request| scope == Some((request.generation, request.focus_epoch)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_only_wire_rejects_bad_version_value_and_partial_request() {
        let request = Request { generation: 4, focus_epoch: 6, id: 1, expected_revision: 2, theme: Theme::Oled };
        let mut bytes = Vec::new();
        request.write(&mut bytes).unwrap();
        assert_eq!(Request::read(&bytes[..]).unwrap(), request);
        assert!(Request::read(&bytes[..WIRE_BYTES - 1]).is_err());
        bytes[34] = 5;
        assert!(Request::read(&bytes[..]).is_err());
        bytes[34] = Theme::Oled as u8;
        bytes[1] = 0;
        assert!(Request::read(&bytes[..]).is_err());
    }

    #[test]
    fn revoked_completion_in_same_owner_turn_cannot_hide_newer_busy_rejection() {
        let mut slot = None;
        let newer = Reply { request: 2, scope_epoch: 3, persisted_revision: None };
        remember_reply(&mut slot, newer); // new click returns busy first
        remember_reply(&mut slot, Reply { request: 1, scope_epoch: 1, persisted_revision: None });
        assert_eq!(slot.filter(|reply| reply.scope_epoch == 3), Some(newer));
        let wire = serde_json::to_vec(&slot.unwrap()).unwrap();
        assert_eq!(serde_json::from_slice::<Reply>(&wire).unwrap(), newer);
    }

    #[test]
    fn old_theme_replies_cannot_acknowledge_a_new_revision_or_focus_epoch() {
        let pending = Request { generation: 4, focus_epoch: 6, id: 1, expected_revision: 2, theme: Theme::Oled };
        let before = Committed { theme: Theme::Dark, revision: 2 };
        let current = Committed { theme: Theme::Oled, revision: 3 };
        let valid = Reply { request: 1, scope_epoch: 6, persisted_revision: Some(3) };
        assert!(valid.matches(pending, before, current));
        assert!(!Reply { request: 2, ..valid }.matches(pending, before, current));
        assert!(!Reply { scope_epoch: 5, ..valid }.matches(pending, before, current));
        assert!(!Reply { persisted_revision: Some(4), ..valid }.matches(pending, before, current));
        assert!(!valid.matches(pending, before, Committed { theme: Theme::Dark, ..current }));
        assert!(Reply { persisted_revision: None, ..valid }.matches(pending, before, current));
    }

    #[test]
    fn theme_inbox_never_replaces_a_write_or_transfers_old_focus() {
        let request = Request { generation: 4, focus_epoch: 6, id: 1, expected_revision: 2, theme: Theme::Oled };
        let mut inbox = Inbox::default();
        assert!(!inbox.queue(request, 5));
        assert!(inbox.queue(request, 4));
        assert!(!inbox.queue(Request { id: 2, ..request }, 4));
        assert!(inbox.take(Some((4, 7))).is_none());
        assert!(!inbox.queue(request, 4));
        let new = Request { focus_epoch: 7, id: 2, ..request };
        assert!(inbox.queue(new, 4));
        assert_eq!(inbox.take(Some((4, 7))), Some(new));
        assert!(inbox.take(Some((4, 7))).is_none());
    }
}

