//! Render-only monitor input panel. Hardware, persistence and key registration are owner intents.
use super::{choose, colors, muted};
use crate::{inputs::{self, Target, Targets}, shortcuts};
use eframe::egui::{self, RichText};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SavedInput { Target(usize), Cycle(usize) }

impl SavedInput {
    pub(super) fn binding(self) -> Option<usize> {
        match self {
            Self::Target(slot) if slot < inputs::SLOTS => Some(slot),
            Self::Cycle(slot) if slot < inputs::SLOTS => Some(inputs::SLOTS + slot),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Intent { Refresh, Scan, Retry, RestoreSaved, Switch(SavedInput) }

pub(super) struct View<'a> {
    pub(super) supported: bool,
    pub(super) demo: bool,
    pub(super) windows: bool,
    pub(super) busy: bool,
    pub(super) autosave_pending: bool,
    pub(super) input_slot: &'a mut usize,
    pub(super) saved: &'a Targets,
    pub(super) draft: &'a mut Targets,
    pub(super) discovery: &'a inputs::Discovery,
    pub(super) keys: &'a BTreeMap<String, String>,
    pub(super) active_keys: &'a BTreeMap<String, String>,
    pub(super) recorder: &'a mut shortcuts::Recorder,
    pub(super) input_report: &'a mut String,
    pub(super) input_error: &'a str,
}

fn slot_label(slot: usize, draft: &Target, saved: &Target, keys: &BTreeMap<String, String>) -> String {
    if !draft.active() { return format!("Target {}", slot + 1); }
    let label = draft.label.trim();
    if draft == saved {
        format!("{} · {}", slot + 1, shortcuts::action_label(label, keys, inputs::BINDINGS[slot].0))
    } else { format!("{} · {label}", slot + 1) }
}

fn switch_ready(busy: bool, blocked: bool, saved: &Target, draft: &Target) -> bool {
    !busy && !blocked && saved.active() && saved == draft
}

impl View<'_> {
    fn shortcut_label(&self, label: &str, key: &str) -> String {
        shortcuts::action_label(label, self.keys, key)
    }

    pub(super) fn render(&mut self, ui: &mut egui::Ui) -> Vec<Intent> {
        let mut intents = Vec::new();
        *self.input_slot = (*self.input_slot).min(inputs::SLOTS - 1);
        if self.supported && !self.demo {
            // Clearing a label disables a complete, saved target. Incomplete
            // slots and edits still waiting for autosave are not configured.
            let saved = self.saved.iter().filter(|target| !target.destination.trim().is_empty()
                && (!self.windows || !target.monitor.trim().is_empty())).count();
            ui.strong(super::settings_view::counted_label("Monitor inputs", saved));
        } else {
            ui.strong("Monitor inputs");
        }
        if !self.supported {
            muted(ui, "The KDE Wayland backend can manage display power. Input switching, tray, and app hotkeys are unavailable here.");
            return intents;
        }
        if self.demo {
            muted(ui, "Monitor controls are disabled in the hardware-free demo.");
            return intents;
        }
        muted(ui, "Choose a target. Clearing its label disables it automatically.");
        ui.strong(if self.windows { "1. Choose a monitor" } else { "1. Find Shortcuts" });
        let prior_slot = *self.input_slot;
        let keys = self.keys;
        egui::ComboBox::from_id_salt("monitor-input-slot")
            .selected_text(format!("Target {}", *self.input_slot + 1))
            .show_ui(ui, |ui| {
                for (slot, entry) in self.draft.iter().enumerate() {
                    ui.selectable_value(
                        self.input_slot,
                        slot,
                        slot_label(slot, entry, &self.saved[slot], keys),
                    );
                }
            });
        let busy = self.busy;
        if prior_slot != *self.input_slot { self.input_report.clear(); self.recorder.cancel(); }
        let refresh = if self.windows { "Refresh monitors" } else { "Refresh Shortcuts" };
        let refresh_requested = ui.add_enabled(!busy, egui::Button::new(refresh)).clicked();
        if refresh_requested {
            intents.push(Intent::Refresh);
        }
        // The owner will clear the old cache when it queues the refresh.
        // Until then do not render it as selectable in this frame.
        let empty_discovery = inputs::Discovery::default();
        let discovery = if refresh_requested { &empty_discovery } else { self.discovery };
        let busy = busy || refresh_requested;
        let path = self.draft[*self.input_slot].monitor.clone();
        let available = discovery.has_monitor(&path);
        let target = &mut self.draft[*self.input_slot];
        let previous_path = target.monitor.clone();
        if self.windows {
            ui.add(egui::Label::new(discovery.monitor_hint(&path)).wrap());
            ui.add_enabled_ui(!discovery.monitors.is_empty(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Monitor");
                    choose(ui, "input-monitor", &mut target.monitor, &discovery.monitors);
                });
            });
            if target.monitor != previous_path {
                target.destination.clear();
                target.shortcut.clear();
                self.input_report.clear();
            }
        }
        if self.windows { ui.strong("2. Discover inputs"); }
        let scan = self.windows && ui.add_enabled(!busy && available && target.monitor == path,
            egui::Button::new("Scan inputs (read only)")).clicked();
        let refreshing_monitors = self.windows && discovery.pending.as_deref() == Some("");
        if !refreshing_monitors {
            if busy || scan {
                muted(ui, "Checking monitor input control.");
            } else if !self.input_report.is_empty() {
                ui.add(egui::Label::new(self.input_report.as_str()).wrap());
            }
        }
        ui.strong(if self.windows { "3. Choose a destination" } else { "2. Choose a Shortcut" });
        let ready = !self.windows || (available && discovery.scanned == target.monitor && target.monitor == path);
        let can_choose = ready && !busy && !scan && !discovery.choices.is_empty();
        let previous = target.destination.clone();
        ui.add_enabled_ui(can_choose, |ui| {
            let rows = if ready { discovery.choices.as_slice() } else { &[] };
            choose(ui, "input-destination", &mut target.destination, rows);
        });
        if !can_choose {
            if !self.windows {
                muted(ui, "Refresh Shortcuts and choose a uniquely named action.");
            } else if available && !busy && !scan {
                muted(ui, "Use Scan inputs above. If no inputs appear, check DDC/CI on the monitor.");
            }
        } else if self.windows {
            muted(ui, "Port names are suggestions. Verify the physical source before switching.");
        }
        if previous != target.destination && target.label.trim().is_empty() {
            if let Some((name, _)) = discovery.choices.iter().find(|(_, key)| key == &target.destination) {
                target.label = name.chars().scan(0, |bytes, c| {
                    *bytes += c.len_utf8();
                    (*bytes <= 120).then_some(c)
                }).take(80).collect();
            }
        }
        ui.strong("Customize the label and shortcuts (optional)");
        ui.horizontal_wrapped(|ui| {
            ui.label("Menu label");
            ui.add(egui::TextEdit::singleline(&mut target.label).hint_text("Suggested from destination").char_limit(80));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Jump to this input (global shortcut)");
            self.recorder.capture(ui, inputs::BINDINGS[*self.input_slot].0, &mut target.shortcut);
        });
        if self.windows {
            if !target.active() || !previous_path.trim().eq_ignore_ascii_case(target.monitor.trim()) {
                if !target.cycle_shortcut.is_empty() {
                    target.cycle_shortcut.clear();
                    *self.input_report = "Cycle shortcut cleared. Check the monitor and order.".into();
                }
            }
            if target.active() && !target.monitor.trim().is_empty() {
                let members = inputs::group(self.draft, *self.input_slot);
                let owner = members.iter().copied()
                    .find(|&i| !self.draft[i].cycle_shortcut.trim().is_empty())
                    .unwrap_or(*self.input_slot);
                let labels = members.iter().map(|&i| format!("{} ({})", self.draft[i].label.trim(),
                    self.draft[i].destination.trim())).collect::<Vec<_>>().join(" then ");
                ui.horizontal_wrapped(|ui| {
                    ui.label("Cycle inputs (global shortcut)");
                    self.recorder.capture(ui, inputs::BINDINGS[inputs::SLOTS + owner].0, &mut self.draft[owner].cycle_shortcut);
                });
                if members.len() < 2 {
                    muted(ui, "Cycling needs two inputs on this monitor. Clear its cycle shortcut before removing either input.");
                } else {
                    ui.label(format!("Cycle order by target number: {labels}, then repeat."));
                    muted(ui, "One shortcut for this monitor. Cycling requires a stable current input in this list.");
                }
            } else {
                muted(ui, "To cycle inputs, label two or more targets with the same monitor path.");
            }
        } else {
            muted(ui, "Cycling is unavailable because Shortcuts cannot verify the current input.");
        }
        if self.saved != &*self.draft {
            muted(ui, "Valid changes save automatically. Switching inputs is always manual.");
            let keys = inputs::bindings(self.active_keys, self.draft);
            if let Err(error) = inputs::validate_targets(self.draft).and_then(|_| shortcuts::validate(&keys)) {
                ui.label(RichText::new(error).color(colors(ui).amber));
            } else if !self.input_error.is_empty() {
                ui.label(RichText::new(self.input_error).color(colors(ui).amber));
            }
        }
        if scan { intents.push(Intent::Scan); }
        ui.horizontal_wrapped(|ui| {
            if self.saved != &*self.draft && !self.autosave_pending {
                if ui.button("Retry input changes").clicked() { intents.push(Intent::Retry); }
                if ui.button("Restore saved inputs").clicked() {
                    intents.push(Intent::RestoreSaved);
                }
            }
            let slot = *self.input_slot;
            let saved = &self.saved[slot];
            let blocked = discovery.blocks_switch(saved.monitor.trim());
            let ready = switch_ready(busy, blocked, saved, &self.draft[slot]);
            let label = self.shortcut_label("Switch to saved input", inputs::BINDINGS[slot].0);
            if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
                intents.push(Intent::Switch(SavedInput::Target(slot)));
            }
            if self.windows {
                if let Some(owner) = inputs::cycle_owner(self.saved, slot) {
                    if let Some(label) = inputs::cycle_label(self.saved, owner) {
                        let label = self.shortcut_label(&label, inputs::BINDINGS[inputs::SLOTS + owner].0);
                        if ui.add_enabled(ready && self.saved == &*self.draft, egui::Button::new(label)).clicked() {
                            intents.push(Intent::Switch(SavedInput::Cycle(owner)));
                        }
                    }
                }
            }
            if blocked { muted(ui, "Switching unavailable until a successful read-only scan."); }
        });
        intents
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_target_cannot_switch_and_does_not_advertise_saved_chord() {
        let saved = Target { label: " Laptop ".into(), destination: "0F".into(),
            monitor: "mock-monitor".into(), ..Default::default() };
        let keys = BTreeMap::from([(inputs::BINDINGS[0].0.into(), "Ctrl+Alt+L".into())]);
        let mut draft = saved.clone();
        assert!(switch_ready(false, false, &saved, &draft));
        assert!(slot_label(0, &draft, &saved, &keys).contains("Ctrl+Alt+L"));
        draft.label = "Work laptop".into();
        assert_eq!(slot_label(0, &draft, &saved, &keys), "1 · Work laptop");
        assert!(!switch_ready(false, false, &saved, &draft));
        assert!(!switch_ready(true, false, &saved, &saved));
        assert!(!switch_ready(false, true, &saved, &saved));
        draft.label.clear();
        assert_eq!(slot_label(0, &draft, &saved, &keys), "Target 1");
    }

    #[test]
    fn rendered_windows_card_emits_only_a_read_only_scan_from_scan_button() {
        use egui::{Event, Modifiers, PointerButton, Pos2};
        let mut saved: Targets = Default::default();
        saved[0] = Target { label: "Work laptop".into(), monitor: "fixture-monitor".into(),
            destination: "0F".into(), ..Default::default() };
        let mut draft = saved.clone();
        let mut discovery = inputs::Discovery::default();
        discovery.monitors.push(("Fixture monitor".into(), "fixture-monitor".into()));
        let mut slot = 0;
        let mut recorder = shortcuts::Recorder::default();
        let mut report = String::new();
        let keys = BTreeMap::new();
        let ctx = egui::Context::default();
        let mut draw = |pointer: Option<(Pos2, bool)>| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(840., 1200.))),
                ..Default::default()
            };
            if let Some((pos, pressed)) = pointer {
                input.events.extend([Event::PointerMoved(pos), Event::PointerButton {
                    pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
                }]);
            }
            let mut intents = Vec::new();
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    intents = View {
                        supported: true, demo: false, windows: true, busy: false,
                        autosave_pending: false, input_slot: &mut slot, saved: &saved,
                        draft: &mut draft, discovery: &discovery, keys: &keys,
                        active_keys: &keys, recorder: &mut recorder,
                        input_report: &mut report, input_error: "",
                    }.render(ui);
                });
            });
            (output, intents)
        };
        assert!(draw(None).1.is_empty());
        let (output, intents) = draw(None);
        assert!(intents.is_empty());
        let find = |label| output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) if text.galley.text() == label =>
                Some(text.pos + egui::vec2(4., 5.)),
            _ => None,
        });
        assert!(find("Monitor inputs (1)").is_some());
        assert!(find("Menu label").is_some());
        assert!(find("Switch to saved input").is_some());
        let point = find("Scan inputs (read only)").expect("enabled scan button");
        assert!(draw(Some((point, true))).1.is_empty());
        assert_eq!(draw(Some((point, false))).1, vec![Intent::Scan]);
        assert!(draw(None).1.is_empty());
        assert!(draft == saved);
    }

    #[test]
    fn typed_saved_actions_admit_only_valid_slots() {
        assert_eq!(SavedInput::Target(0).binding(), Some(0));
        assert_eq!(SavedInput::Cycle(0).binding(), Some(inputs::SLOTS));
        assert_eq!(SavedInput::Target(inputs::SLOTS).binding(), None);
        assert_eq!(SavedInput::Cycle(inputs::SLOTS).binding(), None);
    }
}
