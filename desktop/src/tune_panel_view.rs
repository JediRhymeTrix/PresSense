//! Locally editable Tune panels. The desktop owns capture, validation, Apply and navigation.
use super::{card, colors, muted};
use crate::tuning_model::Draft;
use eframe::egui::{self, Frame, RichText};
use std::time::Duration;

pub(super) const POSTURES: [&str; 4] = ["Sit normally", "Lean back", "Step away", "Return to your seat"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FitBank { Motion, Still }

impl FitBank {
    pub(super) const fn index(self) -> usize {
        match self { Self::Motion => 0, Self::Still => 1 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Intent {
    AdjustFit { bank: FitBank, points: i32 },
    OpenCameraSettings,
    OpenEffects,
}

pub(super) fn capture_intro(
    ui: &mut egui::Ui, stage: usize, countdown: Option<(bool, Duration)>, practice: Option<bool>,
) {
    let names = POSTURES;
    Frame::new().fill(colors(ui).hero).corner_radius(11).inner_margin(14).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        if stage < names.len() {
            let label = ui.label(RichText::new(format!("Step {} of {}", stage + 1, names.len()))
                .color(colors(ui).mint));
            let right = ui.max_rect().right();
            if right - label.rect.right() >= 132. {
                let c = colors(ui);
                for i in 0..names.len() {
                    let center = egui::pos2(right - 102. + i as f32 * 30., label.rect.center().y);
                    let segment = egui::Rect::from_center_size(center, egui::vec2(24., 5.));
                    let fill = if i < stage { c.mint } else { c.border };
                    let stroke = if i == stage { egui::Stroke::new(1.5, c.mint) } else { egui::Stroke::NONE };
                    ui.painter().rect(segment, 3., fill, stroke, egui::StrokeKind::Inside);
                }
            }
        }
        ui.heading(names.get(stage).copied().unwrap_or("Review your captures"));
        if let Some((capturing, remaining)) = countdown {
            ui.label(RichText::new(format!("{}", remaining.as_secs_f32().ceil() as u32)).size(58.).strong());
            ui.label(if capturing { "Reading the radar" } else { "Get into position" });
        }
    });
    if let Some(replay) = practice {
        muted(ui, if replay {
            "Local replay plays once from the beginning. Match labels to your recording. Gaps interrupt capture. Practice cannot authorize Apply."
        } else {
            "The synthetic room runs on its own clock. Match captures to the room signal and allow 10 seconds per capture. Practice cannot authorize Apply."
        });
    }
}

pub(super) fn capture_row(
    ui: &mut egui::Ui, label: &str, count: usize, retained: Option<usize>, previous_session: bool,
) {
    let session = if previous_session { " · previous session" } else { "" };
    let text = if let Some(retained) = retained {
        format!("{label} · {retained} reports kept until retry succeeds{session}")
    } else {
        format!("{label} · {count} reports{session}")
    };
    let column = (ui.available_width() - 80.).min(244.);
    let row = ui.label(text);
    if ui.layout().is_horizontal() && row.rect.width() < column {
        ui.add_space(column - row.rect.width());
    }
}

pub(super) fn fine_tune(
    ui: &mut egui::Ui, fitted: bool, offsets: [i32; 2], draft: Option<&mut Draft>,
) -> [Option<Intent>; 2] {
    let mut adjustments = [None; 2];
    card(ui, |ui| {
        ui.strong("Fine-tune presence");
        if fitted {
            muted(ui, "Higher sensitivity lowers the fitted thresholds. Watch the pinned gate match while making a change. Each slider reapplies its fitted bank and leaves disabled gates off.");
            for (bank, label) in [(FitBank::Motion, "Motion sensitivity"), (FitBank::Still, "Still sensitivity")] {
                let mut points = offsets[bank.index()];
                if ui.add(egui::Slider::new(&mut points, -15..=15).text(label)).changed() {
                    adjustments[bank.index()] = Some(Intent::AdjustFit { bank, points });
                }
            }
        } else {
            muted(ui, "Choose Compare as draft to adjust the fitted thresholds.");
        }
        if let Some(draft) = draft {
            ui.add(egui::Slider::new(&mut draft.hysteresis, 0..=30).text("Hold sensitivity"))
                .on_hover_text("Higher values let an existing presence survive weaker signals. They do not make a new arrival easier to detect.");
        }
    });
    adjustments
}

pub(super) fn draft_fields(ui: &mut egui::Ui, draft: &mut Draft) {
    ui.strong("Radar draft");
    egui::CollapsingHeader::new("Advanced timing and gate thresholds").show(ui, |ui| {
        ui.add(egui::Slider::new(&mut draft.absence, 1000..=3_600_000).logarithmic(true).text("Absence delay (ms)"));
        ui.add(egui::Slider::new(&mut draft.stale, 200..=10_000).text("Report timeout (ms)"));
        let max_return = (draft.stale - 1).min(2000);
        draft.return_delay = draft.return_delay.min(max_return);
        ui.add(egui::Slider::new(&mut draft.return_delay, 0..=max_return).text("Return debounce (ms)"));
        ui.checkbox(&mut draft.reduced_motion, "Reduce motion");
        for (bank, label) in [(&mut draft.motion, "Motion"), (&mut draft.still, "Still")] {
            ui.strong(label);
            ui.horizontal_wrapped(|ui| {
                for (gate, value) in bank.iter_mut().enumerate() {
                    ui.label(format!("{gate}"));
                    ui.add(egui::DragValue::new(value).range(0..=100).suffix("%"))
                        .on_hover_text(format!("{label}, gate {gate}"));
                }
            });
        }
    });
}

fn navigation_links(ui: &mut egui::Ui) -> [(egui::Response, Intent); 2] {
    ui.horizontal_wrapped(|ui| [
        (ui.link("Camera and presence actions"), Intent::OpenCameraSettings),
        (ui.link("Monitor animation preview"), Intent::OpenEffects),
    ]).inner
}

pub(crate) fn navigation(ui: &mut egui::Ui) -> [Option<Intent>; 2] {
    navigation_links(ui).map(|(response, intent)| response.clicked().then_some(intent))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_copy_distinguishes_countdown_and_retained_previous_session() {
        let ctx = egui::Context::default();
        let output = ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1060., 740.))),
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                capture_intro(ui, 2, Some((false, Duration::from_millis(1900))), Some(true));
                capture_row(ui, POSTURES[2], 0, Some(22), true);
            });
        });
        for expected in ["Step 3 of 4", "Step away", "2", "Get into position",
            "Step away · 22 reports kept until retry succeeds · previous session"] {
            assert!(output.shapes.iter().any(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) => text.galley.text() == expected,
                _ => false,
            }), "missing {expected}");
        }
    }

    #[test]
    fn navigation_publishes_one_typed_page_intent_without_an_owner() {
        use egui::{Event, Modifiers, PointerButton, Pos2};
        let ctx = egui::Context::default();
        let draw = |pointer: Option<(Pos2, bool)>| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(860., 700.))),
                ..Default::default()
            };
            if let Some((pos, pressed)) = pointer {
                input.events.extend([Event::PointerMoved(pos), Event::PointerButton {
                    pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
                }]);
            }
            let mut intents = [None; 2];
            let mut centers = [Pos2::ZERO; 2];
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    for (index, (response, intent)) in navigation_links(ui).into_iter().enumerate() {
                        intents[index] = response.clicked().then_some(intent);
                        centers[index] = response.interact_rect.center();
                    }
                });
            });
            (centers, intents)
        };
        assert_eq!(draw(None).1, [None; 2]);
        let ([camera, point], _) = draw(None);
        assert_ne!(camera, point);
        assert_eq!(draw(Some((point, true))).1, [None; 2]);
        assert_eq!(draw(Some((point, false))).1, [None, Some(Intent::OpenEffects)]);
        assert_eq!(draw(None).1, [None; 2]);
    }
}
