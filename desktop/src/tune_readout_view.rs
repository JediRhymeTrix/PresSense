//! Read-only Tune evidence. The owner supplies qualified observations; the view never captures or validates hardware.
use super::{card, graph_height, muted, presence_title, Presence, Reading};
use crate::saved_posture_preview::SavedReadout;
use eframe::egui;
use std::{borrow::Cow, time::Duration};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Intent { RepaintAfter(Duration) }

pub(super) enum View {
    CompletedHoldout { passed: bool },
    Comparison(Comparison),
}

pub(super) struct Comparison {
    pub(super) fit_hint: Option<&'static str>,
    pub(super) preview_label: Cow<'static, str>,
    pub(super) report_age: Option<Duration>,
    pub(super) fitted_draft: Option<bool>,
    pub(super) learned_saved: bool,
    pub(super) saved_preview: SavedReadout,
    pub(super) lanes: [Lane; 2],
    pub(super) frame: Option<Reading>,
    pub(super) live: bool,
}

pub(super) struct Lane {
    pub(super) state: Presence,
    pub(super) reason: &'static str,
    pub(super) evidence: Option<(&'static str, usize, i16)>,
    pub(super) remaining: Option<Duration>,
}

pub(super) fn describe_saved_preview(ui: &mut egui::Ui, reading: crate::calibrated_model::Observation) {
    use crate::calibrated_model::{Phase, Pose};
    let label = |pose| match pose { Pose::Sit => "Sit", Pose::Lean => "Lean", Pose::Away => "Away", Pose::Return => "Return" };
    let state = reading.stable.map_or_else(|| match reading.phase {
        Phase::Unobserved => "Waiting for evidence",
        Phase::Occupied => "Occupied · posture unclear",
        Phase::Away => "Away",
        Phase::ReturnConfirmed => "Return confirmed",
    }, label);
    ui.strong(format!("Saved learned preview · {state}"));
    muted(ui, "Preview only, not running. Fresh reports on the last validated bridge route.");
    if let Some(pose) = reading.pending {
        if reading.remaining_ms == 0 { muted(ui, &format!("Possible {} · waiting for a fresh report", label(pose))); }
        else { muted(ui, &format!("Possible {} · {:.1}s remaining", label(pose), reading.remaining_ms as f32 / 1000.)); }
    }
    if reading.overlap { muted(ui, "Learned bands overlap. Holding the previous state."); }
}

pub(super) fn render(ui: &mut egui::Ui, view: View) -> Option<Intent> {
    let mut repaint: Option<Duration> = None;
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.;
        let view = match view {
            View::CompletedHoldout { passed } => {
                ui.strong(if passed { "Learned holdout passed" } else { "Learned holdout did not pass" });
                muted(ui, "Preview stopped after verification. Review the recorded results below.");
                return;
            }
            View::Comparison(view) => view,
        };
        ui.horizontal_wrapped(|ui| {
            if let Some(hint) = view.fit_hint { ui.strong(hint); }
            ui.strong(view.preview_label.as_ref());
            if let Some(age) = view.report_age {
                muted(ui, &format!("Engineering sample · {} ms ago", age.as_millis()));
            }
            if let Some(accepted) = view.fitted_draft {
                muted(ui, if accepted { "Fitted draft · verification accepted" } else { "Fitted draft loaded · Apply locked" });
            }
        });
        match view.saved_preview {
            SavedReadout::Preview(reading) => describe_saved_preview(ui, reading),
            SavedReadout::Unavailable(reason) => {
                ui.strong("Saved learned verdict unavailable");
                muted(ui, reason);
            }
            SavedReadout::Absent => (),
        }
        let titles = if view.learned_saved {
            muted(ui, "The readings below are legacy thresholds, not learned decisions.");
            ["Legacy reference", "Threshold draft"]
        } else { ["Saved", "Draft"] };
        ui.columns(2, |columns| {
            for ((ui, title), lane) in columns.iter_mut().zip(titles).zip(view.lanes) {
                ui.strong(format!("{title} · {}", presence_title(lane.state)));
                muted(ui, lane.reason);
                if let Some((bank, gate, margin)) = lane.evidence {
                    let evidence = if margin >= 0 { "match" } else { "below threshold" };
                    muted(ui, &format!("{bank} gate {gate} · {evidence} ({margin:+})"));
                }
                if let Some(remaining) = lane.remaining {
                    let label = if lane.state == Presence::Away { "Return debounce" } else { "Absence delay" };
                    muted(ui, &format!("{label} · {:.1}s remaining", remaining.as_secs_f32()));
                    if !remaining.is_zero() && view.live {
                        let delay = remaining.min(Duration::from_millis(250));
                        repaint = Some(repaint.map_or(delay, |previous| previous.min(delay)));
                    }
                }
            }
        });
        if let Some(frame) = view.frame { graph_height(ui, Some(frame), 55.); }
    });
    repaint.map(Intent::RepaintAfter)
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScopeSummary {
    pub learned_fields_present: bool,
    pub verification_running: bool,
    pub recorded_holdout: Option<bool>,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl ScopeSummary {
    pub(crate) fn saved_settings_label(self) -> &'static str {
        if self.learned_fields_present { "Learned settings are present. Model validity isn’t checked here." }
        else { "No saved learned settings." }
    }

    pub(crate) fn render(self, ui: &mut egui::Ui) {
        ui.label(self.saved_settings_label());
        if self.verification_running {
            ui.weak("Verification is running in the owner.");
        } else if let Some(passed) = self.recorded_holdout {
            let _ = render(ui, View::CompletedHoldout { passed });
        } else {
            ui.weak("No recorded learned holdout for this draft.");
        }
        ui.weak("Use standard Settings for capture, verification and Apply.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(view: View) -> (Vec<String>, Option<Intent>) {
        let ctx = egui::Context::default();
        let mut view = Some(view);
        let mut intent = None;
        let output = ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1060., 740.))),
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if let Some(view) = view.take() { intent = render(ui, view); }
            });
        });
        let labels = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        }).collect();
        (labels, intent)
    }

    #[test]
    fn learned_results_never_mislabel_legacy_comparison_or_request_live_repaint_offline() {
        let comparison = |live| View::Comparison(Comparison {
            fit_hint: None, preview_label: "Local replay · practice only".into(),
            report_age: None, fitted_draft: Some(false), learned_saved: true,
            saved_preview: SavedReadout::Unavailable("Waiting for a fresh verified bridge report."),
            lanes: [
                Lane { state: Presence::Present, reason: "Fixture saved threshold",
                    evidence: Some(("motion", 3, 12)), remaining: Some(Duration::from_millis(500)) },
                Lane { state: Presence::Away, reason: "Fixture draft threshold",
                    evidence: None, remaining: Some(Duration::from_millis(100)) },
            ],
            frame: None, live,
        });
        let (labels, offline) = draw(comparison(false));
        assert_eq!(offline, None);
        for expected in ["Saved learned verdict unavailable", "Legacy reference · Present",
            "Threshold draft · Away", "Fitted draft loaded · Apply locked", "motion gate 3 · match (+12)"] {
            assert!(labels.iter().any(|label| label == expected), "missing {expected}");
        }
        assert_eq!(draw(comparison(true)).1, Some(Intent::RepaintAfter(Duration::from_millis(100))));
    }

    #[cfg(windows)]
    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn scoped_summary_does_not_claim_partial_or_invalid_learned_fields_are_valid() {
        for profile in ["calibration_v1_sit=partial", "calibration_v1_timing=99999,bad,-1"] {
            let summary = ScopeSummary {
                learned_fields_present: crate::posture_holdout::has_saved_fields(profile),
                verification_running: false, recorded_holdout: None,
            };
            assert_eq!(summary.saved_settings_label(),
                "Learned settings are present. Model validity isn’t checked here.");
        }
    }

    #[test]
    fn completed_holdout_is_recorded_status_not_live_preview() {
        for passed in [false, true] {
            let (labels, intent) = draw(View::CompletedHoldout { passed });
            let expected = if passed { "Learned holdout passed" } else { "Learned holdout did not pass" };
            assert!(labels.iter().any(|label| label == expected));
            assert!(labels.iter().any(|label| label.starts_with("Preview stopped after verification.")));
            assert!(!labels.iter().any(|label| label.contains("Legacy reference")));
            assert_eq!(intent, None);
        }
    }
}
