//! Rendering and typed intents only. No saved endpoint or file path reaches
//! this view; the owner privately handles masked projection and review.
use crate::{
    developer_event_wire::EventName,
    developer_settings::{Availability, LocalReader, Snapshot, UiEdit},
};
use eframe::egui::{self, Ui};

pub enum Intent {
    Edit { revision: u64, operation: UiEdit },
    Review { revision: u64 },
    Discard { revision: u64 },
}

#[derive(Default)]
pub struct Editor {
    revision: Option<u64>,
    replacing: Option<EventName>,
    exact_endpoint: String,
    allow_same_host: bool,
}

impl Editor {
    fn confidence(&mut self, revision: Option<u64>) {
        if self.revision != revision {
            self.clear_route();
            self.revision = revision;
        }
    }

    fn clear_route(&mut self) {
        self.replacing = None;
        self.exact_endpoint.clear();
        self.allow_same_host = false;
    }

    /// The host calls this on blur, losing its owner lease or closing the pane.
    /// Valid destinations aren't auto-tested or saved by drawing the pane.
    pub fn retire(&mut self) { self.confidence(None); }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        view: &Snapshot,
        has_unsaved_edits: bool,
        can_edit: bool,
        mut send: impl FnMut(Intent),
    ) {
        self.confidence(can_edit.then_some(view.revision));
        ui.heading("Developer Events");
        ui.label("Share confirmed presence events and display action attempts. Off by default.");
        ui.label(availability(view.availability));
        let rev = view.revision;
        ui.add_enabled_ui(can_edit, |ui| {
            let mut master = view.enabled;
            if ui.checkbox(&mut master, "Enable Developer Events").changed() {
                send(Intent::Edit { revision: rev, operation: UiEdit::AllowEvents(master) });
            }
            ui.group(|ui| {
                ui.label("Read-only local access");
                ui.label("Local tools can read recent events. They can't change settings, run an action, or send a webhook.");
                for (kind, current, label) in [
                    (LocalReader::Cli, view.local.cli, "Allow the PresSense CLI"),
                    (LocalReader::Mcp, view.local.mcp, "Allow the PresSense MCP server"),
                    (LocalReader::DeveloperStream, view.local.developer_stream, "Allow the local developer stream"),
                ] {
                    let mut wanted = current;
                    if ui.add_enabled(view.enabled, egui::Checkbox::new(&mut wanted, label)).changed() {
                        send(Intent::Edit { revision: rev, operation: UiEdit::SetLocalReader { reader: kind, enabled: wanted } });
                    }
                }
            });
            ui.group(|ui| {
                ui.label("Webhooks");
                ui.label("Optional. PresSense sends only the event types you select. No notification or display action waits for delivery.");
                if !view.transport_supported {
                    ui.label("Webhook delivery is unavailable here. You can still remove saved destinations.");
                }
                for (event, configured) in &view.routes {
                    ui.push_id(event.wire(), |ui| {
                        ui.label(label(*event));
                        if *configured {
                            ui.label("Destination configured (hidden)");
                            if ui.button("Remove destination").clicked() {
                                self.clear_route();
                                send(Intent::Edit { revision: rev, operation: UiEdit::RemoveWebhook(*event) });
                            }
                        }
                        if view.transport_supported && ui.add_enabled(view.enabled,egui::Button::new("Enter destination")).clicked() {
                            self.clear_route();
                            self.replacing = Some(*event);
                        }
                        if self.replacing == Some(*event) && view.enabled && view.transport_supported {
                            let label = ui.label("Webhook URL");
                            ui.add(egui::TextEdit::singleline(&mut self.exact_endpoint).password(true)
                                .hint_text("https://example.net/webhook").char_limit(1024)).labelled_by(label.id);
                            ui.checkbox(&mut self.allow_same_host, "Allow a same-computer URL (127.0.0.1 or ::1)");
                            ui.horizontal(|ui| {
                                if ui.add_enabled(!self.exact_endpoint.is_empty(), egui::Button::new("Use this destination")).clicked() {
                                    let operation = UiEdit::ReplaceWebhook {
                                        event: *event,
                                        exact_endpoint: std::mem::take(&mut self.exact_endpoint),
                                        allow_same_host: self.allow_same_host,
                                    };
                                    self.clear_route();
                                    send(Intent::Edit { revision: rev, operation });
                                }
                                if ui.button("Cancel editing destination").clicked() { self.clear_route(); }
                            });
                        }
                    });
                }
            });
            ui.horizontal(|ui| {
                if ui.add_enabled(has_unsaved_edits, egui::Button::new("Review changes")).clicked() {
                    self.clear_route();
                    send(Intent::Review { revision: rev });
                }
                if ui.add_enabled(has_unsaved_edits, egui::Button::new("Discard changes")).clicked() {
                    self.clear_route();
                    send(Intent::Discard { revision: rev });
                }
            });
        });
    }
}

pub(crate) fn review_summary(ui: &mut Ui, view: &Snapshot) {
    ui.label(if view.enabled { "Developer Events: On" } else { "Developer Events: Off" });
    for (label, allowed) in [
        ("CLI", view.local.cli),
        ("MCP", view.local.mcp),
        ("Local developer stream", view.local.developer_stream),
    ] {
        ui.label(format!("{label}: {}", if allowed { "Allowed" } else { "Off" }));
    }
    for (event, present) in &view.routes {
        ui.label(format!("Webhook for {}: {}", label(*event), if *present { "Destination configured (hidden)" } else { "None" }));
    }
    if !view.enabled { ui.label("Saved access and destinations won't receive events while Developer Events is off."); }
}

fn label(event: EventName) -> &'static str {
    match event {
        EventName::PresenceAway => "Confirmed Away",
        EventName::PresenceReturn => "Confirmed Return",
        EventName::DisplayWillRun => "Before a display action",
        EventName::HdrPreferenceWillChange => "Before an HDR preference change",
        EventName::HdrPreferenceChanged => "After a verified HDR preference change",
    }
}

fn availability(value: Availability) -> &'static str {
    match value {
        Availability::Off => "Developer Events are off.",
        Availability::NoDestination => "Choose a local reader or webhook destination to receive events.",
        Availability::SourceUnavailable => "No verified live event source is available. Preview and replay do not send events.",
        Availability::SourceReadyWebhookUnavailable => "Local readers are available. Webhook delivery is unavailable.",
        Availability::WebhookTransportUnavailable => "Webhook delivery is unavailable.",
        Availability::Ready => "The selected routes are eligible. Changes need owner review before they take effect.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::developer_settings::{Draft, Settings};
    #[test]
    fn no_action_on_render_and_route_input_does_not_outlive_pane_revision() {
        let draft = Draft::new(7, &Settings::default(), false, false);
        let view = draft.snapshot().unwrap();
        let mut editor = Editor {
            revision: Some(6),
            replacing: Some(EventName::PresenceAway),
            exact_endpoint: "https://test.invalid/secret".into(),
            allow_same_host: true,
        };
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                editor.show(ui, &view, false, false, |_| panic!("render dispatched an intent"));
            });
        });
        assert!(editor.replacing.is_none() && editor.exact_endpoint.is_empty() && !editor.allow_same_host);
        assert!(editor.revision.is_none());
        editor.retire();
        assert!(editor.revision.is_none());
    }
}
