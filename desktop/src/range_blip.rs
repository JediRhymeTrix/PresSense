use crate::telemetry::{Link, Observation, Presence};
use eframe::egui;
use std::time::Instant;

const STEPS_PER_GATE: u8 = 8;
const MAX_GATE: u8 = 8;
const MAX_DEPTH: u8 = MAX_GATE * STEPS_PER_GATE;

/// Presentation only. Neither the gate decision nor the presence engine reads this.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub(crate) struct Depth(u8);

impl TryFrom<u8> for Depth {
    type Error = &'static str;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        (value <= MAX_DEPTH).then_some(Self(value)).ok_or("Invalid radar range depth")
    }
}

impl From<Depth> for u8 {
    fn from(depth: Depth) -> Self { depth.0 }
}

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    gate: u8,
    pub(crate) until: Instant,
}

impl Sample {
    pub(crate) fn from_observation(observation: Observation, now: Instant) -> Option<Self> {
        if observation.link != Link::Tracking || observation.interrupted { return None; }
        let frame = observation.frame?;
        // Confirmed radar presence with a qualified gate. A camera-only
        // occupancy indication has no gate, and pending/away never place a dot.
        let gate = frame.gate.filter(|gate| *gate <= MAX_GATE)?;
        let until = observation.expires.filter(|until| *until > now)?;
        (frame.presence == Presence::Present).then_some(Self { gate, until })
    }
}

#[derive(Default)]
pub(crate) struct Tracker {
    last: Option<(Instant, Depth)>,
}

impl Tracker {
    pub(crate) fn update(&mut self, sample: Option<Sample>, now: Instant) -> Option<Depth> {
        let Some(sample) = sample.filter(|sample| now < sample.until) else {
            self.last = None;
            return None;
        };
        let target = sample.gate * STEPS_PER_GATE;
        let depth = match self.last {
            Some((until, previous)) if now < until => {
                // Existing freshness deadline is tied to receipt of a frame.
                // Duplicate presentations, stale deliveries and arbitrary
                // view repaints must not move the blip.
                if sample.until <= until { return Some(previous); }
                let delta = i16::from(target) - i16::from(previous.0);
                let step = delta.signum() * ((delta.abs() + 1) / 2);
                Depth((i16::from(previous.0) + step) as u8)
            }
            _ => Depth(target),
        };
        self.last = Some((sample.until, depth));
        Some(depth)
    }
}

// Absolute same-host monotonic validity, with a bounded lifetime. The
// renderer must never infer freshness from when the IPC message arrived.
const MAX_VALID_MS: u64 = 10_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Projection { depth: Depth, until_ms: u64 }

impl Projection {
    pub(crate) fn from_report(depth: Depth, tick: u64, remaining: std::time::Duration) -> Option<Self> {
        let span = remaining.as_millis().min(u128::from(MAX_VALID_MS)) as u64;
        if tick == 0 || span == 0 { return None; }
        let exact = tick.checked_add(span)?;
        // Round down only, so frequent equivalent samples can share updates.
        let aligned = exact - exact % 50;
        let until_ms = if aligned > tick { aligned } else { exact };
        Some(Self { depth, until_ms })
    }

    fn remaining(self, tick: u64) -> Option<u64> {
        let span = self.until_ms.checked_sub(tick)?;
        (tick != 0 && (1..=MAX_VALID_MS).contains(&span)).then_some(span)
    }

    pub(crate) fn valid(self, tick: u64) -> bool { self.remaining(tick).is_some() }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) fn monotonic_ms() -> u64 { crate::view_process::ticks() / 1_000 }

/// Coalesce the same absolute deadline into egui's pending repaint, not a poll.
/// Actual paints before the deadline reassert only the residual. The pinned
/// egui subtracts predicted_dt, so put it back plus the integer-QPC margin.
pub(crate) fn display(projection: Option<Projection>, tick: u64, predicted_dt: f32)
    -> (Option<Depth>, Option<std::time::Duration>)
{
    use std::time::Duration;
    let Some((projection, remaining)) = projection.and_then(|value|
        value.remaining(tick).map(|remaining| (value, remaining)))
    else { return (None, None); };
    let prediction = Duration::try_from_secs_f32(predicted_dt).unwrap_or(Duration::ZERO);
    let delay = Duration::from_millis(remaining + 2).saturating_add(prediction);
    (Some(projection.depth), Some(delay))
}

/// Existing preview stays in charge of allocating layout. Both modes paint
/// on the same fixed, explicitly non-bearing ray.
pub(crate) fn paint(ui: &egui::Ui, area: egui::Rect, depth: Option<Depth>) {
    let (center, radius) = reticle_geometry(area);
    let colors = super::colors(ui);
    let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    if radius < 3. || !ui.is_rect_visible(area) { return; }
    // Keep the scale stationary. Decoration never produces a target, even
    // when live reports stop or the camera is the sole source of evidence.
    let oled = colors.back == egui::Color32::BLACK;
    let ring = colors.mint.gamma_multiply(if oled { 0.24 } else { 0.32 });
    let guide = egui::Stroke::new(1., ring);
    if !oled {
        painter.circle_filled(center, radius, colors.blue.gamma_multiply(0.055));
    }
    for ratio in [18. / 68., 36. / 68., 54. / 68., 1.] {
        painter.circle_stroke(center, radius * ratio, guide);
    }
    for axis in [egui::vec2(radius, 0.), egui::vec2(0., radius)] {
        painter.line_segment([center - axis, center + axis], guide);
    }
    if radius >= 48. {
        for tick in 0..32 {
            let dir = egui::Vec2::angled(std::f32::consts::TAU * tick as f32 / 32.);
            let length = if tick % 4 == 0 { 7. } else { 3. };
            painter.line_segment([center + dir * (radius - length), center + dir * radius],
                egui::Stroke::new(1., colors.mint.gamma_multiply(0.55)));
        }
    }
    painter.circle_filled(center, 2.5_f32.min(radius * 0.1), colors.muted);
    let ray = egui::vec2(0.58, -0.81).normalized();
    if let Some(depth) = depth {
        let at = center + ray * radius * radial_fraction(depth);
        let core = (radius * 0.13).clamp(2.6, 5.);
        painter.line_segment([center, at], egui::Stroke::new(1.5, colors.mint.gamma_multiply(0.66)));
        if between_gates(depth) {
            let extent = (core + 2.).min(radius * 0.06);
            painter.line_segment([at - ray * extent, at + ray * extent],
                egui::Stroke::new(core * 1.4, colors.mint.gamma_multiply(0.36)));
        }
        painter.circle_filled(at, core + 3., colors.mint.gamma_multiply(0.23));
        painter.circle_filled(at, core, colors.mint);
    }
}

// Restore the fixed resting range. This is a visual gate scale, not
// a distance model or a dynamic estimate.
fn radial_fraction(depth: Depth) -> f32 {
    let x = f32::from(depth.0.min(MAX_DEPTH)) / f32::from(MAX_DEPTH);
    0.12 + 0.82 * x
}

// Real gates always land on whole steps. Only intermediate values of the
// existing finite filter get a small radial glow, not a lasting position
// offset. There is no new repaint reason or remembered motion state.
fn between_gates(depth: Depth) -> bool {
    depth.0 < MAX_DEPTH && depth.0 % STEPS_PER_GATE != 0
}

#[test]
fn radial_range_near_gates_rest_near_without_rescaling_transition() {
    for gate in 0..=2 {
        let depth = Depth(gate * STEPS_PER_GATE);
        assert!(radial_fraction(depth) <= 1. / 3.);
        assert!(!between_gates(depth));
    }
    for depth in [Depth(1), Depth(4), Depth(9), Depth(12), Depth(15)] {
        assert!(radial_fraction(depth) <= 1. / 3. && between_gates(depth));
    }
    let far = radial_fraction(Depth(MAX_DEPTH));
    assert!((0.93..0.95).contains(&far));
    assert_eq!(radial_fraction(Depth(u8::MAX)), far);
    assert!(!between_gates(Depth(MAX_DEPTH)));
    for step in 1..=MAX_DEPTH {
        assert!(radial_fraction(Depth(step)) > radial_fraction(Depth(step - 1)));
    }
}

fn reticle_geometry(area: egui::Rect) -> (egui::Pos2, f32) {
    let radius = (area.width().min(area.height()) * 0.5 - 2.).clamp(0., 77.);
    let left_room = (area.width() * 0.5 - radius - 2.).max(0.);
    (area.center() - egui::vec2(left_room.min(12.), 0.), radius)
}

/// Optional split-view mark occupies only an unused right gutter, never
/// modifying text wrap or adding a row above the existing content.
pub(crate) fn free_gutter(card_right: f32, text: egui::Rect) -> Option<egui::Rect> {
    const GAP: f32 = 10.;
    let width = (card_right - text.right() - GAP).min(104.);
    if text.height() < 38. || width < 76. { return None; }
    let left = card_right - width;
    Some(egui::Rect::from_min_max(egui::pos2(left, text.top()),
        egui::pos2(card_right, text.bottom())))
}

#[cfg(test)]
mod tests {
use super::*;
use crate::telemetry::Frame;
use std::time::Duration;

fn observation(now: Instant, gate: Option<u8>, presence: Presence) -> Observation {
    Observation {
        link: Link::Tracking,
        frame: Some(Frame { presence, gate, display_ok: true, motion: [0; 9], still: [0; 9] }),
        expires: Some(now + Duration::from_millis(400)),
        ..Default::default()
    }
}

#[test]
fn radial_range_reticle_grows_and_shifts_without_overlapping_card_text() {
    let wide = egui::Rect::from_min_size(egui::pos2(200., 0.), egui::vec2(230., 146.));
    let (center, radius) = reticle_geometry(wide);
    assert!(radius > 68.);
    assert_eq!(center.x, wide.center().x - 12.);
    let narrow_text = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(160., 50.));
    assert!(free_gutter(240., narrow_text).is_none());
    for right in [246., 274., 400.] {
        let area = free_gutter(right, narrow_text).unwrap();
        let (center, radius) = reticle_geometry(area);
        assert!(center.x - radius - 1. >= narrow_text.right() + 10.);
        assert!(area.contains_rect(egui::Rect::from_center_size(center, egui::Vec2::splat(2. * (radius + 1.)))));
    }
}

#[test]
fn radial_range_motion_advances_once_per_report_and_never_overshoots() {
    let now = Instant::now();
    let mut tracker = Tracker::default();
    let sample = |stamp, gate| Sample::from_observation(observation(stamp, Some(gate), Presence::Present), stamp);
    assert_eq!(tracker.update(sample(now, 1), now), Some(Depth(8)));
    let newer = now + Duration::from_millis(90);
    let far = sample(newer, 7);
    assert_eq!(tracker.update(far, newer), Some(Depth(32)));
    assert_eq!(tracker.update(far, newer + Duration::from_millis(10)), Some(Depth(32)));
    assert_eq!(tracker.update(sample(now, 1), newer), Some(Depth(32)));
    let nearer = newer + Duration::from_millis(90);
    assert_eq!(tracker.update(sample(nearer, 1), nearer), Some(Depth(20)));
    let resumed = nearer + Duration::from_millis(400);
    assert_eq!(tracker.update(sample(resumed, 2), resumed), Some(Depth(16)));
}

#[test]
fn radial_range_never_retains_camera_only_away_disconnected_or_expired_observations() {
    let now = Instant::now();
    let valid = observation(now, Some(6), Presence::Present);
    let mut tracker = Tracker::default();
    assert!(tracker.update(Sample::from_observation(valid, now), now).is_some());
    for invalid in [
        observation(now, None, Presence::Present),
        observation(now, Some(9), Presence::Present),
        observation(now, Some(6), Presence::Away),
        observation(now, Some(6), Presence::Pending),
        Observation { interrupted: true, ..valid },
        Observation { link: Link::Held, ..valid },
        Observation { link: Link::Stale, ..valid },
    ] {
        assert!(tracker.update(Sample::from_observation(invalid, now), now).is_none());
    }
    let stale = now + Duration::from_millis(400);
    assert!(tracker.update(Sample::from_observation(valid, now), stale).is_none());
    assert!(Sample::from_observation(valid, stale).is_none());
    let fresh = observation(stale, Some(1), Presence::Present);
    assert_eq!(tracker.update(Sample::from_observation(fresh, stale), stale), Some(Depth(8)));
}

#[test]
fn radial_range_wire_and_free_gutter_are_strictly_bounded() {
    assert!(serde_json::from_str::<Depth>("65").is_err());
    assert!(serde_json::from_str::<Depth>("-1").is_err());
    assert!(serde_json::from_str::<Depth>(r#"{"depth":10,"bearing":5}"#).is_err());
    assert_eq!(serde_json::to_string(&Depth(39)).unwrap(), "39");
    let text = egui::Rect::from_min_max(egui::pos2(20., 30.), egui::pos2(124., 80.));
    let gutter = free_gutter(220., text).unwrap();
    assert!(!gutter.intersects(text));
    assert_eq!(gutter.right(), 220.);
    assert!(free_gutter(200., text).is_none());
}

#[test]
fn radial_range_projection_rejects_wrap_and_delay_and_clears_after_quiet_expiry() {
    let window = Duration::from_millis(200);
    let projection = Projection::from_report(Depth(42), 1_000, window).unwrap();
    assert!(!projection.valid(1_200), "a same-epoch packet delivered late is already stale");
    assert!(!projection.valid(0));
    assert!(Projection::from_report(Depth(42), u64::MAX - 12, window).is_none());
    assert!(!Projection { depth: Depth(12), until_ms: u64::MAX }.valid(1_000));
    let prediction = 0.016_f32;
    let predict = Duration::try_from_secs_f32(prediction).unwrap();
    let (depth, first) = display(Some(projection), 1_015, prediction);
    assert_eq!(depth, Some(Depth(42)));
    assert_eq!(first.unwrap() - predict, Duration::from_millis(187));
    // A paint can still arrive before cutoff (another input or an early
    // callback). Its residual expires through the same deadline, even if no
    // more reports or owner clears arrive.
    let (depth, residual) = display(Some(projection), 1_198, prediction);
    assert_eq!(depth, Some(Depth(42)));
    let actual_after_prediction = residual.unwrap() - predict;
    assert_eq!(actual_after_prediction, Duration::from_millis(4));
    let next_tick = 1_198 + actual_after_prediction.as_millis() as u64;
    assert_eq!(display(Some(projection), next_tick, prediction), (None, None));
    assert_eq!(display(Some(projection), 999_000, prediction), (None, None));
    assert_eq!(display(None, 1_198, prediction), (None, None));
    assert_eq!(display(None, 999_010, prediction), (None, None));
}

}
