//! OLED settings presentation only. Discovery, recovery, persistence and hardware remain in the owner.
use super::{Action, Mode, Overrides, PlaybackPolicy, Rule, Screen, Settings, ADVANCED_BLACKOUT, MAX_APPS, MAX_SCREENS};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum WorkerActivity { #[default] Checking, DesktopWait, DisplayWait, AppWait, AppPause, Idle }

#[derive(Default, Clone)]
pub(super) struct Status {
    pub(super) activity: WorkerActivity,
    pub(super) playback_unavailable: bool,
    pub(super) covered: usize,
    pub(super) fallback: usize,
    pub(super) unavailable: usize,
    pub(super) cover_failures: usize,
    pub(super) pending: usize,
    pub(super) pause_reason: Option<&'static str>,
    pub(super) paused_by: Option<usize>,
    pub(super) recent: Option<String>,
}

pub(super) enum Intent {
    RefreshScreens,
    ListApps,
    // A constrained OLED draft, never a generic write or hardware command.
    Apply(Settings),
}

pub(super) struct View<'a> {
    pub(super) status: Status,
    pub(super) settings: &'a Settings,
    pub(super) error: &'a str,
    pub(super) restoring: bool,
    pub(super) suspended: bool,
    pub(super) running: bool,
    pub(super) focus: bool,
    pub(super) choices: &'a mut Vec<String>,
    pub(super) filter: &'a mut String,
    pub(super) displays: &'a [(String, String)],
    pub(super) names: &'a HashMap<String, String>,
    pub(super) checked: bool,
}

pub(super) struct ScreenRow {
    pub(super) label: String,
    pub(super) advanced: bool,
    pub(super) hint: Option<&'static str>,
}

pub(super) fn screen_row(
    id: &str,
    number: usize,
    displays: &[(String, String)],
    names: &std::collections::HashMap<String, String>,
    checked: bool,
) -> ScreenRow {
    if let Some((label, _)) = displays.iter().find(|(_, path)| path == id).filter(|_| checked) {
        let advanced = label.ends_with(ADVANCED_BLACKOUT);
        let supported = advanced || label.ends_with("  SDR") || label.ends_with(" · simulated");
        return ScreenRow {
            label: label.clone(),
            advanced,
            hint: (!supported).then_some("Screen detected. Check the extended layout and color mode, then refresh screens."),
        };
    }
    let label = names.get(&id.to_ascii_lowercase())
        .map(|name| name.split("  ").next().unwrap_or(name).to_owned())
        .unwrap_or_else(|| format!("Saved screen {number}"));
    let hint = if checked {
        "Disconnected or inactive at the last check. Reconnect this screen and refresh. Your choices are saved."
    } else if !names.is_empty() {
        "Screen list out of date. Refresh to check this screen."
    } else {
        "Screen list not checked yet. Choose Find screens to see this screen’s settings."
    };
    ScreenRow { label, advanced: false, hint: Some(hint) }
}

impl View<'_> {
    pub(super) fn render(&mut self, ui: &mut eframe::egui::Ui) -> Vec<Intent> {
        use eframe::egui;
        let status = &self.status;
        let mut next = self.settings.clone();
        let mut intents = Vec::new();
        if self.focus {
            ui.scroll_to_cursor(Some(egui::Align::TOP));
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong("OLED protection");
            ui.selectable_value(&mut next.mode, Mode::Follow, "Follow app rules");
            ui.selectable_value(&mut next.mode, Mode::ForceOn, "Force on");
            ui.selectable_value(&mut next.mode, Mode::ForceOff, "Force off");
        });
        if next.mode == Mode::Follow {
            ui.checkbox(&mut next.enabled, "Protect by default");
        } else {
            ui.label("App rules are ignored. Force on uses the screens selected below.");
        }
        let playback = ui.add_enabled(!self.settings.armed() && !self.restoring,
            egui::Checkbox::new(&mut next.playback_only, "Only black out during reported playback"));
        if !playback.enabled() {
            playback.on_disabled_hover_text("Turn protection off before changing this.");
        }
        ui.weak("Selected Blackout screens still wait for their idle timer. Windows reports playback for the user session, not which screen is playing. Brightness controls are unchanged.");
        if status.playback_unavailable {
            ui.weak("Playback status unavailable. Playback-gated blackout is paused.");
        }
        ui.label("Each screen returns on its selected activity. Move the pointer before clicking. Use the tray or shortcut to turn protection off.");
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, self.error);
        }
        if self.restoring {
            ui.label("Waiting for the previous display operation to finish…");
        }
        if status.pending > 0 {
            ui.label("Brightness restore pending. Check the screen connection, SDR mode and DDC/CI brightness support.");
        }
        if next.armed() {
            if self.suspended {
                ui.label(
                    "Protection paused. Check monitoring or wait for the current task to finish.",
                );
            } else if let Some(reason) = status.pause_reason {
                if let Some(rule) = status.paused_by.and_then(|i| self.settings.apps.get(i)) {
                    let when = if rule.foreground { "in front" } else { "running" };
                    ui.label(format!("Paused by {} ({when}). See App rules.", rule.exe));
                } else {
                    ui.label(reason);
                }
            } else if self.running {
                ui.label(format!(
                    "{} protected now · {} using software fallback · {} unavailable",
                    status.covered, status.fallback, status.unavailable
                ));
            }
        }
        let mut remove = None;
        for (i, s) in next.screens.iter_mut().enumerate() {
            let ScreenRow { label, advanced, hint } = screen_row(&s.id, i + 1, self.displays, self.names, self.checked);
            ui.push_id(("oled",i),|ui|{
                ui.separator();
                ui.horizontal_wrapped(|ui|{
                    ui.checkbox(&mut s.enabled,label);
                    if ui.small_button("Remove").clicked(){remove=Some(i)}
                });
                if let Some(hint) = hint {
                    ui.label(hint);
                    return;
                }
                ui.add_enabled_ui(s.enabled,|ui|screen_controls(ui,s,advanced));
            });
        }
        if let Some(i) = remove {
            next.remove_screen(i);
        }
        next.turn_off_if_empty(self.settings.enabled);
        ui.horizontal_wrapped(|ui| {
            if ui.button(if self.displays.is_empty() && self.names.is_empty() {
                    "Find screens"
                } else {
                    "Refresh screens"
                }).clicked()
            {
                intents.push(Intent::RefreshScreens);
            }
            if !self.checked { return; }
            if next.screens.len() >= MAX_SCREENS {
                ui.label("Use up to 16 screens.");
                return;
            }
            for (label, id) in self.displays {
                if !next.screens.iter().any(|s| &s.id == id)
                    && ui.button(format!("Add {label}")).clicked()
                {
                    next.screens.push(Screen::new(id.clone()));
                    if next.screens.len() == MAX_SCREENS { break; }
                }
            }
        });
        ui.label("Advanced color supports Blackout only on identified extended screens. Dim and monitor brightness require SDR. Unknown or mirrored screens stay untouched.");
        use crate::app::settings_view::counted_header;
        counted_header(ui, "App rules", self.settings.apps.len()).id_salt("oled-app-rules").show(ui, |ui| {
            ui.label("Off wins. Only for limits the default to matching apps. On can start protection even when the default is off.");
            ui.label("For the same screen, In front wins, then the first matching Running rule. Rules use app names, never window titles.");
            let mut remove=None;
            for (i,r) in next.apps.iter_mut().enumerate(){
                let saved = &self.settings.apps[i];
                ui.push_id(&saved.exe, |ui| {
                    ui.horizontal_wrapped(|ui|{
                        ui.strong(&r.exe);
                        ui.selectable_value(&mut r.foreground,true,"In front");
                        ui.selectable_value(&mut r.foreground,false,"Running");
                        if ui.small_button("Remove rule").clicked(){remove=Some(i)}
                    });
                    ui.horizontal_wrapped(|ui|{
                        ui.label("Protection");
                        ui.selectable_value(&mut r.action,Action::Inherit,"Use default");
                        ui.selectable_value(&mut r.action,Action::On,"On");
                        ui.selectable_value(&mut r.action,Action::Off,"Off");
                        ui.selectable_value(&mut r.action,Action::Only,"Only for");
                    });
                    if r.action!=Action::Off {
                        eframe::egui::ComboBox::from_id_salt("app-playback-policy")
                            .selected_text(r.playback.label())
                            .show_ui(ui, |ui| {
                                for choice in [PlaybackPolicy::Inherit, PlaybackPolicy::Require, PlaybackPolicy::Ignore] {
                                    ui.selectable_value(&mut r.playback, choice, choice.label());
                                }
                            });
                        ui.weak("Playback applies to Software Blackout only, from any supported app.");
                        let count = saved.overrides.values().filter(|change| **change != Overrides::default()).count();
                        counted_header(ui, "Customize screens", count).id_salt("custom").show(ui, |ui| {
                            if next.screens.is_empty(){ui.label("Add a screen above first.");}
                            for (j,base) in next.screens.iter().enumerate(){
                                let row = screen_row(&base.id, j + 1, self.displays, self.names, self.checked);
                                ui.push_id(&base.id,|ui|customize(ui,r,base,&row));
                            }
                        });
                    }
                });
            }
            if let Some(i)=remove{next.apps.remove(i);}
            let mut add=None;
            let room = next.apps.len() < MAX_APPS;
            if !room { ui.label("Use up to 32 app rules."); }
            if let Some(name)=status.recent.as_ref().filter(|name| room && !next.apps.iter().any(|r|&r.exe==*name)){
                if ui.button(format!("Add recent app · {name}")).clicked(){add=Some(name.clone())}
            }
            ui.horizontal_wrapped(|ui|{
                if ui.add_enabled(room, egui::Button::new("Choose running app")).clicked() {
                    intents.push(Intent::ListApps);
                }
                if !self.choices.is_empty() && ui.button("Close list").clicked(){self.choices.clear();self.filter.clear();}
            });
            if room && !self.choices.is_empty(){
                ui.add(egui::TextEdit::singleline(self.filter).hint_text("Filter by app name"));
                let query=self.filter.to_lowercase();
                egui::ScrollArea::vertical().max_height(140.).id_salt("oled-picker").show(ui,|ui|{
                    for name in self.choices.iter().filter(|n|n.contains(&query) && !next.apps.iter().any(|r|r.exe==**n)){
                        if ui.selectable_label(false,name).clicked(){add=Some(name.clone())}
                    }
                });
            }
            if let Some(exe)=add{next.apps.push(Rule{exe,foreground:true,action:Action::Inherit,playback:Default::default(),overrides:Default::default()});self.choices.clear();self.filter.clear();}
        });
        if next != *self.settings {
            intents.push(Intent::Apply(next));
        }
        intents
    }
}

pub(super) fn screen_controls(ui: &mut eframe::egui::Ui, s: &mut Screen, advanced: bool) {
    use eframe::egui;
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("After");
        let mut seconds = s.seconds;
        let delay = ui.add(egui::DragValue::new(&mut seconds).range(1..=86400).suffix(" s"))
            .labelled_by(label.id);
        if delay.enabled() {
            // egui 0.31 handles UI Automation RangeValue. Value sends text instead.
            use egui::accesskit::{Action, ActionData};
            let text = ui.input(|input| {
                input.accesskit_action_requests(delay.id, Action::SetValue)
                    .filter_map(|request| match &request.data {
                        Some(ActionData::Value(text)) => text.trim().trim_end_matches('s').trim().parse::<u32>().ok(),
                        _ => None,
                    }).last()
            });
            s.seconds = text.unwrap_or(seconds).clamp(1, 86400);
        }
        if ui.selectable_label(s.blackout, "Blackout").clicked() && (!s.blackout || advanced) {
            s.blackout = true;
            s.brightness = None;
        }
        if !advanced && ui.selectable_label(!s.blackout, "Dim").clicked() && s.blackout {
            s.blackout = false;
            s.brightness = Some(15);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Keep active while");
        ui.checkbox(&mut s.pointer, "Pointer is here");
        ui.checkbox(&mut s.focus, "Focused window overlaps");
        ui.checkbox(&mut s.input, "Using any screen");
    });
    if advanced {
        if !s.software_only() {
            ui.label("Brightness control is paused. Choose Blackout to use this screen without changing its brightness.");
        }
    } else if s.blackout {
        let mut lower = s.brightness.is_some();
        if ui
            .checkbox(
                &mut lower,
                "Also lower monitor brightness to minimum (DDC/CI)",
            )
            .changed()
        {
            s.brightness = lower.then_some(0);
        }
    } else if let Some(value) = &mut s.brightness {
        ui.horizontal_wrapped(|ui| {
            ui.label("Brightness");
            ui.add(egui::DragValue::new(value).range(1..=99).suffix("%"));
        });
    }
    if !advanced && s.brightness.is_some() {
        ui.label("Changes the monitor’s brightness. If DDC/CI is unavailable, PresSense uses a software overlay. Check brightness manually after an interruption.");
    }
}

fn customize(ui: &mut eframe::egui::Ui, r: &mut Rule, base: &Screen, row: &ScreenRow) {
    let mut o = r.overrides.get(&base.id).copied().unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.strong(&row.label);
        ui.selectable_value(
            &mut o.enabled,
            None,
            if base.enabled {
                "Default (on)"
            } else {
                "Default (off)"
            },
        );
        ui.selectable_value(&mut o.enabled, Some(true), "On");
        ui.selectable_value(&mut o.enabled, Some(false), "Off");
        if o != Overrides::default() && ui.small_button("Reset screen").clicked() {
            o = Overrides::default();
        }
    });
    let before = base.customized(o);
    let advanced = row.advanced;
    if before.enabled && row.hint.is_none()
    {
        let mut edited = before.clone();
        screen_controls(ui, &mut edited, advanced);
        if edited.seconds != before.seconds {
            o.seconds = Some(edited.seconds)
        }
        if edited.sources() != before.sources() {
            o.activity = Some(edited.sources())
        }
        if edited.method() != before.method() {
            o.method = Some(edited.method())
        }
        ui.horizontal_wrapped(|ui| {
            ui.weak("Unchanged settings follow the defaults.");
            if o.seconds.is_some() && ui.small_button("Reset delay").clicked() {
                o.seconds = None
            }
            if o.activity.is_some() && ui.small_button("Reset activity").clicked() {
                o.activity = None
            }
            if o.method.is_some() && ui.small_button("Reset method").clicked() {
                o.method = None
            }
        });
    } else if let Some(hint) = row.hint {
        ui.label(hint);
    }
    if o == Overrides::default() {
        r.overrides.remove(&base.id);
    } else {
        r.overrides.insert(base.id.clone(), o);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2};

    #[test]
    fn force_off_click_emits_only_a_typed_draft_and_never_changes_saved_state() {
        let saved = Settings { enabled: true, screens: vec![Screen::new("fixture".into())],
            ..Default::default() };
        let displays = vec![("Fixture monitor  SDR".into(), "fixture".into())];
        let names = HashMap::new();
        let mut picker = Vec::new();
        let mut filter = String::new();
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
                        status: Status::default(), settings: &saved, error: "", restoring: false,
                        suspended: false, running: false, focus: false, choices: &mut picker,
                        filter: &mut filter, displays: &displays, names: &names, checked: true,
                    }.render(ui);
                });
            });
            (output, intents)
        };
        assert!(draw(None).1.is_empty());
        let (output, idle) = draw(None);
        assert!(idle.is_empty());
        let point = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) if text.galley.text() == "Force off" =>
                Some(text.pos + egui::vec2(4., 5.)),
            _ => None,
        }).expect("OLED policy control");
        assert!(draw(Some((point, true))).1.is_empty());
        let (_, edited) = draw(Some((point, false)));
        let [Intent::Apply(draft)] = edited.as_slice() else { panic!("one typed draft expected") };
        assert_eq!(draft.mode, Mode::ForceOff);
        assert_eq!(draft.screens, saved.screens);
        assert_eq!(saved.mode, Mode::Follow);
        assert!(draft.validate().is_ok());
    }

    #[test]
    fn advanced_color_can_only_expose_software_blackout() {
        let names = HashMap::new();
        let displays = [(format!("Fixture{ADVANCED_BLACKOUT}"), "fixture".into())];
        let row = screen_row("fixture", 1, &displays, &names, true);
        assert!(row.advanced && row.hint.is_none());
        let unchecked = screen_row("fixture", 1, &displays, &names, false);
        assert!(!unchecked.advanced && unchecked.hint.is_some());
    }
}
