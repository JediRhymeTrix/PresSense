//! Shared paint and layout for the desktop. All sizes are in logical points.
use super::{Appearance, Page};
use eframe::egui::{self, Color32, FontId, Frame, RichText, Stroke, Vec2};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) back: Color32,
    pub(super) panel: Color32,
    pub(super) border: Color32,
    pub(super) text: Color32,
    pub(super) muted: Color32,
    pub(super) mint: Color32,
    pub(super) amber: Color32,
    pub(super) hero: Color32,
    pub(super) control: Color32,
    pub(super) outline: Color32,
    pub(super) blue: Color32,
}

impl Appearance {
    pub(super) fn palette(self) -> Palette {
        let rgb = Color32::from_rgb;
        match self {
            Self::System | Self::Dark => Palette {
                back: rgb(12, 18, 27),
                panel: rgb(20, 29, 41),
                border: rgb(44, 60, 77),
                text: rgb(236, 244, 252),
                muted: rgb(166, 187, 207),
                mint: rgb(101, 229, 195),
                amber: rgb(255, 195, 112),
                hero: rgb(18, 49, 53),
                control: rgb(32, 46, 62),
                outline: rgb(98, 125, 147),
                blue: rgb(136, 194, 255),
            },
            Self::Light => Palette {
                back: rgb(240, 244, 248),
                panel: Color32::WHITE,
                border: rgb(207, 220, 229),
                text: rgb(20, 39, 55),
                muted: rgb(68, 91, 110),
                mint: rgb(0, 99, 83),
                amber: rgb(141, 73, 3),
                hero: rgb(220, 244, 237),
                control: rgb(242, 247, 251),
                outline: rgb(105, 127, 145),
                blue: rgb(30, 86, 163),
            },
            Self::Oled => Palette {
                back: Color32::BLACK,
                panel: rgb(8, 11, 14),
                border: rgb(43, 52, 59),
                text: rgb(211, 222, 230),
                muted: rgb(149, 167, 181),
                mint: rgb(107, 189, 166),
                amber: rgb(214, 165, 101),
                hero: rgb(8, 24, 23),
                control: rgb(15, 22, 27),
                outline: rgb(85, 106, 120),
                blue: rgb(123, 164, 203),
            },
        }
    }
}

pub(super) fn visual_palette(visuals: &egui::Visuals) -> Palette {
    if !visuals.dark_mode {
        Appearance::Light
    } else if visuals.extreme_bg_color == Color32::BLACK {
        Appearance::Oled
    } else {
        Appearance::Dark
    }.palette()
}

pub(super) fn colors(ui: &egui::Ui) -> Palette {
    visual_palette(ui.visuals())
}

pub(super) fn theme(ctx: &egui::Context, appearance: Appearance) {
    let light = appearance == Appearance::Light;
    let c = appearance.palette();
    ctx.set_theme(if light { egui::Theme::Light } else { egui::Theme::Dark });
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(10., 8.);
    style.spacing.button_padding = Vec2::new(11., 7.);
    style.spacing.interact_size.y = 30.;
    style.spacing.menu_margin = egui::Margin::same(8);
    style.spacing.icon_spacing = 6.;
    style.spacing.slider_rail_height = 6.;
    for (role, size) in [
        (egui::TextStyle::Heading, 20.),
        (egui::TextStyle::Body, 14.),
        (egui::TextStyle::Button, 14.),
        (egui::TextStyle::Small, 12.),
    ] {
        style.text_styles.insert(role, FontId::proportional(size));
    }
    let v = &mut style.visuals;
    *v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = c.back;
    v.window_fill = c.panel;
    v.window_stroke = Stroke::new(1., c.border);
    v.menu_corner_radius = 10.into();
    v.window_corner_radius = 12.into();
    v.extreme_bg_color = c.back;
    v.faint_bg_color = c.control;
    // Let links retain their own ink instead of inheriting the body color.
    v.override_text_color = None;
    v.selection.bg_fill = c.hero;
    v.selection.stroke = Stroke::new(1.5, c.mint);
    v.hyperlink_color = c.mint;
    v.warn_fg_color = c.amber;
    v.error_fg_color = if light { Color32::from_rgb(164, 37, 54) } else { Color32::from_rgb(241, 141, 146) };
    v.text_cursor.stroke.color = c.mint;
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.55 };
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = c.panel;
    // egui blends weak labels halfway towards this color.
    w.noninteractive.weak_bg_fill = if light { Color32::from_rgb(158, 178, 191) } else { c.outline };
    w.noninteractive.bg_stroke = Stroke::new(1., c.border);
    w.noninteractive.fg_stroke = Stroke::new(1., c.text);
    for (state, fill, stroke) in [
        (&mut w.inactive, c.control, Stroke::new(1., c.outline)),
        (&mut w.hovered, c.hero, Stroke::new(1., c.mint)),
        (&mut w.active, c.hero, Stroke::new(2., c.mint)),
        (&mut w.open, c.hero, Stroke::new(1.5, c.mint)),
    ] {
        state.corner_radius = 7.into();
        state.weak_bg_fill = fill;
        state.bg_fill = fill;
        state.bg_stroke = stroke;
        state.fg_stroke = Stroke::new(1.6, c.text);
        state.expansion = 0.;
    }
    w.inactive.bg_fill = c.border;
    w.active.fg_stroke.color = c.blue;
    ctx.set_style(style);
}

pub(super) const CARD_RADIUS: egui::CornerRadius = egui::CornerRadius::same(13);

pub(super) fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    let c = colors(ui);
    let margin = if ui.available_width() < 520. { 12 } else { 15 };
    Frame::new()
        .fill(c.panel)
        .corner_radius(CARD_RADIUS)
        .stroke(Stroke::new(1., c.border))
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            content(ui);
        });
}

pub(super) fn action_button<'a>(ui: &egui::Ui, text: &'a str) -> egui::Button<'a> {
    let c = colors(ui);
    let (fill, ink) = if c.back == Color32::BLACK { (c.hero, c.mint) } else { (c.mint, c.back) };
    egui::Button::new(RichText::new(text).color(ink).strong())
        .fill(fill)
        .stroke(Stroke::new(1., c.mint))
        .corner_radius(8)
}

// Explicit fills override egui's active border, so keep keyboard focus visible.
pub(super) fn outline_action(ui: &egui::Ui, response: &egui::Response) {
    if response.has_focus() || response.hovered() {
        let stroke = if response.has_focus() { 2. } else { 1. };
        ui.painter().rect_stroke(response.rect.expand(2.), 9., Stroke::new(stroke, colors(ui).mint), egui::StrokeKind::Outside);
    }
}

pub(super) fn page_title(ui: &mut egui::Ui, page: Page) {
    let c = colors(ui);
    let size = if ui.available_width() < 520. { 24. } else { 28. };
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size + 6.), egui::Sense::hover());
        ui.painter().rect_filled(rect, 10., c.hero);
        page.paint_glyph(ui, rect.center(), c.mint);
        ui.heading(RichText::new(page.label()).size(size).color(c.text));
    });
}


// Use the normal egui button for focus, hit testing and keyboard activation.
// The indicator fades on a change only. No timer or persistent frame request.
pub(super) fn tab(ui: &mut egui::Ui, page: Page, selected: bool, compact: bool, animate: bool) -> egui::Response {
    let c = colors(ui);
    let height = if compact || ui.ctx().screen_rect().height() < 550. { 32. } else { 39. };
    let response = ui.add(egui::Button::new("").frame(false)
        .min_size(Vec2::new(ui.available_width(), height)));
    response.widget_info(|| egui::WidgetInfo::selected(
        egui::WidgetType::SelectableLabel, true, selected, page.label(),
    ));
    let emphasis = if animate {
        ui.ctx().animate_bool_with_time(response.id.with("selection"), selected, 0.15)
    } else if selected { 1. } else { 0. };
    let rect = response.rect;
    let painter = ui.painter();
    let hover = if animate {
        ui.ctx().animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.09)
    } else if response.hovered() { 1. } else { 0. };
    if hover > 0. {
        painter.rect_filled(rect, 9., c.control.gamma_multiply(hover));
    }
    if emphasis > 0. {
        painter.rect_filled(rect, 9., c.hero.gamma_multiply(emphasis));
        let rail = egui::Rect::from_center_size(rect.left_center() + egui::vec2(3., 0.),
            egui::vec2(3., 18. * emphasis));
        painter.rect_filled(rail, 2., c.mint);
    }
    if response.has_focus() {
        painter.rect_stroke(rect, 9., Stroke::new(2., c.mint), egui::StrokeKind::Outside);
    }
    let ink = if selected { c.mint } else { c.text };
    let origin = rect.left_center() + Vec2::new(if compact { 18. } else { 21. }, 0.);
    page.paint_glyph(ui, origin, if selected || response.hovered() { ink } else { c.muted });
    painter.text(origin + Vec2::new(18., 0.), egui::Align2::LEFT_CENTER,
        page.navigation_label(), FontId::proportional(if compact { 13. } else { 14. }), ink);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(page.label())
}

pub(super) fn build_stamp(ui: &mut egui::Ui) {
    let stamp = egui::Label::new(RichText::new(super::build_label()).size(12.).color(colors(ui).muted));
    ui.add(if ui.layout().main_wrap() { stamp.extend() } else { stamp.wrap() });
}

// Use the same broken ring as the native window icon. The texture is shared
// across theme changes and scaled down from 3x for high-DPI displays.
pub(super) fn wordmark(ui: &mut egui::Ui) {
    let id = egui::Id::new("workspace-ring");
    let ring = ui.ctx().data(|data| data.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let rgba = crate::brand::render(96, [255; 3], false, false);
        let image = egui::ColorImage::from_rgba_unmultiplied([96; 2], &rgba);
        let texture = ui.ctx().load_texture("PresSense ring", image, egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|data| data.insert_temp(id, texture.clone()));
        texture
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.;
        ui.add(egui::Image::new((ring.id(), Vec2::splat(32.))).tint(colors(ui).mint));
        ui.label(RichText::new("PresSense").size(22.).color(colors(ui).text));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_text_and_status_contrast() {
        let luminance = |color: Color32| {
            let c = egui::Rgba::from(color);
            0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
        };
        for mode in [Appearance::Light, Appearance::Dark, Appearance::Oled] {
            let c = mode.palette();
            for ink in [c.text, c.muted, c.mint, c.amber, c.blue] {
                for surface in [c.back, c.panel, c.control, c.hero] {
                    let (x, y) = (luminance(ink), luminance(surface));
                    assert!((x.max(y) + 0.05) / (x.min(y) + 0.05) >= 4.5, "{mode:?} {ink:?} on {surface:?}");
                }
            }
        }
    }

    #[test]
    fn workspace_navigation_and_actions_fit_the_smallest_window_and_high_dpi() {
        use super::super::{Desktop, Observation, Paths};
        for (width, height, scale, mode) in [
            (480., 450., 1., Appearance::Light),
            (480., 600., 1.5, Appearance::Oled),
            (760., 450., 1., Appearance::Dark),
            (1060., 760., 2., Appearance::System),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let paths = Paths::new(dir.path().join("no-agent"), dir.path().join("empty"), true);
            let ctx = egui::Context::default();
            let mut app = Desktop::new_inner(&ctx, paths, Default::default(), false, false, true);
            app.appearance = mode;
            app.applied_appearance = mode.resolve(Some(egui::Theme::Light));
            theme(&ctx, app.applied_appearance);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, height));
            // Let egui finish the initial scroll bar fade before checking for idle work.
            for frame in 0..24 {
                let mut input = egui::RawInput {
                    screen_rect: Some(screen), time: Some(frame as f64 / 60.), ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(scale);
                let out = ctx.run(input, |ctx| {
                    app.draw_workspace(ctx, std::time::Instant::now(), true, Observation::default());
                });
                if frame < 23 { continue; }
                assert_eq!(out.pixels_per_point, scale);
                for label in Page::ALL.map(Page::navigation_label).into_iter().chain([
                    "Monitoring stopped", "Controls", "Set up radar", "Try safe demo", "Tune presence",
                ]) {
                    assert!(out.shapes.iter().any(|item| {
                        let egui::Shape::Text(text) = &item.shape else { return false; };
                        text.galley.text() == label && item.clip_rect.intersect(screen)
                            .contains_rect(text.visual_bounding_rect())
                    }), "{label} clipped at {width}x{height}, {scale}x");
                }
                assert_eq!(out.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
                    std::time::Duration::MAX, "{width}x{height} {:?}", ctx.repaint_causes());
            }
            assert!(app.live.is_none() && app.camera_task.is_none() && app.input_task.is_none());
        }
    }

    #[test]
    fn workspace_tab_transition_settles_without_an_idle_repaint() {
        for animate in [false, true] {
            let ctx = egui::Context::default();
            theme(&ctx, Appearance::Dark);
            for frame in 0..24 {
                let input = egui::RawInput { time: Some(frame as f64 / 60.), ..Default::default() };
                let out = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        tab(ui, Page::Live, frame >= 5, false, animate);
                    });
                });
                let repaint = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
                if frame == 5 { assert_eq!(repaint.is_zero(), animate); }
                if frame == 23 { assert_eq!(repaint, std::time::Duration::MAX); }
            }
        }
    }
}
