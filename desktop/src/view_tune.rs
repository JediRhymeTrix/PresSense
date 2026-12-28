//! Temporary Tune controls for the authenticated foreground view. No samples,
//! verification tokens, execution, owner draft mutation, or persistence.
use crate::tuning_model::Draft;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Scope {
    pub generation: u64,
    pub focus: u64,
    pub settings_revision: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Evidence {
    Unavailable,
    SavedThresholdPreview,
    SavedLearnedPreview,
    RecordedIndependentHoldout,
}

#[derive(Clone, Copy)]
pub(crate) struct OwnerDraft<'a> {
    pub saved: &'a Draft,
    pub legacy_draft: Option<&'a Draft>,
    pub read_only_evidence: Evidence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Bank { Motion, Still }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Edit {
    Timing { absence_ms: u64, stale_ms: u64, return_ms: u64 },
    HoldSensitivity { value: u64 },
    Gate { bank: Bank, index: u8, value: u8 },
    ReducedMotion { enabled: bool },
    ResetLocal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub draft_id: u64,
    pub edit_revision: u64,
    pub edit: Edit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Values {
    pub absence_ms: u64,
    pub stale_ms: u64,
    pub return_ms: u64,
    pub hold_sensitivity: u64,
    pub motion: [u8; 9],
    pub still: [u8; 9],
    pub reduced_motion: bool,
}

impl From<&Draft> for Values {
    fn from(draft: &Draft) -> Self {
        Self { absence_ms: draft.absence, stale_ms: draft.stale, return_ms: draft.return_delay,
            hold_sensitivity: draft.hysteresis, motion: draft.motion, still: draft.still,
            reduced_motion: draft.reduced_motion }
    }
}

impl Values {
    fn valid(self) -> bool {
        (1000..=3_600_000).contains(&self.absence_ms)
            && (200..=10_000).contains(&self.stale_ms) && self.return_ms <= 2000
            && self.return_ms < self.stale_ms && self.hold_sensitivity <= 30
            && self.motion.into_iter().chain(self.still).all(|gate| gate <= 100)
    }

    fn edited(mut self, edit: Edit, saved: Self) -> Option<Self> {
        match edit {
            Edit::Timing { absence_ms, stale_ms, return_ms } => {
                self.absence_ms = absence_ms;
                self.stale_ms = stale_ms;
                self.return_ms = return_ms;
            }
            Edit::HoldSensitivity { value } => self.hold_sensitivity = value,
            Edit::Gate { bank, index, value } => {
                let gates = match bank { Bank::Motion => &mut self.motion, Bank::Still => &mut self.still };
                *gates.get_mut(usize::from(index))? = value;
            }
            Edit::ReducedMotion { enabled } => self.reduced_motion = enabled,
            Edit::ResetLocal => self = saved,
        }
        self.valid().then_some(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Projection {
    pub draft_id: u64,
    pub edit_revision: u64,
    pub saved: Values,
    pub local: Values,
    pub legacy_draft_pending: bool,
    pub read_only_evidence: Evidence,
}

impl Projection {
    pub(crate) fn local_dirty(self) -> bool { self.saved != self.local }

    pub(crate) fn render_local(self, ui: &mut eframe::egui::Ui, enabled: bool) -> Option<Request> {
        use eframe::egui;
        let mut edit = None;
        ui.strong("Try timing and sensitivity values");
        ui.weak("This temporary draft is discarded when Settings loses focus. It does not change monitoring, save a profile, or validate your settings.");
        if self.legacy_draft_pending { ui.weak("An existing Tune draft is open separately and won't change here."); }
        ui.add_enabled_ui(enabled, |ui| {
            let mut local = self.local;
            ui.horizontal_wrapped(|ui| {
                let away = local_number(ui, self, "away", local.absence_ms, 1000..=3_600_000, "Away after ");
                let stale = local_number(ui, self, "stale", local.stale_ms, 200..=10_000, "Stale after ");
                let returning = local_number(ui, self, "return", local.return_ms, 0..=2000, "Return after ");
                if away.is_some() || stale.is_some() || returning.is_some() {
                    edit = Some(Edit::Timing { absence_ms: away.unwrap_or(local.absence_ms),
                        stale_ms: stale.unwrap_or(local.stale_ms), return_ms: returning.unwrap_or(local.return_ms) });
                }
            });
            if let Some(value) = local_number(ui, self, "hold", local.hold_sensitivity, 0..=30, "Hold sensitivity ") {
                edit = Some(Edit::HoldSensitivity { value });
            }
            if ui.checkbox(&mut local.reduced_motion, "Reduce motion in the draft").changed() {
                edit = Some(Edit::ReducedMotion { enabled: local.reduced_motion });
            }
            ui.collapsing("Per-gate sensitivity", |ui| {
                for (title, bank, gates) in [("Motion", Bank::Motion, local.motion), ("Still", Bank::Still, local.still)] {
                    ui.push_id(title, |ui| {
                        ui.label(title);
                        ui.horizontal_wrapped(|ui| {
                            for (index, value) in gates.into_iter().enumerate() {
                                if let Some(value) = local_number(ui, self, index, u64::from(value), 0..=100, &format!("{}: ", index + 1)) {
                                    edit = Some(Edit::Gate { bank, index: index as u8, value: value as u8 });
                                }
                            }
                        });
                    });
                }
            });
            if ui.add_enabled(self.local_dirty(), egui::Button::new("Reset local draft")).clicked() {
                edit = Some(Edit::ResetLocal);
            }
        });
        edit.map(|edit| Request { draft_id: self.draft_id, edit_revision: self.edit_revision, edit })
    }
}

fn local_number(ui: &mut eframe::egui::Ui, draft: Projection, field: impl std::hash::Hash,
    saved: u64, range: std::ops::RangeInclusive<u64>, label: &str) -> Option<u64>
{
    let key = ui.make_persistent_id(("temporary-tune-number", field));
    let tag = (draft.draft_id, draft.edit_revision);
    let original = ui.data(|data| data.get_temp::<((u64, u64), u64)>(key))
        .filter(|(previous, _)| *previous == tag).map(|(_, number)| number);
    let mut value = original.unwrap_or(saved);
    let response = ui.add(eframe::egui::DragValue::new(&mut value).range(range).prefix(label));
    if response.enabled() && !response.drag_stopped()
        && (response.dragged() || response.has_focus() && !response.lost_focus()) {
        ui.data_mut(|data| data.insert_temp(key, (tag, value)));
        return None;
    }
    ui.data_mut(|data| data.remove::<((u64, u64), u64)>(key));
    (response.enabled() && (response.drag_stopped() || response.lost_focus() || response.changed())
        && value != saved).then_some(value)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    pub request: u64,
    pub epoch: u64,
    pub accepted: bool,
}

pub(crate) struct Session {
    scope: Scope,
    // Compared in the owner only; the transient renderer gets no legacy unsaved values.
    legacy_seed: Option<Values>,
    view: Option<Projection>,
}

impl Session {
    pub(crate) fn new(scope: Scope, draft_id: u64, owner: OwnerDraft<'_>) -> Option<Self> {
        let saved = Values::from(owner.saved);
        if scope.generation == 0 || scope.focus == 0 || draft_id == 0 || !saved.valid() { return None; }
        let legacy_seed = owner.legacy_draft.map(Values::from);
        Some(Self { scope, legacy_seed, view: Some(Projection {
            draft_id, edit_revision: 0, saved, local: saved,
            legacy_draft_pending: legacy_seed.is_some_and(|legacy| legacy != saved),
            read_only_evidence: owner.read_only_evidence,
        }) })
    }

    pub(crate) fn retire(&mut self) {
        self.view = None;
        self.legacy_seed = None;
    }

    fn current(&mut self, scope: Scope, owner: OwnerDraft<'_>) -> Option<&mut Projection> {
        let saved = Values::from(owner.saved);
        if self.scope != scope || self.view.as_ref()?.saved != saved
            || self.legacy_seed != owner.legacy_draft.map(Values::from)
        {
            self.retire();
            return None;
        }
        let view = self.view.as_mut()?;
        // This owner-provided label is not a verdict on the local wish list.
        view.read_only_evidence = owner.read_only_evidence;
        Some(view)
    }

    pub(crate) fn project(&mut self, scope: Scope, owner: OwnerDraft<'_>) -> Option<Projection> {
        self.current(scope, owner).copied()
    }

    pub(crate) fn apply(
        &mut self, scope: Scope, owner: OwnerDraft<'_>, request: Request,
    ) -> Option<Projection> {
        let view = self.current(scope, owner)?;
        if request.draft_id != view.draft_id || request.edit_revision != view.edit_revision { return None; }
        let next = view.local.edited(request.edit, view.saved)?;
        if next == view.local { return None; }
        view.edit_revision = view.edit_revision.checked_add(1)?;
        view.local = next;
        Some(*view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SCOPE: Scope = Scope { generation: 2, focus: 3, settings_revision: [7; 32] };
    const REQUEST: Request = Request { draft_id: 4, edit_revision: 0, edit: Edit::HoldSensitivity { value: 20 } };

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    #[test]
    fn tune_wire_carries_only_a_bounded_temporary_edit() {
        use crate::view_settings::{Edit as WireEdit, Request as WireRequest};
        let packet = WireRequest { generation: 2, focus_epoch: 3, id: 4, expected_revision: [7; 32],
            edit: WireEdit::TuneDraft(REQUEST) };
        let mut wire = Vec::new();
        packet.write(&mut wire).unwrap();
        assert_eq!(WireRequest::read(wire.as_slice()).unwrap(), packet);
        let unsupported = r#"{"tune_draft":{"draft_id":4,"edit_revision":0,"edit":{"op":"capture","samples":[1,2]}}}"#;
        assert!(serde_json::from_str::<WireEdit>(unsupported).is_err());
    }

    fn fixture<'a>(saved: &'a Draft, legacy: Option<&'a Draft>) -> OwnerDraft<'a> {
        OwnerDraft { saved, legacy_draft: legacy, read_only_evidence: Evidence::SavedLearnedPreview }
    }
    #[test]
    fn edits_and_reset_are_local_and_do_not_relabel_existing_evidence() {
        let saved = Draft::load("hysteresis=12");
        let legacy = Draft::load("hysteresis=6");
        let owner = fixture(&saved, Some(&legacy));
        let mut session = Session::new(SCOPE, 4, owner).unwrap();
        let initial = session.project(SCOPE, owner).unwrap();
        assert!(!initial.local_dirty() && initial.legacy_draft_pending);
        assert_eq!(initial.local.hold_sensitivity, 12);
        let changed = session.apply(SCOPE, owner, REQUEST).unwrap();
        assert!(changed.local_dirty() && changed.legacy_draft_pending);
        assert_eq!(changed.local.hold_sensitivity, 20);
        assert_eq!(changed.saved.hold_sensitivity, 12);
        assert_eq!(changed.read_only_evidence, Evidence::SavedLearnedPreview);
        assert_eq!(saved.hysteresis, 12);
        assert_eq!(legacy.hysteresis, 6);
        assert!(session.apply(SCOPE, owner, REQUEST).is_none());
        let reset = session.apply(SCOPE, owner, Request { edit_revision: 1, edit: Edit::ResetLocal, ..REQUEST }).unwrap();
        assert!(!reset.local_dirty());
        assert_eq!(reset.edit_revision, 2);
    }

    #[test]
    fn invalid_timing_gate_range_and_wire_action_are_rejected_without_advancing() {
        let saved = Draft::load("");
        let owner = fixture(&saved, None);
        let mut session = Session::new(SCOPE, 4, owner).unwrap();
        for edit in [
            Edit::Timing { absence_ms: 999, stale_ms: 600, return_ms: 99 },
            Edit::Timing { absence_ms: 1000, stale_ms: 600, return_ms: 600 },
            Edit::Gate { bank: Bank::Still, index: 9, value: 5 },
            Edit::Gate { bank: Bank::Motion, index: 2, value: 101 },
            Edit::HoldSensitivity { value: 31 },
        ] {
            assert!(session.apply(SCOPE, owner, Request { edit, ..REQUEST }).is_none());
        }
        let view = session.project(SCOPE, owner).unwrap();
        assert_eq!(view.edit_revision, 0);
        assert!(!view.local_dirty());
        assert!(serde_json::from_str::<Edit>(r#"{"op":"apply_to_profile"}"#).is_err());
        assert!(serde_json::from_str::<Edit>(r#"{"op":"reduced_motion","enabled":true,"path":"example"}"#).is_err());
    }

    #[test]
    fn retired_scope_or_changed_owner_never_resurrects_the_local_draft() {
        let saved = Draft::load("hysteresis=12");
        let changed_saved = Draft::load("hysteresis=11");
        let legacy = Draft::load("hysteresis=6");
        let owner = fixture(&saved, None);
        for case in 0..6 {
            let mut session = Session::new(SCOPE, 4, owner).unwrap();
            let _ = session.apply(SCOPE, owner, REQUEST).unwrap();
            if case == 5 { session.retire(); }
            let mut scope = SCOPE;
            if case == 0 { scope.generation += 1; }
            if case == 1 { scope.focus += 1; }
            if case == 2 { scope.settings_revision[0] ^= 1; }
            let input = fixture(if case == 3 { &changed_saved } else { &saved },
                (case == 4).then_some(&legacy));
            assert!(session.project(scope, input).is_none());
            assert!(session.project(SCOPE, owner).is_none());
        }
    }
}
