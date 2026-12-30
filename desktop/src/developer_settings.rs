//! Typed, strict configuration consumed only by the resident owner. Reading
//! the file or rendering a draft never activates a producer or sends anything.
use crate::developer_endpoint::{Endpoint, Refusal};
use crate::developer_event_store::ReaderAccess;
use crate::developer_event_wire::{EventName, EventSurface};
use crate::developer_webhooks::Rules;
use serde::{Deserialize, Serialize};

const VERSION: u8 = 1;
const MAX_BYTES: usize = 4096;

#[derive(Clone, Deserialize, Serialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    schema: u8,
    enabled: bool,
    readers: Readers,
    webhooks: Vec<Webhook>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { schema: VERSION, enabled: false, readers: Readers::default(), webhooks: Vec::new() }
    }
}

#[derive(Clone, Default, Deserialize, Serialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Readers {
    cli: bool,
    mcp: bool,
    developer_stream: bool,
}

// URL may be an opaque credential in the path; never derive Debug or expose
// it through public status/result/JSON event projection.
#[derive(Clone, Deserialize, Serialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Webhook {
    event: String,
    url: String,
    allow_same_host: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reject {
    Size, Format, Version, RuleCount, UnknownEvent, DuplicateEvent, Endpoint(Refusal),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
    Off,
    NoDestination,
    SourceUnavailable,
    SourceReadyWebhookUnavailable,
    WebhookTransportUnavailable,
    Ready,
}

impl Settings {
    pub(crate) fn webhook_count(&self) -> usize { self.webhooks.len() }

    pub fn parse(contents: &[u8]) -> Result<Self, Reject> {
        if contents.len() > MAX_BYTES { return Err(Reject::Size); }
        let settings: Self = serde_json::from_slice(contents).map_err(|_| Reject::Format)?;
        settings.plan(true)?;
        Ok(settings)
    }

    /// Called only from a private owner persistence transaction. No reads,
    /// transport calls or diagnostics may use these bytes.
    pub fn serialize_for_save(&self) -> Result<Vec<u8>, Reject> {
        self.plan(true)?;
        let result = serde_json::to_vec(self).map_err(|_| Reject::Format)?;
        if result.len() > MAX_BYTES { return Err(Reject::Size); }
        Ok(result)
    }

    pub fn plan(&self, webhook_supported: bool) -> Result<Plan, Reject> {
        if self.schema != VERSION { return Err(Reject::Version); }
        if self.webhooks.len() > EventName::ALL.len() { return Err(Reject::RuleCount); }
        let mut rules = Rules::default();
        let mut used = Vec::new();
        for route in &self.webhooks {
            let name = EventName::from_wire(&route.event)
                .filter(|event| event.declared(EventSurface::Webhook))
                .ok_or(Reject::UnknownEvent)?;
            if used.contains(&name) { return Err(Reject::DuplicateEvent); }
            used.push(name);
            let endpoint = Endpoint::parse(&route.url, route.allow_same_host).map_err(Reject::Endpoint)?;
            if !rules.set(name, endpoint) { return Err(Reject::UnknownEvent); }
        }
        let readers = ReaderAccess {
            cli: self.enabled && self.readers.cli,
            mcp: self.enabled && self.readers.mcp,
            developer_stream: self.enabled && self.readers.developer_stream,
        };
        Ok(Plan {
            enabled: self.enabled, readers, configured_webhooks: used.len(),
            hooks: if self.enabled && webhook_supported { rules } else { Rules::default() },
            webhook_supported,
        })
    }
}

/// No path or credentials in this plan's status. Verified live observer scope
/// must come from the resident owner, not JSON, CLI, generated descriptor or
/// helper bytes claiming readiness. This is a policy result, not attestation.
pub struct Plan {
    pub enabled: bool,
    pub readers: ReaderAccess,
    pub configured_webhooks: usize,
    pub hooks: Rules,
    webhook_supported: bool,
}

impl Plan {
    pub fn availability(&self, verified_live_observer: bool) -> Availability {
        if !self.enabled { return Availability::Off; }
        let has_readers = self.readers.cli || self.readers.mcp || self.readers.developer_stream;
        if !has_readers && self.configured_webhooks == 0 { return Availability::NoDestination; }
        if !verified_live_observer { return Availability::SourceUnavailable; }
        if self.configured_webhooks != 0 && !self.webhook_supported {
            return if has_readers { Availability::SourceReadyWebhookUnavailable }
                else { Availability::WebhookTransportUnavailable };
        }
        Availability::Ready
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalReader { Cli, Mcp, DeveloperStream }

/// Renderer-originated intent. This deliberately lacks Debug and wire derive:
/// a typed private owner channel must not log newly entered endpoint text.
pub enum UiEdit {
    AllowEvents(bool),
    SetLocalReader { reader: LocalReader, enabled: bool },
    ReplaceWebhook { event: EventName, exact_endpoint: String, allow_same_host: bool },
    RemoveWebhook(EventName),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub revision: u64,
    pub enabled: bool,
    pub local: ReaderAccess,
    pub routes: Vec<(EventName, bool)>,
    pub availability: Availability,
    pub transport_supported: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DraftError { Conflict, Unavailable, Invalid(Reject) }

/// Owner-only edit session. This is neither a file transaction nor an
/// execution approval. The transient pane sees only the masked snapshot.
pub struct Draft {
    base_revision: u64,
    settings: Settings,
    webhook_supported: bool,
    verified_live_observer: bool,
}

impl Draft {
    pub fn new(
        base_revision: u64,
        settings: &Settings,
        webhook_supported: bool,
        verified_live_observer: bool,
    ) -> Self {
        Self { base_revision, settings: settings.clone(), webhook_supported, verified_live_observer }
    }

    pub fn snapshot(&self) -> Result<Snapshot, Reject> {
        let plan = self.settings.plan(self.webhook_supported)?;
        let routes = EventName::ALL.iter().copied()
            .filter(|name| name.declared(EventSurface::Settings) && name.declared(EventSurface::Webhook))
            .map(|name| (name, self.settings.webhooks.iter().any(|r| r.event == name.wire())))
            .collect();
        Ok(Snapshot {
            revision: self.base_revision,
            enabled: self.settings.enabled,
            local: ReaderAccess { cli: self.settings.readers.cli, mcp: self.settings.readers.mcp,
                developer_stream: self.settings.readers.developer_stream },
            routes,
            availability: plan.availability(self.verified_live_observer),
            transport_supported: self.webhook_supported,
        })
    }

    pub fn edit(&mut self, expected_revision: u64, operation: UiEdit) -> Result<(), DraftError> {
        if expected_revision != self.base_revision { return Err(DraftError::Conflict); }
        let mut next = self.settings.clone();
        match operation {
            UiEdit::AllowEvents(enabled) => next.enabled = enabled,
            UiEdit::SetLocalReader { reader, enabled } => match reader {
                LocalReader::Cli => next.readers.cli = enabled,
                LocalReader::Mcp => next.readers.mcp = enabled,
                LocalReader::DeveloperStream => next.readers.developer_stream = enabled,
            },
            UiEdit::ReplaceWebhook { event, exact_endpoint, allow_same_host } => {
                if !self.webhook_supported { return Err(DraftError::Unavailable); }
                if !(event.declared(EventSurface::Settings) && event.declared(EventSurface::Webhook)) {
                    return Err(DraftError::Invalid(Reject::UnknownEvent));
                }
                Endpoint::parse(&exact_endpoint, allow_same_host)
                    .map_err(|e| DraftError::Invalid(Reject::Endpoint(e)))?;
                next.webhooks.retain(|r| r.event != event.wire());
                next.webhooks.push(Webhook { event: event.wire().into(), url: exact_endpoint, allow_same_host });
            }
            // An unavailable backend is never a reason to trap an old secret.
            UiEdit::RemoveWebhook(event) => next.webhooks.retain(|r| r.event != event.wire()),
        }
        next.serialize_for_save().map_err(DraftError::Invalid)?;
        self.settings = next;
        Ok(())
    }

    /// Pass the owner-read current revision at the actual persistence barrier.
    /// No bool can elevate a preview into an active producer.
    pub fn prepare_save(self, current_revision: u64) -> Result<Settings, DraftError> {
        if current_revision != self.base_revision { return Err(DraftError::Conflict); }
        self.settings.serialize_for_save().map_err(DraftError::Invalid)?;
        Ok(self.settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(event: &str, target: &str, local: bool) -> serde_json::Value {
        serde_json::json!({"event":event,"url":target,"allow_same_host":local})
    }

    fn data(enabled: bool, readers: [bool; 3], hooks: &[serde_json::Value]) -> serde_json::Value {
        serde_json::json!({"schema":1,"enabled":enabled,
            "readers":{"cli":readers[0],"mcp":readers[1],"developer_stream":readers[2]},"webhooks":hooks})
    }

    fn read(v: serde_json::Value) -> Result<Settings, Reject> {
        Settings::parse(&serde_json::to_vec(&v).unwrap())
    }

    #[test]
    fn settings_pane_intents_are_revision_bound_masked_and_non_mutating() {
        use UiEdit::*;
        let base = Settings::default();
        let mut draft = Draft::new(3, &base, true, false);
        let stream = SetLocalReader { reader: LocalReader::DeveloperStream, enabled: true };
        assert_eq!(draft.edit(2, stream), Err(DraftError::Conflict));
        draft.edit(3, AllowEvents(true)).unwrap();
        draft.edit(3, SetLocalReader { reader: LocalReader::Cli, enabled: true }).unwrap();
        let event = EventName::PresenceAway;
        assert_eq!(draft.edit(3, ReplaceWebhook { event, exact_endpoint: "http://example.net/unsafe".into(), allow_same_host: true }),
                   Err(DraftError::Invalid(Reject::Endpoint(Refusal::Address))));
        draft.edit(3, ReplaceWebhook { event, exact_endpoint: "https://example.net/never-project-this".into(), allow_same_host: false }).unwrap();
        let snap = draft.snapshot().unwrap();
        assert_eq!(base.webhook_count(), 0);
        assert!(snap.routes.contains(&(event, true)) && snap.local.cli && !snap.local.mcp);
        assert!(!format!("{snap:?}").contains("never-project-this"));
        assert_eq!(snap.availability, Availability::SourceUnavailable);
        assert_eq!(draft.prepare_save(4).err(), Some(DraftError::Conflict));
        assert_eq!(base.plan(true).unwrap().availability(true), Availability::Off);
    }

    #[test]
    fn unsupported_destination_cannot_be_created_but_can_be_removed() {
        use UiEdit::*;
        let event = EventName::PresenceReturn;
        let configured = read(data(true, [true,false,false],
            &[rule(event.wire(), "https://example.net/old", false)])).unwrap();
        let mut draft = Draft::new(7, &configured, false, true);
        assert!(draft.snapshot().unwrap().routes.contains(&(event,true)));
        assert_eq!(draft.edit(7, ReplaceWebhook { event, exact_endpoint: "https://example.net/replacement".into(), allow_same_host: false }),
                   Err(DraftError::Unavailable));
        draft.edit(7, RemoveWebhook(event)).unwrap();
        let prepared = draft.prepare_save(7).unwrap();
        assert_eq!(prepared.plan(false).unwrap().availability(true), Availability::Ready);
        assert_eq!(configured.webhook_count(), 1);
        assert_eq!(prepared.webhook_count(), 0);
        assert!(configured.plan(false).unwrap().configured_webhooks > 0);
    }

    #[test]
    fn master_switch_disarms_independent_saved_intents() {
        assert_eq!(Settings::default().plan(true).unwrap().availability(true), Availability::Off);
        let configured = data(false, [true, false, true],
            &[rule("presence.away.confirmed", "http://127.0.0.1:8123/api/webhook/opaque-path", true)]);
        let saved = read(configured.clone()).unwrap();
        let plan = saved.plan(true).unwrap();
        assert_eq!(plan.availability(true), Availability::Off);
        assert_eq!(plan.readers, ReaderAccess::default());
        assert!(plan.hooks.is_empty());
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&saved.serialize_for_save().unwrap()).unwrap(), configured);
    }

    #[test]
    fn capabilities_only_arm_supported_individually_opted_in_paths() {
        let h = rule("display.action.will_run", "https://api.example.net/event", false);
        let only_hook = read(data(true, [false;3], &[h.clone()])).unwrap();
        let no_transport = only_hook.plan(false).unwrap();
        assert!(no_transport.hooks.is_empty());
        assert_eq!(no_transport.availability(true), Availability::WebhookTransportUnavailable);
        let mixed = read(data(true, [false,true,false], &[h])).unwrap().plan(false).unwrap();
        assert_eq!(mixed.readers, ReaderAccess { mcp:true, ..ReaderAccess::default() });
        assert_eq!(mixed.availability(true), Availability::SourceReadyWebhookUnavailable);
        assert_eq!(mixed.availability(false), Availability::SourceUnavailable);
        let empty = read(data(true, [false;3], &[])).unwrap().plan(true).unwrap();
        assert_eq!(empty.availability(true), Availability::NoDestination);
    }

    #[test]
    fn malformed_files_routes_and_privileged_extra_fields_never_plan() {
        let hook = rule("presence.return.confirmed", "https://api.example.net/event", false);
        assert_eq!(read(data(true,[false;3], &[hook.clone(),hook.clone()])).err(), Some(Reject::DuplicateEvent));
        assert_eq!(read(data(false,[false;3], &[rule("sleep", "https://api.example.net/event", false)])).err(), Some(Reject::UnknownEvent));
        assert_eq!(read(data(false,[false;3], &[rule("presence.return.confirmed","http://127.0.0.1:8123/hook",false)])).err(), Some(Reject::Endpoint(Refusal::Address)));
        let mut value = data(true,[false;3], &[hook]);
        value["allow_owner_edits"] = true.into();
        assert_eq!(read(value.clone()).err(), Some(Reject::Format));
        value.as_object_mut().unwrap().remove("allow_owner_edits");
        value["schema"] = 2.into();
        assert_eq!(read(value).err(), Some(Reject::Version));
        assert_eq!(Settings::parse(&vec![b' '; MAX_BYTES+1]).err(),Some(Reject::Size));
    }
}
