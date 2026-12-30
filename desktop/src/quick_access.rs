use super::{Desktop, Page, Profile, DEFAULT_PROFILE, inputs, platform, shortcuts};
use eframe::egui;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Destination {
    Overview, Monitoring, Camera, Media, Oled, Inputs, Hdr,
    About, Display, Power, Notifications, Shortcuts, Background, Developer,
}

impl Destination {
    fn label(self) -> &'static str {
        match self {
            Self::Overview => "Open Presence overview",
            Self::Monitoring => "Open presence timing settings",
            Self::Camera => "Open camera settings",
            Self::Media => "Open presence media settings",
            Self::Oled => "Open OLED protection settings",
            Self::Inputs => "Open monitor input settings",
            Self::Hdr => "Open Monitors / HDR format",
            other => other.title(),
        }
    }
}

#[cfg(windows)]
pub(crate) fn hdr_row(ui: &mut egui::Ui, hdr: &crate::hdr_manager::QuickMenu, enabled: bool, chord: Option<&str>) -> (bool, bool, bool) {
    ui.horizontal_wrapped(|ui| {
        let text = if hdr.label.is_empty() { "Toggle Dolby Vision".to_owned() }
            else { format!("Toggle Dolby Vision ({})", hdr.label) };
        let toggled = input_button(ui, &text, enabled && hdr.ready, chord);
        let follow = hdr.follow && ui.add_enabled(enabled, egui::Button::new("Follow automation")).clicked();
        let jump = settings_link(ui, Destination::Hdr);
        if !hdr.ready && !hdr.reason.is_empty() { ui.weak(&hdr.reason); }
        (toggled, follow, jump)
    }).inner
}

pub(crate) fn away_media_label(toggle: bool) -> &'static str {
    if toggle { "Toggle playback when away (may start media)" } else { "Pause media when away" }
}

pub(crate) fn settings_link(ui: &mut egui::Ui, destination: Destination) -> bool {
    let label = destination.label();
    let response = ui.small_button("\u{2197}");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    response.on_hover_text(label).clicked()
}

// Keep shortcut text beside its exact action, with a shared trailing
// column at ordinary menu widths. A crowded row flows with its arrow.
fn inline_shortcut(ui: &mut egui::Ui, start: f32, shortcut: &str) -> egui::Response {
    let viewport = ui.ctx().screen_rect().width();
    let column = (viewport - 52.).clamp(0., 228.);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let natural = ui.fonts(|fonts|
        fonts.layout_no_wrap(shortcut.to_owned(), font, egui::Color32::WHITE).size().x);
    // Claim at least the measured width before layout. A wrapping parent
    // can then start a new line, instead of an RTL label painting leftward
    // into the action that preceded it.
    let room = (viewport - 24.).max(1.);
    let width = (start + column - ui.next_widget_position().x)
        .min(ui.available_width()).max(natural).min(room);
    ui.allocate_ui_with_layout(egui::vec2(width, 0.), egui::Layout::right_to_left(egui::Align::Center),
        |ui| ui.add(egui::Label::new(egui::RichText::new(shortcut).weak()).wrap())).inner
}

pub(crate) fn toggle(ui: &mut egui::Ui, label: &str, enabled: bool, on: bool, shortcut: Option<&str>) -> bool {
    let start = ui.next_widget_position().x;
    let mut next = on;
    let response = ui.add_enabled(enabled, egui::Checkbox::new(&mut next, label));
    if let Some(key) = shortcut.filter(|key| !key.trim().is_empty()) {
        inline_shortcut(ui, start, key);
        return response.on_hover_text(format!("Shortcut: {key}")).changed();
    }
    response.changed()
}

pub(crate) fn input_button(ui: &mut egui::Ui, label: &str, enabled: bool, shortcut: Option<&str>) -> bool {
    let button = egui::Button::new(label);
    if let Some(key) = shortcut.filter(|key| !key.trim().is_empty()) {
        return ui.horizontal_wrapped(|ui| {
            let start = ui.next_widget_position().x;
            let response = ui.add_enabled(enabled, button).on_hover_text(format!("Shortcut: {key}"));
            inline_shortcut(ui, start, key);
            response.clicked()
        }).inner;
    }
    ui.add_enabled(enabled, button).clicked()
}

#[test]
fn inline_control_shortcuts_follow_their_action_and_align_when_roomy() {
    use egui::*;
    let ctx = Context::default();
    let _ = ctx.run(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(460., 200.))), ..Default::default() },
        |ctx| { CentralPanel::default().show(ctx, |ui| {
            let mut ends = Vec::new();
            for label in ["Camera", "Pause media when away"] {
                ui.horizontal_wrapped(|ui| {
                    let start = ui.next_widget_position().x;
                    let action = ui.label(label);
                    let hint = inline_shortcut(ui, start, "Ctrl+Alt+F9");
                    assert!(hint.rect.left() >= action.rect.right());
                    ends.push(hint.rect.right());
                });
            }
            assert!((ends[0] - ends[1]).abs() < 1.);
        }); });
}

#[test]
fn inline_control_shortcuts_do_not_cover_long_action_or_settings_arrow() {
    use egui::*;
    for width in [240., 320.] {
        let ctx = Context::default();
        let _ = ctx.run(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 240.))), ..Default::default() },
            |ctx| { CentralPanel::default().show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let start = ui.next_widget_position().x;
                    let mut on = false;
                    let action = ui.checkbox(&mut on, away_media_label(true));
                    let hint = inline_shortcut(ui, start, "Ctrl+Alt+Shift+F12");
                    let arrow = ui.small_button("\u{2197}");
                    assert!(!hint.rect.intersects(action.rect));
                    assert!(!hint.rect.intersects(arrow.rect));
                });
            }); });
    }
}

impl Desktop {
    pub(crate) fn quick_access_anchor(&mut self, ui: &mut egui::Ui, destination: Destination) {
        self.settings_find.anchor(ui, &mut self.quick_jump, destination);
    }

    pub(super) fn quick_access_navigate(&mut self, destination: Destination) {
        self.navigate(match destination {
            Destination::Overview => Page::Live,
            Destination::Inputs | Destination::Hdr => Page::Monitors,
            _ => Page::Settings,
        });
        if destination == Destination::Camera {
            self.jump_to_camera = true;
        } else {
            self.quick_jump = Some(destination);
        }
    }

    pub(crate) fn overview_monitor_link(&mut self, ui: &mut egui::Ui) -> egui::Response {
        let link = if self.replay.is_some() {
            ui.link("Replay active")
        } else if self.input_demo {
            ui.link("Replay stopped")
        } else {
            monitor_status_link(ui, Some(MonitorState::from_menu(self.monitoring_menu())), true)
        };
        if link.clicked() { self.quick_access_navigate(Destination::Overview); }
        link
    }

    pub(crate) fn overview_quick_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, header: egui::Rect, focused: bool) {
        use platform::Action;
        if self.input_demo || self.replay.is_some() { return; }
        let profile = Profile(self.profile_source.as_deref().unwrap_or(DEFAULT_PROFILE).into());
        let available = focused && !self.closing && !self.wizard.busy() && self.display_group_prefs_current();
        let registered = self.displayed_shortcuts();
        let hint = |key: &str| registered.get(key).map(String::as_str);
        let mut action = None;
        let mut destination = None;
        hero_controls(ui, header, |ui| {
            let (changed, link) = camera_row(ui, Some(profile.value("camera_master") == "true"),
                available && shortcuts::supported(1), hint("camera_master"));
            if changed { action = Some(Action::Shortcut(1)); }
            if link { destination = Some(Destination::Camera); ui.close_menu(); }
            ui.separator();
                #[cfg(windows)]
                {
                    ui.horizontal_wrapped(|ui| {
                        if toggle(ui, "OLED protection", available && !self.oled.restoring(), self.oled.settings.armed(), hint("oled")) {
                            action = Some(Action::Shortcut(shortcuts::OLED));
                        }
                        if settings_link(ui, Destination::Oled) { destination = Some(Destination::Oled); }
                    });
                    ui.horizontal_wrapped(|ui| {
                        let key = crate::profile_fields::MEDIA_ENABLED;
                        if toggle(ui, away_media_label(profile.value(crate::profile_fields::MEDIA_TOGGLE) == "true"), available && shortcuts::supported(shortcuts::MEDIA), profile.value(key) == "true", hint(key)) {
                            action = Some(Action::Shortcut(shortcuts::MEDIA));
                        }
                        if settings_link(ui, Destination::Media) { destination = Some(Destination::Media); }
                    });
                }
                #[cfg(windows)]
                if let Some(hdr) = self.hdr_format.quick_menu() {
                    let (toggle, follow, link) = hdr_row(ui, &hdr, available, hint(shortcuts::HDR_KEY));
                    if toggle { action = Some(Action::HdrQuick { generation: hdr.generation, follow: false }); }
                    if follow { action = Some(Action::HdrQuick { generation: hdr.generation, follow: true }); }
                    if link { destination = Some(Destination::Hdr); ui.close_menu(); }
                }
                #[cfg(any(windows, target_os = "macos"))]
                ui.horizontal(|ui| {
                    let count = self.input_targets.iter().filter(|route| route.active()).count();
                    ui.menu_button(super::settings_view::counted_label("Monitor input", count), |ui| {
                        let keys = self.displayed_input_shortcuts();
                        let input_ready = available && self.input_task.is_none();
                        #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
                        let input_ready = input_ready && !self.input_routes_quarantined;
                        for (slot, route) in self.input_targets.iter().enumerate().filter(|(_, route)| route.active()) {
                            let enabled = input_ready && !self.discovery.blocks_switch(route.monitor.trim());
                            if input_button(ui, route.label.trim(), enabled, keys.get(inputs::BINDINGS[slot].0).map(String::as_str)) {
                                action = Some(Action::Input(self.input_epoch, slot));
                                ui.close_menu();
                            }
                            #[cfg(windows)]
                            if inputs::cycle_owner(&self.input_targets, slot) == Some(slot) {
                                if let Some(label) = inputs::cycle_label(&self.input_targets, slot) {
                                    let cycle = inputs::SLOTS + slot;
                                    if input_button(ui, &label, enabled, keys.get(inputs::BINDINGS[cycle].0).map(String::as_str)) {
                                        action = Some(Action::Input(self.input_epoch, cycle));
                                        ui.close_menu();
                                    }
                                }
                            }
                        }
                        if ui.button("Set up or manage monitor inputs").clicked() {
                            destination = Some(Destination::Inputs);
                            ui.close_menu();
                        }
                    });
                    if settings_link(ui, Destination::Inputs) { destination = Some(Destination::Inputs); }
                });
                ui.separator();
                ui.label("Stops monitoring and restores owned changes.");
                if ui.add_enabled(focused && !self.tray_quit_blocked() && !self.closing, egui::Button::new("Quit PresSense")).clicked() {
                    action = Some(Action::Quit);
                    ui.close_menu();
                }
        });
        if let Some(destination) = destination { self.quick_access_navigate(destination); }
        if let Some(action) = action {
            self.window_route.dispatch(ctx, &self.action_tx, action);
        }
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hints {
    pub summary: Summary,
    pub monitor: Option<String>,
    pub lifecycle: Option<Lifecycle>,
    pub reply: Option<LifecycleReply>,
    pub camera: Option<String>,
    pub media: Option<String>,
    pub oled: Option<String>,
    #[serde(default)]
    pub hdr: Option<crate::hdr_manager::QuickMenu>,
    #[serde(default)]
    pub hdr_chord: Option<String>,
    pub inputs: [Option<String>; crate::inputs::SLOTS * 2],
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl Hints {
    pub(crate) fn from_owner(app: &Desktop) -> Self {
        let keys = app.displayed_shortcuts();
        let inputs = app.displayed_input_shortcuts();
        Self {
            summary: Summary {
                monitoring: MonitorState::from_menu(app.monitoring_menu()),
                camera_on: Profile(app.profile_source.as_deref().unwrap_or(DEFAULT_PROFILE).into()).value("camera_master") == "true",
            },
            monitor: bounded_hint(keys.get("pause")),
            lifecycle: None,
            reply: None,
            camera: bounded_hint(keys.get("camera_master")),
            media: bounded_hint(keys.get(crate::profile_fields::MEDIA_ENABLED)),
            oled: bounded_hint(keys.get("oled")),
            hdr: app.hdr_format.quick_menu(),
            hdr_chord: bounded_hint(keys.get(shortcuts::HDR_KEY)),
            inputs: std::array::from_fn(|slot| bounded_hint(inputs.get(crate::inputs::BINDINGS[slot].0))),
        }
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
fn bounded_hint(value: Option<&String>) -> Option<String> {
    value.map(String::as_str)
        .filter(|key| !key.is_empty() && key.len() <= 32 && key.bytes().all(|byte| byte.is_ascii_graphic()))
        .map(str::to_owned)
}

#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[test]
fn quick_access_shortcut_projection_preserves_punctuation_and_rejects_unbounded_or_inactive_text() {
    assert_eq!(bounded_hint(Some(&"Ctrl+Alt+`".to_owned())).as_deref(), Some("Ctrl+Alt+`"));
    assert!(bounded_hint(None).is_none());
    assert!(bounded_hint(Some(&"Ctrl+
K".to_owned())).is_none());
    assert!(bounded_hint(Some(&"A".repeat(33))).is_none());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MonitorState { Stopped, Paused, Running }

impl MonitorState {
    pub(super) fn from_menu(menu: platform::MonitoringMenu) -> Self {
        match menu {
            platform::MonitoringMenu::Stopped => Self::Stopped,
            platform::MonitoringMenu::Paused => Self::Paused,
            platform::MonitoringMenu::Running => Self::Running,
        }
    }

    fn status(self) -> &'static str {
        match self {
            Self::Stopped => "Monitoring stopped",
            Self::Paused => "Monitoring paused",
            Self::Running => "Monitoring running",
        }
    }

    pub(crate) fn action(self) -> &'static str {
        match self {
            Self::Stopped => "Start monitoring",
            Self::Paused => "Resume monitoring",
            Self::Running => "Pause monitoring",
        }
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Intent { Monitoring(MonitorState), Hdr { generation: u64, follow: bool }, Quit }

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lifecycle {
    pub revision: [u8; 32],
    pub monitoring: Option<MonitorState>,
    pub quit: bool,
    #[serde(default)]
    pub hdr: Option<(u64, bool, bool)>,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl Lifecycle {
    pub(crate) fn permits(self, revision: [u8; 32], intent: Intent) -> bool {
        revision == self.revision && match intent {
            Intent::Monitoring(expected) => self.monitoring == Some(expected),
            Intent::Quit => self.quit,
            Intent::Hdr { generation, follow } => self.hdr.is_some_and(|(current, toggle, resume)|
                current == generation && if follow {resume} else {toggle}),
        }
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LifecycleReply { pub request: u64, pub epoch: u64, pub admitted: bool }

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl Desktop {
    pub(crate) fn quick_lifecycle(&self, topology: u64, quiet: bool) -> Lifecycle {
        use sha2::{Digest, Sha256};
        let ready = quiet && !self.split_stopped_fixture && !self.input_demo && !self.closing
            && self.prefs == self.saved_prefs && self.ready_for_profile_change() && self.display_save.is_none()
            && !self.wizard.open && !self.wizard.busy()
            && !self.setup_owns_usb() && !self.exact_tune_owns_usb()
            && !crate::view_camera::test_active() && !super::startup_registration::busy()
            && self.monitor_drain.is_none() && self.display_start.is_none() && self.input_task.is_none();
        let monitoring = if !ready { None } else { match self.monitoring_menu() {
            platform::MonitoringMenu::Running if self.live.is_some() => Some(MonitorState::Running),
            platform::MonitoringMenu::Paused if self.live.is_some() => Some(MonitorState::Paused),
            platform::MonitoringMenu::Stopped if self.live.is_none() && self.profile_source.is_some()
                && self.can_start_from_menu()
                && checked_start_route(&self.saved_prefs.port, self.radar_port(),
                    self.setup_saved_source.as_ref().map(|source| source.port())) => Some(MonitorState::Stopped),
            _ => None,
        }};
        let revision = Sha256::new()
            .chain_update(self.view_profile_revision())
            .chain_update(self.scoped_revision(crate::view_settings::Revision::Preferences))
            .chain_update(self.split_exit_epoch.to_le_bytes())
            .chain_update(topology.to_le_bytes()).finalize().into();
        let hdr = self.hdr_format.quick_menu().filter(|_| ready)
            .map(|hdr| (hdr.generation, hdr.ready, hdr.follow));
        Lifecycle { revision, monitoring, hdr, quit: quiet && !self.split_stopped_fixture
            && !self.input_demo && !self.closing && !self.tray_quit_blocked() }
    }

    pub(crate) fn quick_monitor(
        &mut self, ctx: &egui::Context, expected: MonitorState,
        current: crate::alerts::PreviewGuard
    ) -> bool {
        if !current()
            || super::profile_source(&self.paths.profile).ok().as_ref() != Some(&self.profile_source)
            || super::check_preferences_revision(&self.paths.prefs, &self.saved_prefs).is_err()
            || !current()
        { return false; }
        self.toggle_presence(ctx);
        if expected == MonitorState::Stopped {
            let Some(start) = &mut self.display_start else { return false; };
            start.quick_current = Some(current);
        }
        true
    }
}

#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[test]
fn quick_access_lifecycle_rejects_cross_state_revision_and_quit() {
    let current = Lifecycle { revision: [7; 32], monitoring: Some(MonitorState::Paused), quit: false, hdr: None };
    assert!(current.permits([7; 32], Intent::Monitoring(MonitorState::Paused)));
    assert!(!current.permits([7; 32], Intent::Monitoring(MonitorState::Stopped)));
    assert!(!current.permits([1; 32], Intent::Monitoring(MonitorState::Paused)));
    assert!(!current.permits([7; 32], Intent::Quit));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Summary { pub monitoring: MonitorState, pub camera_on: bool }

#[derive(Clone, Copy)]
pub(crate) enum MonitorPlacement { Overview, Devices }

impl MonitorPlacement {
    pub(crate) fn reviews_start(state: MonitorState) -> bool { state == MonitorState::Stopped }

    pub(crate) fn shows(self, state: MonitorState) -> bool {
        matches!((self, state), (Self::Overview, _)
            | (Self::Devices, MonitorState::Stopped))
    }
}

pub(super) fn checked_start_route(saved: &str, selected: &str, verified: Option<&str>) -> bool {
    !saved.is_empty() && !saved.eq_ignore_ascii_case("auto")
        && saved == selected && verified == Some(saved)
}

pub(crate) fn monitoring_action(
    ui: &mut egui::Ui, state: MonitorState, enabled: bool, shortcut: Option<&str>, review_start: bool,
) -> bool {
    let label = state.action();
    let button = super::action_button(ui, label);
    if review_start && enabled && state == MonitorState::Stopped {
        let mut acted = false;
        egui::menu::menu_custom_button(ui, button, |ui| {
            ui.label("Monitoring uses the saved radar, display and presence settings.");
            let confirm = ui.button(label);
            let confirm = match shortcut {
                Some(key) => confirm.on_hover_text(format!("Shortcut: {key}")),
                None => confirm,
            };
            if confirm.clicked() {
                acted = true;
                ui.close_menu();
            }
        }).response.on_hover_text(shortcut.map_or_else(|| label.to_owned(), |key| format!("Shortcut: {key}")));
        acted
    } else {
        let response = ui.add_enabled(enabled, button);
        super::presentation::outline_action(ui, &response);
        match shortcut {
            Some(key) => response.on_hover_text(format!("Shortcut: {key}")).clicked(),
            None => response.clicked(),
        }
    }
}

#[test]
fn overview_monitoring_action_shows_three_states_and_reviews_start_only() {
    for state in [MonitorState::Running, MonitorState::Paused, MonitorState::Stopped] {
        assert!(MonitorPlacement::Overview.shows(state));
        assert_eq!(MonitorPlacement::Devices.shows(state), state == MonitorState::Stopped);
        assert_eq!(MonitorPlacement::reviews_start(state), state == MonitorState::Stopped);
    }
    assert!(checked_start_route("COM9", "COM9", Some("COM9")));
    assert!(!checked_start_route("COM9", "COM9", None));
    assert!(!checked_start_route("COM9", "COM10", Some("COM9")));
    assert!(!checked_start_route("COM9", "COM9", Some("COM10")));
    assert!(!checked_start_route("auto", "auto", Some("auto")));
    assert!(!checked_start_route("", "", Some("")));
}

pub(crate) fn camera_row(ui: &mut egui::Ui, on: Option<bool>, enabled: bool, shortcut: Option<&str>) -> (bool, bool) {
    ui.horizontal_wrapped(|ui| {
        let changed = if let Some(on) = on {
            toggle(ui, if on { "Camera checks on" } else { "Camera checks off" }, enabled, on, shortcut)
        } else {
            ui.weak("Camera checks not checked");
            false
        };
        (changed, settings_link(ui, Destination::Camera))
    }).inner
}

pub(crate) fn monitor_status_link(ui: &mut egui::Ui, state: Option<MonitorState>, fresh: bool) -> egui::Response {
    let status = state.map_or("Monitoring status unavailable", MonitorState::status);
    let text = if state.is_some() && !fresh { format!("{status} (last seen)") } else { status.into() };
    let accent = super::colors(ui).mint;
    let color = match state {
        Some(MonitorState::Running) => accent,
        Some(MonitorState::Paused) => super::colors(ui).amber,
        _ => ui.visuals().weak_text_color(),
    };
    let mut label = egui::text::LayoutJob::default();
    label.append(&text, 12., egui::TextFormat {
        font_id: egui::TextStyle::Body.resolve(ui.style()),
        color: accent, underline: egui::Stroke::new(1., accent), ..Default::default()
    });
    let response = ui.add(egui::Label::new(label).sense(egui::Sense::click()));
    // The state mark is painted into the same row, not a separate hit target.
    let dot = egui::pos2(response.rect.left() + 4., response.rect.top() + 7.);
    if fresh && matches!(state, Some(MonitorState::Running | MonitorState::Paused)) {
        ui.painter().circle_filled(dot, 3., color);
    } else {
        ui.painter().circle_stroke(dot, 3., egui::Stroke::new(1.25, color));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(response.rect.expand(1.), 2., egui::Stroke::new(1., accent), egui::StrokeKind::Outside);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true,
        format!("{text}. Open Presence overview")));
    response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Open Presence overview")
}

pub(crate) fn hero_controls(ui: &mut egui::Ui, header: egui::Rect, menu: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    let narrow = header.width() < 230.;
    let width: f32 = if narrow { 28. } else { 94. };
    // Allocate no additional parent layout. The eyebrow already reserves this
    // vertical band; the constrained child consumes the trailing gutter only.
    let area = egui::Rect::from_min_max(
        egui::pos2((header.right() - width).max(header.left()), header.top()), header.right_bottom());
    let accent = super::colors(ui).mint;
    let mut anchor = ui.new_child(egui::UiBuilder::new().id_salt("presence-hero-controls")
        .max_rect(area).layout(egui::Layout::right_to_left(egui::Align::Center)));
    let original_height = ui.spacing().interact_size.y;
    let original_padding = ui.spacing().button_padding.y;
    let original_frame = ui.visuals().button_frame;
    anchor.spacing_mut().interact_size.y = 0.;
    anchor.spacing_mut().button_padding.y = 0.;
    // Ghost affordance matches the eyebrow; focus and hover still use normal
    // egui controls and the popup retains its original menu styling.
    anchor.visuals_mut().button_frame = false;
    let size = egui::vec2(if narrow { 24. } else { 76. }, header.height());
    let widget = egui::Button::new("").min_size(size).frame(false);
    let button = egui::menu::menu_custom_button(&mut anchor, widget, |ui| {
        ui.spacing_mut().interact_size.y = original_height;
        ui.spacing_mut().button_padding.y = original_padding;
        ui.visuals_mut().button_frame = original_frame;
        menu(ui);
    }).response;
    anchor.painter().rect_filled(button.rect, 6., accent.gamma_multiply(0.09));
    if button.hovered() || button.has_focus() {
        anchor.painter().rect_stroke(button.rect, 6., egui::Stroke::new(1.5, accent), egui::StrokeKind::Inside);
    }
    if !narrow {
        anchor.painter().text(button.rect.left_center() + egui::vec2(5., 0.),
            egui::Align2::LEFT_CENTER, "Controls", egui::FontId::proportional(12.), accent);
    }
    anchor.painter().extend(controls_glyph(button.rect, narrow, accent));
    button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Quick settings"));
    button.on_hover_text("Quick settings").rect
}

fn controls_glyph(rect: egui::Rect, narrow: bool, color: egui::Color32) -> Vec<egui::Shape> {
    if narrow {
        [-4., 0., 4.].into_iter().map(|x|
            egui::Shape::circle_filled(rect.center() + egui::vec2(x, 0.), 1.1, color)).collect()
    } else {
        let center = rect.right_center() - egui::vec2(8., 0.);
        vec![egui::Shape::line(
            [egui::vec2(-3., -1.5), egui::vec2(0., 1.5), egui::vec2(3., -1.5)]
                .into_iter().map(|offset| center + offset).collect(),
            egui::Stroke::new(1.1, color),
        )]
    }
}

pub(crate) fn presence_frame(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::new().fill(super::colors(ui).hero).corner_radius(12)
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Default)]
pub(crate) struct SidebarCache {
    last: Option<(u64, Summary)>,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl SidebarCache {
    // Display state only: deliberately no shortcuts, action revisions,
    // profile bits beyond the camera preference, or live radar fields.
    pub(crate) fn observe(&mut self, focused: bool, now: u64, epoch: u64, summary: Option<Summary>) {
        if focused && now != 0 && now == epoch {
            if let Some(summary) = summary { self.last = Some((epoch, summary)); }
        }
    }

    pub(crate) fn display(&self, focused: bool, epoch: u64) -> (Option<Summary>, bool) {
        (self.last.map(|(_, summary)| summary),
            focused && self.last.is_some_and(|(last, _)| last == epoch))
    }
}

#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[test]
fn quick_sidebar_blur_refocus_and_reopen_keep_only_last_seen_status() {
    let active = Summary { monitoring: MonitorState::Running, camera_on: true };
    let paused = Summary { monitoring: MonitorState::Paused, camera_on: false };
    let mut cache = SidebarCache::default();
    assert_eq!(cache.display(false, 0), (None, false));
    cache.observe(true, 1, 1, Some(active));
    assert_eq!(cache.display(true, 1), (Some(active), true));
    cache.observe(false, 2, 2, Some(paused));
    assert_eq!(cache.display(false, 2), (Some(active), false));
    cache.observe(true, 3, 1, Some(paused));
    assert_eq!(cache.display(true, 3), (Some(active), false));
    cache.observe(true, 3, 3, Some(paused));
    assert_eq!(cache.display(true, 3), (Some(paused), true));
    assert_eq!(SidebarCache::default().display(true, 1), (None, false));
    assert!(serde_json::from_value::<Summary>(serde_json::json!({
        "monitoring":"running","camera_on":true,"revision":[1,2,3],"radar_frame":52
    })).is_err());
}

#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[test]
fn quick_presence_button_does_not_displace_preview_when_narrow_or_unfocused() {
    let render = |width: f32, focused: bool, with_controls: bool| {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO, egui::vec2(width, 720.))), ..Default::default() };
        let mut gate = egui::Rect::NOTHING;
        let mut eyebrow = egui::Rect::NOTHING;
        let mut button = None;
        let mut card = egui::Rect::NOTHING;
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                card = presence_frame(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let right = ui.available_rect_before_wrap().right();
                    eyebrow = ui.label("Presence state").rect;
                    if focused { ui.heading("Presence known"); }
                    else { ui.weak("Live detail paused while Settings is unfocused."); }
                    if with_controls {
                        button = Some(hero_controls(ui, egui::Rect::from_min_max(eyebrow.min, egui::pos2(right, eyebrow.bottom())), |_| {}));
                    }
                }).response.rect;
                gate = ui.label("Gate preview").rect;
            });
        });
        let painted = |label: &str| output.shapes.iter().any(|shape|
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label));
        if let Some(button) = button {
            assert!(card.contains_rect(button), "card {card:?} does not contain {button:?}");
            assert!(button.left() >= eyebrow.right(), "eyebrow {eyebrow:?} and button {button:?}");
            assert!(button.top() >= eyebrow.top() - 1. && button.bottom() <= eyebrow.bottom() + 2.,
                "eyebrow {eyebrow:?} and button {button:?}");
            let narrow = width < 246.;
            assert_eq!(painted("Controls"), !narrow);
            let glyph = controls_glyph(button, narrow, egui::Color32::WHITE);
            if narrow {
                assert_eq!(glyph.len(), 3);
                assert!(glyph.iter().all(|shape| matches!(shape, egui::Shape::Circle(dot) if button.contains(dot.center))));
            } else {
                assert!(matches!(&glyph[..], [egui::Shape::Path(path)]
                    if path.points.len() == 3 && path.points.iter().all(|point| button.contains(*point))));
            }
        }
        assert_eq!(painted("Presence known"), focused);
        gate.top()
    };
    for width in [200., 480., 1100.] {
        for focused in [true, false] {
            assert_eq!(render(width, focused, true), render(width, focused, false));
        }
    }
}


#[cfg(test)]
pub(crate) fn exercise_monitor_link(keyboard: bool, ctx: &egui::Context, mut draw: impl FnMut(&egui::Context) -> egui::Response) {
    let mut frame = |events| {
        let mut response = None;
        let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
            response = Some(draw(ctx));
        });
        response.unwrap()
    };
    let first = frame(Vec::new());
    assert!(!first.clicked());
    if keyboard {
        ctx.memory_mut(|memory| memory.request_focus(first.id));
        assert!(frame(vec![egui::Event::Key { key: egui::Key::Enter,
            physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]).clicked());
    } else {
        let pos = first.rect.right_center() - egui::vec2(4., 0.);
        let press = |pressed| egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(vec![egui::Event::PointerMoved(pos), press(true)]);
        assert!(frame(vec![press(false)]).clicked());
    }
}

#[test]
fn quick_presence_classic_status_text_goes_to_overview_by_pointer_and_keyboard() {
    for keyboard in [false, true] {
        let ctx = egui::Context::default();
        let profile = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new(profile.path().join("unused-agent"), profile.path().into(), true);
        let mut app = Desktop::new_inner(&ctx, paths, std::path::PathBuf::new(), false, false, true);
        app.page = Page::Monitors;
        exercise_monitor_link(keyboard, &ctx, |ctx|
            egui::CentralPanel::default().show(ctx, |ui| app.overview_monitor_link(ui)).inner);
        assert!(app.page == Page::Live);
        assert!(app.live.is_none());
        assert!(app.tray_rx.try_recv().is_err(), "navigation must not enqueue any monitoring action");
    }
}

#[cfg(all(test, windows))]
#[test]
fn hdr_quick_controls_reject_stale_generation_and_missing_focus_admission() {
    let live = Lifecycle { revision:[7;32], monitoring:None, quit:false, hdr:Some((42,true,false)) };
    assert!(live.permits([7;32], Intent::Hdr{generation:42, follow:false}));
    assert!(!live.permits([7;32], Intent::Hdr{generation:41, follow:false}));
    assert!(!live.permits([7;32], Intent::Hdr{generation:42, follow:true}));
    assert!(!live.permits([6;32], Intent::Hdr{generation:42, follow:false}));
    let hidden=Lifecycle{hdr:None,..live};
    assert!(!hidden.permits([7;32], Intent::Hdr{generation:42, follow:false}));
}

#[cfg(all(test, windows))]
#[test]
fn hdr_quick_row_accepts_narrow_cjk_display_label_without_editing_any_state() {
    let ctx=egui::Context::default();
    let profile=crate::hdr_manager::QuickMenu{label:"\u{663e}\u{793a}\u{5668} OLED".into(),ready:true,
        follow:true,reason:String::new(),generation:2};
    let input=egui::RawInput{ screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(220.,300.))), ..Default::default() };
    let _=ctx.run(input,|ctx| {
        egui::CentralPanel::default().show(ctx,|ui| {
            assert_eq!(hdr_row(ui,&profile,true,Some("Ctrl+Alt+F9")),(false,false,false));
        });
    });
}
