//! Shared Effects settings and synthetic display-ramp presentation.
use super::{action, card, draw_display_preview, header, muted, Page, Profile};
use eframe::egui;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Intent {
    // Synthetic ramp only: not a display command, native power action, or hardware probe.
    PreviewRamp,
}

const DEFAULT_CURVE: [u16; 5] = [0, 250, 500, 750, 1000];

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Draft {
    preset: u8,
    opacity: u8,
    fade: u16,
    intensity: u8,
    black_point: u8,
    curve: [u16; 5],
    reduced: bool,
    distance: bool,
    near: u8,
    far: u8,
    far_opacity: u8,
    debounce: u16,
}

impl Draft {
    fn valid_curve(points: &[u16; 5]) -> bool {
        points[0] == 0 && points[4] == 1000 && points.windows(2).all(|pair| pair[0] <= pair[1])
    }

    pub(super) fn from_profile(profile: &Profile) -> Option<Self> {
        let number = |key| profile.value(key).parse::<u16>().ok();
        let byte = |key| u8::try_from(number(key)?).ok();
        let curve = profile.value("effect_curve").split(',').map(|part| part.trim().parse::<u16>())
            .collect::<Result<Vec<_>, _>>().ok()?.try_into().ok()?;
        let draft = Self {
            preset: crate::effects::OPTIONS.iter().position(|(key, _)| *key == profile.value("animation"))? as u8,
            opacity: byte("opacity")?, fade: number("fade_ms")?, intensity: byte("effect_intensity")?,
            black_point: byte("effect_black_point")?, curve, reduced: profile.value("reduced_motion") == "true",
            distance: profile.value("target") == "distance", near: byte("distance_near_gate")?,
            far: byte("distance_far_gate")?, far_opacity: byte("distance_opacity")?,
            debounce: number("distance_debounce_ms")?,
        };
        draft.valid_shape().then_some(draft)
    }

    pub(crate) fn valid(self) -> bool {
        self.valid_shape() && (!self.distance || self.far_opacity <= self.opacity)
    }

    fn valid_shape(self) -> bool {
        usize::from(self.preset) < crate::effects::OPTIONS.len()
            && (1..=95).contains(&self.opacity) && self.fade <= 10_000
            && self.intensity <= 100 && self.black_point <= 35 && Self::valid_curve(&self.curve)
            && self.near < self.far && self.far <= 8 && (1..=95).contains(&self.far_opacity) && self.debounce <= 2000
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn edit(self, ui: &mut egui::Ui) -> Self {
        let mut local = Profile(crate::native::DEFAULT_PROFILE.into());
        if self.apply_values(&mut local).is_none() { return self; }
        render_controls(ui, &mut local);
        Self::from_profile(&local).unwrap_or(self)
    }

    pub(super) fn apply(self, profile: &mut Profile) -> Option<()> {
        if !self.valid() { return None; }
        self.apply_values(profile)
    }

    fn apply_values(self, profile: &mut Profile) -> Option<()> {
        let old = Self::from_profile(profile)?;
        if !self.valid_shape() { return None; }
        macro_rules! changed {
            ($field:ident, $key:literal) => {
                if self.$field != old.$field { profile.set($key, self.$field); }
            };
        }
        changed!(opacity, "opacity");
        changed!(fade, "fade_ms");
        changed!(intensity, "effect_intensity");
        changed!(black_point, "effect_black_point");
        changed!(reduced, "reduced_motion");
        changed!(near, "distance_near_gate");
        changed!(far, "distance_far_gate");
        changed!(far_opacity, "distance_opacity");
        changed!(debounce, "distance_debounce_ms");
        if self.preset != old.preset { profile.set("animation", crate::effects::OPTIONS[usize::from(self.preset)].0); }
        if self.distance != old.distance { profile.set("target", if self.distance { "distance" } else { "fixed" }); }
        if self.curve != old.curve { profile.set("effect_curve", self.curve.map(|point| point.to_string()).join(",")); }
        Some(())
    }
}

fn select_effect(profile: &mut Profile, key: &str) {
    if key != profile.value("animation") && crate::effects::OPTIONS.iter().any(|(id, _)| *id == key) {
        profile.set("animation", key);
    }
}

fn playback_step(elapsed: Duration, fade_ms: u64, index: &mut usize) -> bool {
    *index = (elapsed.as_millis().saturating_mul(20) / u128::from(fade_ms.max(1))).min(20) as usize;
    *index < 20
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) fn render_scoped_strip(ui: &mut egui::Ui, strip: &crate::effect_preview::Strip, elapsed: Duration) {
    let (index, more) = strip.step(elapsed);
    if let Some(frame) = strip.frame(index) { draw_display_preview(ui, &frame); }
    if more { ui.ctx().request_repaint_after(Duration::from_millis(33)); }
}

/// Renders effect settings into a caller-owned draft; never commits or previews.
pub(super) fn render_controls(ui: &mut egui::Ui, profile: &mut Profile) -> bool {
    let mut motion_changed = false;
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let mut animation = profile.value("animation").to_string();
            egui::ComboBox::from_id_salt("effect")
                .selected_text(&animation)
                .show_ui(ui, |ui| {
                    for &(key, label) in crate::effects::OPTIONS {
                        ui.selectable_value(&mut animation, key.into(), label);
                    }
                });
            select_effect(profile, &animation);
            let mut distance = profile.value("target") == "distance";
            if ui
                .checkbox(&mut distance, "Use distance for transition intensity")
                .changed()
            {
                profile
                    .set("target", if distance { "distance" } else { "fixed" });
            }
            let mut reduced = profile.value("reduced_motion") == "true";
            if ui.checkbox(&mut reduced, "Reduce motion").changed() {
                profile.set("reduced_motion", reduced);
                motion_changed = true;
            }
        });
        profile
            .slider(ui, "opacity", "Away opacity (%)", 1..=95);
        profile
            .slider(ui, "fade_ms", "Duration (ms)", 0..=10000);
        profile
            .slider(ui, "effect_intensity", "Effect intensity (%)", 0..=100);
        profile
            .slider(ui, "effect_black_point", "Effect black point (%)", 0..=35);
        muted(ui,"Black point controls the effect’s shading curve. The app leaves display calibration and HDR settings alone.");
        if profile.value("target") == "distance" {
            egui::CollapsingHeader::new("Distance target").show(ui, |ui| {
                let far = profile.number("distance_far_gate").clamp(1, 8);
                profile
                    .slider(ui, "distance_near_gate", "Near gate", 0..=far - 1);
                let near = profile.number("distance_near_gate").min(7);
                profile
                    .slider(ui, "distance_far_gate", "Far gate", near + 1..=8);
                profile
                    .slider(ui, "distance_opacity", "Far opacity (%)", 1..=95);
                profile.slider(
                    ui,
                    "distance_debounce_ms",
                    "Distance debounce (ms)",
                    0..=2000,
                );
            });
        }
        if profile.value("target") == "distance" && profile.number("distance_opacity") > profile.number("opacity") {
            muted(ui, "Lower Far opacity to Away opacity or below, or raise Away opacity.");
        }
        egui::CollapsingHeader::new("Custom effect curve").show(ui, |ui| {
            let current = profile
                .value("effect_curve")
                .split(',')
                .filter_map(|part| part.trim().parse::<u16>().ok())
                .collect::<Vec<_>>();
            let mut points: [u16; 5] = current.try_into().unwrap_or(DEFAULT_CURVE);
            if points[0] != 0
                || points[4] != 1000
                || points.windows(2).any(|pair| pair[0] > pair[1])
            {
                points = DEFAULT_CURVE;
            }
            let mut changed = false;
            for index in 1..4 {
                let range = points[index - 1]..=points[index + 1];
                changed |= ui
                    .add(
                        egui::Slider::new(&mut points[index], range)
                            .text(format!("{}% of transition", index * 25)),
                    )
                    .changed();
            }
            if ui.button("Reset curve").clicked() {
                points = DEFAULT_CURVE;
                changed = true;
            }
            if changed {
                profile.set(
                    "effect_curve",
                    points.map(|point| point.to_string()).join(","),
                );
            }
        });
    });
    motion_changed
}

pub(super) fn render(
    ui: &mut egui::Ui,
    profile: &mut Profile,
    frames: &[Vec<Vec<u8>>],
    playing: &mut Option<Instant>,
    index: &mut usize,
    now: Instant,
) -> Option<Intent> {
    let mut intent = None;
    header(
        ui,
        Page::Effects,
        "Build a preset and preview it on a synthetic SDR ramp.",
    );
    if render_controls(ui, profile) { *playing = None; }
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if action(ui, "Preview effect") {
                intent = Some(Intent::PreviewRamp);
            }
        });
        if let Some(start) = *playing {
            let more = playback_step(now.saturating_duration_since(start), profile.number("fade_ms"), index);
            if more {
                ui.ctx().request_repaint_after(Duration::from_millis(50));
            } else {
                *playing = None;
            }
        }
        if let Some(frame) = frames.get(*index) {
            draw_display_preview(ui, frame);
            if ui
                .add(
                    egui::Slider::new(index, 0..=20)
                        .text("Preview position")
                        .custom_formatter(|index, _| format!("{}%", index as usize * 5)),
                )
                .changed()
            {
                *playing = None;
            }
        }
    });
    intent
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inconsistent_distance_opacity_stays_in_the_draft_until_both_values_are_valid() {
        let mut profile = Profile(crate::native::DEFAULT_PROFILE.into());
        let original = profile.0.clone();
        let mut draft = Draft::from_profile(&profile).unwrap();
        draft.distance = true;
        draft.opacity = 30;
        draft.far_opacity = 60;
        assert!(!draft.valid());
        assert!(draft.apply(&mut profile).is_none());
        assert_eq!(profile.0, original);
        assert!(draft.apply_values(&mut profile).is_some());
        assert_eq!(Draft::from_profile(&profile), Some(draft));
        draft.far_opacity = 30;
        assert!(draft.valid());
        assert!(draft.apply(&mut profile).is_some());
    }

    #[test]
    fn draft_is_byte_preserving_and_changes_only_bounded_effect_fields() {
        let source = crate::native::DEFAULT_PROFILE.replace("effect_black_point=0", "effect_black_point = 0 # keep");
        let mut profile = Profile(source.clone());
        let baseline = Draft::from_profile(&profile).unwrap();
        baseline.apply(&mut profile).unwrap();
        assert_eq!(profile.0, source);
        let mut change = baseline;
        change.intensity = if baseline.intensity == 0 { 80 } else { 0 };
        change.apply(&mut profile).unwrap();
        assert_eq!(Draft::from_profile(&profile), Some(change));
        assert!(profile.0.contains("effect_black_point = 0 # keep"));
        let before = profile.0.clone();
        change.curve[2] = 1001;
        assert!(change.apply(&mut profile).is_none());
        assert_eq!(profile.0, before);
    }

    #[test]
    fn only_catalogued_effects_can_update_the_profile() {
        let mut profile = Profile(crate::native::DEFAULT_PROFILE.into());
        let key = crate::effects::OPTIONS.iter().map(|&(id, _)| id)
            .find(|id| *id != profile.value("animation")).expect("at least two presets");
        select_effect(&mut profile, key);
        assert_eq!(profile.value("animation"), key);
        select_effect(&mut profile, "not-a-real-effect");
        assert_eq!(profile.value("animation"), key);
    }

    #[test]
    fn ramp_stops_at_final_frame_without_a_followup_tick() {
        let mut index = 99;
        assert!(playback_step(Duration::ZERO, 500, &mut index));
        assert_eq!(index, 0);
        assert!(playback_step(Duration::from_millis(250), 500, &mut index));
        assert_eq!(index, 10);
        assert!(!playback_step(Duration::from_millis(500), 500, &mut index));
        assert_eq!(index, 20);
        assert!(!playback_step(Duration::MAX, 0, &mut index));
        assert_eq!(index, 20);
    }

    #[test]
    fn rendered_preview_button_emits_one_synthetic_intent_and_does_not_start_playback() {
        use egui::{Event, Modifiers, PointerButton, Pos2};
        let ctx = egui::Context::default();
        let now = Instant::now();
        let mut profile = Profile(crate::native::DEFAULT_PROFILE.into());
        let mut playing = None;
        let mut index = 0;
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
            let mut intent = None;
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    intent = render(ui, &mut profile, &[], &mut playing, &mut index, now);
                });
            });
            (output, intent)
        };
        assert_eq!(draw(None).1, None);
        let (output, idle) = draw(None);
        assert_eq!(idle, None);
        let point = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) if text.galley.text() == "Preview effect" =>
                Some(text.pos + egui::vec2(4., 5.)),
            _ => None,
        }).expect("synthetic ramp button");
        assert_eq!(draw(Some((point, true))).1, None);
        assert_eq!(draw(Some((point, false))).1, Some(Intent::PreviewRamp));
        assert_eq!(draw(None).1, None);
        assert!(playing.is_none());
    }
}
