//! Navigation only. Never inspect profile values, devices or registered actions.
use super::{colors, presentation::CARD_RADIUS, quick_access::Destination as D};
use eframe::egui::{self, Align, Key, Modifiers, RichText, Stroke, Vec2};

const SECTIONS: &[D] = &[
    D::Monitoring, D::Display, D::Media, D::Power, D::Camera, D::Oled,
    D::Hdr, D::Inputs, D::Notifications, D::Shortcuts, D::Background,
    D::Developer, D::About,
];

impl D {
    pub(crate) fn title(self) -> &'static str {
        match self {
            D::About => "About",
            D::Monitoring => "Presence timing",
            D::Display => "Display",
            D::Media => "Pause media when away",
            D::Power => "Presence actions",
            D::Camera => "Camera presence checks",
            D::Oled => "OLED protection",
            D::Notifications => "Notifications",
            D::Shortcuts => "Keyboard shortcuts",
            D::Background => "Background & login",
            D::Developer => "Developer Settings",
            D::Hdr => "HDR format",
            D::Inputs => "Monitor inputs",
            D::Overview => "Presence overview",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            D::About => "App updates · Version",
            D::Monitoring => "Radar · Absence delay",
            D::Display => "Sleep · Wake · Screensaver",
            D::Media => "Playback · Resume on return",
            D::Power => "Keep awake · Lock",
            D::Camera => "Webcam · Verification",
            D::Oled => "Blackout · Playback",
            D::Hdr => "Monitors · Dolby Vision",
            D::Inputs => "Monitors · Switch source",
            D::Notifications => "Alerts · Preview",
            D::Shortcuts => "Hotkeys · Bindings",
            D::Background => "Startup · Tray",
            D::Developer => "Overview · Diagnostics",
            D::Overview => "",
        }
    }

    fn terms(self) -> &'static str {
        match self {
            D::About => "release channel check contributors credits owner documentation github source more",
            D::Monitoring => "fine tune detection thresholds motion still gates hold sensitivity return debounce report timeout",
            D::Display => "monitor os idle system windows saver software shade dimming blank groups displays usb power screen port list advanced identifiers",
            D::Media => "player music audio video play toggle absence",
            D::Power => "system display after confirmed absence auto lock while present monitoring pause resume",
            D::Camera => "use find test device privacy verify check when i step away return sensitivity",
            D::Oled => "black out idle brightness app rules dim screen protect default burn in reported only during",
            D::Hdr => "dv hdr10 playback automation rules",
            D::Inputs => "hdmi kvm displayport cycle",
            D::Notifications => "notify warning banner toast theme",
            D::Shortcuts => "keys global record shortcut",
            D::Background => "launch start close auto sign in monitoring enable disable keep window windows",
            D::Developer if cfg!(all(windows, feature = "developer-webhooks-transport")) =>
                "debug events webhooks",
            D::Developer => "debug",
            D::Overview => "",
        }
    }
}

#[derive(Default)]
pub(crate) struct Finder {
    query: String,
    matches: Vec<D>,
    selected: usize,
    focus: Option<D>,
}

impl Finder {
    pub(crate) fn clear(&mut self) {
        self.query.clear();
        self.matches.clear();
        self.selected = 0;
    }

    // Rebuild only on an edit. A renderer may receive a new set of available
    // sections without a keystroke, so apply visibility when drawing the rows.
    fn search(&mut self) {
        self.selected = 0;
        self.matches.clear();
        let query = self.query.to_ascii_lowercase();
        let words: Vec<_> = query.split(|ch: char| !ch.is_alphanumeric())
            .filter(|s| !matches!(*s, "" | "for" | "and" | "the" | "on" | "to" | "when" | "at" | "my" | "with" | "by")).collect();
        if words.is_empty() { return; }
        for &target in SECTIONS {
            let title = target.title().to_ascii_lowercase();
            let detail = target.detail().to_ascii_lowercase();
            let terms = title.split_whitespace().chain(detail.split_whitespace()).chain(target.terms().split_whitespace());
            if words.iter().all(|word| terms.clone().any(|topic| topic.starts_with(word))) {
                self.matches.push(target);
            }
        }
        self.matches.sort_by_key(|target| !target.title().to_ascii_lowercase().contains(query.trim()));
    }

    pub(crate) fn show(&mut self, ui: &mut egui::Ui, available: impl Fn(D) -> bool) -> Option<D> {
        let c = colors(ui);
        let id = ui.make_persistent_id("find-a-setting");
        let mut destination = None;
        let mut step = 0isize;
        let mut enter = false;
        let mut cancel = false;
        if !self.query.is_empty() && ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|input| {
                if input.consume_key(Modifiers::NONE, Key::ArrowDown) { step = 1; }
                if input.consume_key(Modifiers::NONE, Key::ArrowUp) { step = -1; }
                enter = input.consume_key(Modifiers::NONE, Key::Enter);
            });
        }
        let edit = ui.horizontal(|ui| {
            // Reserve the actual button widths so the row ends at the same edge as the cards.
            let label = |text: &'static str| egui::WidgetText::from(text)
                .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button);
            let sections = label("Sections");
            let clear = (!self.query.is_empty()).then(|| label("Clear search"));
            let gap = ui.spacing().item_spacing.y;
            let padding = ui.spacing().button_padding.x;
            let reserve = |text: &egui::Galley| text.size().x + 2. * padding + gap;
            let width = ui.available_width() - reserve(&sections) - clear.as_deref().map_or(0., reserve);
            let height = ui.spacing().interact_size.y.max(sections.size().y + 2. * gap);
            ui.spacing_mut().item_spacing.x = gap;
            ui.spacing_mut().interact_size.y = height;
            let widgets = &mut ui.visuals_mut().widgets;
            for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
                state.corner_radius = CARD_RADIUS;
            }
            let frame = egui::Frame::new().fill(c.panel).corner_radius(CARD_RADIUS)
                .stroke(Stroke::new(1., c.outline)).inner_margin(egui::Margin::symmetric(padding as i8, 0));
            let inner = Vec2::new(width, height) - frame.total_margin().sum();
            let field = frame.show(ui, |ui| {
                ui.set_width(inner.x);
                ui.set_height(inner.y);
                ui.spacing_mut().item_spacing.x = ui.spacing().icon_spacing;
                let (icon, _) = ui.allocate_exact_size(Vec2::splat(16.), egui::Sense::hover());
                let center = icon.center() - Vec2::splat(1.5);
                let stroke = Stroke::new(1.5, c.mint);
                ui.painter().circle_stroke(center, 5., stroke);
                ui.painter().line_segment([center + Vec2::splat(3.5), center + Vec2::splat(8.)], stroke);
                ui.add(egui::TextEdit::singleline(&mut self.query).id(id).frame(false)
                    .char_limit(80).hint_text("Find a setting")
                    .margin(0).vertical_align(Align::Center)
                    .min_size(Vec2::new(0., inner.y)).desired_width(ui.available_width()))
                    .on_hover_text("Find a setting by name or topic")
            });
            if field.inner.has_focus() {
                ui.painter().rect_stroke(field.response.rect, CARD_RADIUS, Stroke::new(2., c.mint), egui::StrokeKind::Inside);
            }
            if clear.is_some_and(|label| ui.button(label).clicked()) {
                self.clear();
                field.inner.request_focus();
            }
            ui.menu_button(sections, |ui| {
                egui::ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                    for &target in SECTIONS {
                        if available(target) && ui.button(target.title()).clicked() {
                            destination = Some(target);
                            ui.close_menu();
                        }
                    }
                });
            });
            field.inner
        }).inner;

        if edit.changed() { self.search(); }
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        if escape && (edit.has_focus() || edit.lost_focus()) {
            self.clear();
            edit.surrender_focus();
            return None;
        }
        if destination.is_none() && !self.query.is_empty() {
            let rows = self.matches.iter().copied().filter(|&d| available(d));
            let count = rows.clone().count();
            if count == 0 {
                ui.label(RichText::new("No settings found. Try another word or open Sections.").color(c.muted));
            } else {
                self.selected = (self.selected.min(count - 1) as isize + step).rem_euclid(count as isize) as usize;
                let height = (ui.available_height() * 0.42).clamp(60., 160.);
                egui::ScrollArea::vertical().id_salt("setting-results").max_height(height)
                    .auto_shrink([false, true]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.;
                        for (index, target) in rows.enumerate() {
                            let selected = index == self.selected;
                            let row = ui.horizontal(|ui| {
                                let row = ui.selectable_label(selected, target.title());
                                if ui.available_width() >= 100. {
                                    ui.add(egui::Label::new(RichText::new(target.detail()).color(c.muted)).truncate());
                                }
                                row
                            }).inner;
                            if selected && step != 0 { row.scroll_to_me(None); }
                            if row.clicked() || selected && enter { destination = Some(target); }
                            if escape && (row.has_focus() || row.lost_focus()) { cancel = true; }
                        }
                    });
            }
        }
        if cancel {
            self.clear();
            return None;
        }
        if let Some(target) = destination {
            self.clear();
            self.focus = Some(target);
            edit.surrender_focus();
        }
        destination
    }

    // Only a search jump creates a read-only focus stop. The next Tab
    // reaches the actual control, and Enter cannot toggle a setting here.
    pub(crate) fn anchor(&mut self, ui: &mut egui::Ui, jump: &mut Option<D>, target: D) {
        let arriving = *jump == Some(target);
        if arriving { *jump = None; }
        if self.focus != Some(target) {
            if arriving { ui.scroll_to_cursor(Some(Align::TOP)); }
            return;
        }
        let pos = ui.next_widget_position();
        let rect = egui::Rect::from_min_size(pos, egui::vec2(ui.available_width(), 18.));
        let stop = ui.interact(rect, ui.make_persistent_id(("setting-anchor", target.title())),
            egui::Sense::focusable_noninteractive());
        stop.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, target.title()));
        if arriving {
            stop.request_focus();
            ui.scroll_to_cursor_animation(Some(Align::TOP), egui::style::ScrollAnimation::none());
        }
        if stop.has_focus() || arriving {
            ui.painter().vline(pos.x - 3., pos.y..=pos.y + 18., Stroke::new(2., colors(ui).mint));
        } else {
            self.focus = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_find_uses_titles_and_topic_words_without_exposing_a_hidden_destination() {
        let mut finder = Finder::default();
        for &target in SECTIONS {
            finder.query = target.title().into();
            finder.search();
            assert_eq!(finder.matches.first(), Some(&target));
        }
        for (phrase, expected) in [
            ("resume media on return", D::Media), ("Dolby Vision", D::Hdr),
            ("login launch", D::Background), ("radar thresholds", D::Monitoring),
            ("hotkeys", D::Shortcuts), ("Check for updates", D::About),
            ("Keep display awake while present", D::Power), ("System Screensaver", D::Display),
            ("Only black out during reported playback", D::Oled), ("Start with Windows", D::Background),
            ("Use camera for presence checks", D::Camera), ("Resume media on return", D::Media),
        ] {
            finder.query = phrase.into();
            finder.search();
            assert_eq!(finder.matches.first(), Some(&expected), "{phrase}");
        }
        finder.query = "ca".into();
        finder.search();
        assert_eq!(finder.matches, [D::Camera]);
        finder.query = "dolby".into();
        finder.search();
        let ctx = egui::Context::default();
        let out = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(finder.show(ui, |section| section != D::Hdr).is_none());
            });
        });
        assert!(out.shapes.iter().any(|item| matches!(&item.shape, egui::Shape::Text(text)
            if text.galley.text().starts_with("No settings found"))));
    }
}
