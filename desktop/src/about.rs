//! Presentation only. The owner saves explicit choices beside the theme marker.
//! A search may reveal the details for one visit without changing that marker.
use super::{colors, quick_access::Destination};
use crate::native::{self, Paths};
use eframe::egui::{self, vec2, Align2, Button, Stroke};

const FILE: &str = "about-expanded";
const LABEL: &str = "Updates & more";

#[derive(Default)]
pub(crate) struct About {
    expanded: bool,
    revealed: bool,
    unsaved: bool,
}

impl About {
    pub(super) fn load(paths: &Paths) -> Self {
        let expanded = native::read(&paths.root.join(FILE), 16).ok().flatten().as_deref() == Some(b"expanded");
        Self { expanded, ..Default::default() }
    }

    pub(crate) fn end_visit(&mut self) { self.revealed = false; }

    // A separate renderer has no profile write authority. Keep its state local.
    pub(crate) fn header(&mut self, ui: &mut egui::Ui, jump: Option<Destination>, owner: Option<&Paths>) -> bool {
        if let Some(target) = jump { self.revealed = target == Destination::About; }
        ui.heading(Destination::About.title());
        crate::app_update_view::information_heading(ui);
        let font = egui::TextStyle::Button.resolve(ui.style());
        let height = (font.size + 18.).max(ui.spacing().interact_size.y);
        let row = ui.add(Button::new("").frame(false).min_size(vec2(ui.available_width(), height)));
        let mut open = self.expanded || self.revealed;
        if row.clicked() {
            open = !open;
            self.revealed = false;
            if self.expanded != open || self.unsaved {
                self.expanded = open;
                if let Some(paths) = owner {
                    self.unsaved = native::profile_writer(paths).and_then(|_writer| {
                        native::save_file(&paths.root.join(FILE), if open { b"expanded" } else { b"collapsed" })
                    }).is_err();
                }
            }
        }
        row.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, true, LABEL));
        ui.ctx().accesskit_node_builder(row.id, |node| node.set_expanded(open));
        let c = colors(ui);
        let active = row.has_focus() || row.hovered();
        let painter = ui.painter();
        let stroke = if active { Stroke::new(if row.has_focus() { 2. } else { 1. }, c.mint) }
            else { Stroke::new(1., c.border) };
        painter.rect(row.rect, 8., if active || open { c.hero } else { c.control }, stroke, egui::StrokeKind::Inside);
        painter.text(row.rect.left_center() + vec2(12., 0.), Align2::LEFT_CENTER, LABEL, font, c.text);
        let center = row.rect.right_center() - vec2(18., 0.);
        let y = if open { -2.5 } else { 2.5 };
        for x in [-5., 5.] {
            painter.line_segment([center + vec2(x, -y), center + vec2(0., y)], Stroke::new(1.8, c.mint));
        }
        row.on_hover_cursor(egui::CursorIcon::PointingHand);
        if self.unsaved { ui.weak("This view choice could not be saved. It applies to this session only."); }
        open
    }
}

#[test]
fn settings_about_disclosure_has_a_keyboard_focus_stop() {
    let ctx = egui::Context::default();
    let mut about = About::default();
    let mut draw = |key: Option<egui::Key>| {
        let mut visible = false;
        let input = egui::RawInput {
            events: key.map(|key| egui::Event::Key { key, physical_key: None, pressed: true,
                repeat: false, modifiers: egui::Modifiers::NONE }).into_iter().collect(),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| visible = about.header(ui, None, None));
        });
        visible
    };
    assert!(!draw(None));
    assert!(!draw(Some(egui::Key::Tab)));
    assert!(draw(Some(egui::Key::Enter)));
    assert!(!draw(Some(egui::Key::Space)));
}
