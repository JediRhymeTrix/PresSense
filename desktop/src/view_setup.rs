//! Private Setup projection. A choice is a temporary view draft, never a Wizard action.
use super::Wizard;
use serde::{Deserialize, Serialize};

const MAX_PORTS: usize = 16;
const MAX_PORT_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Stage { Closed, ChoosePort, Checking, Writing, Identified, Validated, NeedsAttention }

impl Stage {
    fn from_wizard(wizard: &Wizard) -> Self {
        if let Some(task) = &wizard.task {
            return if task.writing { Self::Writing } else { Self::Checking };
        }
        if !wizard.open { return Self::Closed; }
        if wizard.write_unresolved || wizard.bridge_missing || wizard.health == Some(false) || wizard.manual_boot {
            return Self::NeedsAttention;
        }
        if wizard.health == Some(true) { return Self::Validated; }
        if wizard.known.is_some() { return Self::Identified; }
        Self::ChoosePort
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Closed => "Radar setup is closed",
            Self::ChoosePort => "Choose a USB device",
            Self::Checking => "Setup check in progress",
            Self::Writing => "Firmware operation in progress",
            Self::Identified => "Board identified",
            Self::Validated => "Bridge and radar validated",
            Self::NeedsAttention => "Review the result in radar setup",
        }
    }

    fn can_draft(self) -> bool { matches!(self, Self::Closed | Self::ChoosePort) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Select {
    pub listing: u64,
    pub draft_revision: u64,
    pub slot: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum CheckIntent {
    Prepare(Select),
    Confirm { selected: Select, offer: u64 },
    Use { selected: Select, witness: u64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum CheckView {
    #[default]
    StandardOnly,
    Available,
    Preparing,
    Confirm(u64),
    Checking,
    ReadyC3(u64),
    ReadyS3(u64),
    Saving,
    Saved,
    SaveNotConfirmed,
    NoFreshRadar,
    FirmwareMismatch,
    RadarWaiting,
    BoardMismatch,
    Unavailable,
    ReviewExpired,
    Inactive,
    Retiring,
    RetiringExpired,
    RetiringPreparationExpired,
    RetiringInactive,
}

impl CheckView {
    pub(crate) fn can_prepare(self) -> bool {
        matches!(self, Self::Available | Self::Unavailable | Self::NoFreshRadar | Self::SaveNotConfirmed
            | Self::ReviewExpired | Self::Inactive | Self::FirmwareMismatch | Self::RadarWaiting | Self::BoardMismatch)
    }

    pub(crate) fn unavailable_scope(self, available: bool, retired: bool, had_binding: bool) -> Self {
        if !available { return if retired { Self::StandardOnly } else { Self::Retiring }; }
        let interrupted = (had_binding && matches!(self, Self::Preparing | Self::Confirm(_) | Self::Checking
            | Self::ReadyC3(_) | Self::ReadyS3(_))) || matches!(self, Self::Inactive | Self::RetiringInactive);
        if retired {
            if interrupted { Self::Inactive } else { Self::Available }
        } else if interrupted { Self::RetiringInactive } else { Self::Retiring }
    }
}

#[cfg(test)]
#[test]
fn stopped_setup_diagnostics_require_a_new_prepare_not_an_old_confirm_or_use() {
    use CheckView::*;
    assert_eq!(Confirm(7).unavailable_scope(true, false, true), RetiringInactive);
    assert_eq!(RetiringInactive.unavailable_scope(true, true, false), Inactive);
    assert_eq!(Inactive.unavailable_scope(true, true, false), Inactive);
    assert_eq!(StandardOnly.unavailable_scope(true, true, false), Available);
    assert_eq!(Checking.unavailable_scope(false, true, true), StandardOnly);
    assert!(!RetiringExpired.can_prepare() && !RetiringInactive.can_prepare()
        && !RetiringPreparationExpired.can_prepare());
    for view in [Inactive, ReviewExpired, Unavailable, NoFreshRadar, FirmwareMismatch, RadarWaiting, BoardMismatch] {
        assert!(view.can_prepare());
        let frame = serde_json::to_vec(&view).unwrap();
        assert_eq!(serde_json::from_slice::<CheckView>(&frame).unwrap(), view);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    pub request: u64,
    pub epoch: u64,
    pub accepted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Projection {
    listing: u64,
    draft_revision: u64,
    stage: Stage,
    port_count: u8,
    selected: Option<u8>,
    more: bool,
    #[serde(default)]
    check: CheckView,
}

impl Projection {
    pub(crate) fn render(self, ui: &mut eframe::egui::Ui, enabled: bool) -> Option<Select> {
        ui.strong("Radar setup");
        ui.label(self.stage.label());
        if self.port_count == 0 { ui.weak("No USB devices in the current list."); }
        let mut choice = None;
        for slot in 0..self.port_count.min(MAX_PORTS as u8) {
            let selected = Some(slot) == self.selected;
            if ui.add_enabled(enabled && self.stage.can_draft() && !selected,
                eframe::egui::Button::new(format!("USB device {}", slot + 1)).selected(selected)).clicked()
            {
                choice = Some(Select { listing: self.listing, draft_revision: self.draft_revision, slot });
            }
        }
        if self.more { ui.weak("More devices are available in radar setup."); }
        ui.weak("Choosing a device here only edits this view’s draft. Use standard radar setup for device checks.");
        choice
    }

    pub(crate) fn with_check(mut self, check: CheckView) -> Self {
        self.check = check;
        self
    }

    pub(crate) fn render_check(self, ui: &mut eframe::egui::Ui, enabled: bool) -> Option<CheckIntent> {
        let selected = self.selected.map(|slot| Select { listing: self.listing, draft_revision: self.draft_revision, slot });
        match self.check {
            CheckView::StandardOnly => {}
            CheckView::Available | CheckView::Unavailable | CheckView::NoFreshRadar | CheckView::SaveNotConfirmed
            | CheckView::ReviewExpired | CheckView::Inactive | CheckView::FirmwareMismatch
            | CheckView::RadarWaiting | CheckView::BoardMismatch => {
                if self.check == CheckView::Unavailable {
                    ui.weak("Could not complete the bridge check. No bridge was verified or saved.");
                } else if self.check == CheckView::ReviewExpired {
                    ui.weak("The review expired. Prepare a new bridge check.");
                } else if self.check == CheckView::Inactive {
                    ui.weak("The setup scope changed. Keep Settings focused and prepare a new bridge check.");
                } else if self.check == CheckView::FirmwareMismatch {
                    ui.weak("The bridge replied with a different firmware version than this package expects. No bridge was saved.");
                } else if self.check == CheckView::RadarWaiting {
                    ui.weak("The bridge replied and reported that the radar was not ready.");
                } else if self.check == CheckView::BoardMismatch {
                    ui.weak("The bridge reported a different supported board than the one selected.");
                } else if self.check == CheckView::NoFreshRadar {
                    ui.weak("The bridge replied, but no fresh radar reports were verified.");
                } else if self.check == CheckView::SaveNotConfirmed {
                    ui.weak("Bridge save was not confirmed. Check the device again before retrying.");
                }
                if ui.add_enabled(enabled && selected.is_some(), eframe::egui::Button::new("Prepare bridge check")).clicked() {
                    return selected.map(CheckIntent::Prepare);
                }
            }
            CheckView::Preparing => { ui.weak("Checking the selected USB interface and packaged firmware."); }
            CheckView::Confirm(offer) => {
                ui.label("This check reads the selected bridge and radar. It does not install firmware or change settings.");
                if ui.add_enabled(enabled && selected.is_some(), eframe::egui::Button::new("Check this bridge")).clicked() {
                    return selected.map(|selected| CheckIntent::Confirm { selected, offer });
                }
            }
            CheckView::Checking => { ui.weak("Waiting for fresh radar reports from this bridge."); }
            CheckView::ReadyC3(witness) | CheckView::ReadyS3(witness) => {
                ui.label(if matches!(self.check, CheckView::ReadyC3(_)) {
                    "ESP32-C3 bridge and fresh radar reports verified. No settings were changed."
                } else {
                    "ESP32-S3 bridge and fresh radar reports verified. No settings were changed."
                });
                if ui.add_enabled(enabled && selected.is_some(), eframe::egui::Button::new("Use this bridge")).clicked() {
                    return selected.map(|selected| CheckIntent::Use { selected, witness });
                }
            }
            CheckView::Saving => { ui.weak("Saving just the selected bridge. Monitoring will stay off."); }
            CheckView::Saved => { ui.label("Bridge saved. Start monitoring when ready."); }
            CheckView::Retiring => { ui.weak("Waiting for the previous bridge check to close. Another check cannot start yet."); }
            CheckView::RetiringPreparationExpired => { ui.weak("The review expired. Wait for preparation to close before trying again."); }
            CheckView::RetiringExpired => { ui.weak("The review expired. Wait for the bridge check to close before preparing again."); }
            CheckView::RetiringInactive => { ui.weak("The setup scope changed. Wait for the bridge check to close before preparing again."); }
        }
        None
    }
}

// This holds actual keys only inside the owner. Nothing here authorizes use of
// a device or mutates the Wizard, saved settings, validation, or approvals.
pub(crate) struct Listing {
    scope: (u64, u64), // Existing authenticated foreground (generation, focus).
    revision: [u8; 32],
    wizard_port: String,
    candidate_count: usize,
    port_keys: Vec<String>,
    view: Projection,
    retired: bool,
}

fn bounded_keys(ports: &[String]) -> impl Iterator<Item = &str> {
    ports.iter().take(MAX_PORTS).map(String::as_str)
        .filter(|key| !key.is_empty() && key.len() <= MAX_PORT_BYTES && !key.chars().any(char::is_control))
}

impl Listing {
    pub(crate) fn from_owner(
        scope: (u64, u64), listing: u64, revision: [u8; 32], wizard: &Wizard, ports: &[String],
    ) -> Option<Self> {
        if scope.0 == 0 || scope.1 == 0 || listing == 0 || wizard.port.len() > MAX_PORT_BYTES {
            return None;
        }
        let port_keys: Vec<String> = bounded_keys(ports).map(str::to_owned).collect();
        if port_keys.iter().enumerate().any(|(i, key)|
            port_keys[..i].iter().any(|known| known.eq_ignore_ascii_case(key)))
        {
            return None;
        }
        let selected = port_keys.iter().position(|port| port == &wizard.port).map(|slot| slot as u8);
        Some(Self {
            scope, revision, wizard_port: wizard.port.clone(), candidate_count: ports.len(),
            view: Projection { listing, draft_revision: 0, stage: Stage::from_wizard(wizard),
                port_count: port_keys.len() as u8, selected, more: ports.len() > MAX_PORTS, check: CheckView::StandardOnly },
            port_keys, retired: false,
        })
    }

    fn current(
        &mut self, scope: (u64, u64), revision: [u8; 32], wizard: &Wizard, ports: &[String],
    ) -> bool {
        if !self.retired && (self.scope != scope || self.revision != revision
            || self.view.stage != Stage::from_wizard(wizard) || self.wizard_port != wizard.port
            || self.candidate_count != ports.len()
            || !self.port_keys.iter().map(String::as_str).eq(bounded_keys(ports)))
        {
            self.retire();
        }
        !self.retired
    }

    pub(crate) fn retire(&mut self) {
        self.retired = true;
        self.view.selected = None;
        self.port_keys.clear();
        self.wizard_port.clear();
    }

    pub(crate) fn project(
        &mut self, scope: (u64, u64), revision: [u8; 32], wizard: &Wizard, ports: &[String],
    ) -> Option<Projection> {
        self.current(scope, revision, wizard, ports).then_some(self.view)
    }

    /// Owner-only lookup from the exact selected visible row. A command which
    /// was buffered before reselect/relist cannot borrow the new draft.
    pub(crate) fn selected_for_check(
        &mut self, scope: (u64, u64), revision: [u8; 32], shown: Select,
        wizard: &Wizard, ports: &[String],
    ) -> Option<&str> {
        if !self.current(scope, revision, wizard, ports) || !self.view.stage.can_draft()
            || self.view.listing != shown.listing || self.view.draft_revision != shown.draft_revision
            || self.view.selected != Some(shown.slot) {
            return None;
        }
        self.port_keys.get(usize::from(shown.slot)).map(String::as_str)
    }

    pub(crate) fn select(
        &mut self, scope: (u64, u64), revision: [u8; 32], selected: Select,
        wizard: &Wizard, ports: &[String],
    ) -> Option<Projection> {
        if !self.current(scope, revision, wizard, ports) || !self.view.stage.can_draft()
            || self.view.listing != selected.listing || self.view.draft_revision != selected.draft_revision
            || selected.slot >= self.view.port_count || self.view.selected == Some(selected.slot)
        {
            return None;
        }
        self.view.draft_revision = self.view.draft_revision.checked_add(1)?;
        self.view.selected = Some(selected.slot);
        Some(self.view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SCOPE: (u64, u64) = (4, 8);
    const REV: [u8; 32] = [3; 32];
    const PICK: Select = Select { listing: 6, draft_revision: 0, slot: 1 };

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    #[test]
    fn setup_wire_draft_addresses_only_a_local_slot_and_rejects_opaque_device_text() {
        use crate::view_settings::{Edit, Request};
        let request = Request { generation: SCOPE.0, focus_epoch: SCOPE.1, id: 1, expected_revision: [0; 32],
            edit: Edit::SetupDraft(PICK) };
        let mut wire = Vec::new();
        request.write(&mut wire).unwrap();
        assert_eq!(Request::read(wire.as_slice()).unwrap(), request);
        let invalid = r#"{"setup_draft":{"listing":6,"draft_revision":0,"slot":1,"device":"unexpected path"}}"#;
        assert!(serde_json::from_str::<Edit>(invalid).is_err());
        let checked = Request { edit: Edit::SetupCheck(CheckIntent::Confirm { selected: PICK, offer: 9 }),
            id: 2, ..request };
        let mut wire = Vec::new();
        checked.write(&mut wire).unwrap();
        assert_eq!(Request::read(wire.as_slice()).unwrap(), checked);
        let invalid = r#"{"setup_check":{"confirm":{"selected":{"listing":6,"draft_revision":0,"slot":1},"offer":9,"port":"COM7"}}}"#;
        assert!(serde_json::from_str::<Edit>(invalid).is_err());
    }

    #[test]
    fn check_does_not_borrow_another_row_or_a_reselected_draft() {
        let wizard = Wizard::default();
        let ports = vec!["COM7".into(), "COM8".into()];
        let mut listing = Listing::from_owner(SCOPE, 6, REV, &wizard, &ports).unwrap();
        assert!(listing.selected_for_check(SCOPE, REV, PICK, &wizard, &ports).is_none());
        assert!(listing.select(SCOPE, REV, PICK, &wizard, &ports).is_some());
        let second = Select { draft_revision: 1, ..PICK };
        assert_eq!(listing.selected_for_check(SCOPE, REV, second, &wizard, &ports), Some("COM8"));
        assert!(listing.selected_for_check(SCOPE, REV, Select { slot: 0, ..second }, &wizard, &ports).is_none());
        assert!(listing.select(SCOPE, REV, Select { slot: 0, ..second }, &wizard, &ports).is_some());
        assert!(listing.selected_for_check(SCOPE, REV, second, &wizard, &ports).is_none());
        assert_eq!(listing.selected_for_check(SCOPE, REV, Select { draft_revision: 2, slot: 0, ..second }, &wizard, &ports), Some("COM7"));
    }

    #[test]
    fn setup_choice_is_bounded_redacted_and_never_writes_wizard() {
        let mut wizard = Wizard::default();
        wizard.open = true;
        wizard.port = "COM7".into();
        let ports = vec!["COM7".into(), "private/USB/device/serial=12345678".into()];
        let mut listing = Listing::from_owner(SCOPE, 6, REV, &wizard, &ports).unwrap();
        let view = listing.project(SCOPE, REV, &wizard, &ports).unwrap();
        let serialized = serde_json::to_string(&view).unwrap();
        assert!(!serialized.contains("COM7") && !serialized.contains("private") && !serialized.contains("12345678"));
        assert!(listing.select(SCOPE, REV, Select { slot: 255, ..PICK }, &wizard, &ports).is_none());
        assert!(listing.select(SCOPE, REV, Select { listing: 5, ..PICK }, &wizard, &ports).is_none());
        let updated = listing.select(SCOPE, REV, PICK, &wizard, &ports).unwrap();
        assert_eq!(updated.selected, Some(1));
        assert_eq!(updated.draft_revision, 1);
        assert_eq!(wizard.port, "COM7");
        assert!(!wizard.busy() && wizard.health.is_none());
        assert!(listing.select(SCOPE, REV, PICK, &wizard, &ports).is_none());
    }

    #[test]
    fn changed_stage_scope_revision_or_port_order_retires_the_old_draft() {
        let mut wizard = Wizard::default();
        wizard.open = true;
        let ports = vec!["COM7".into(), "COM9".into()];
        for change in 0..6 {
            let mut listing = Listing::from_owner(SCOPE, 6, REV, &wizard, &ports).unwrap();
            let reverse = vec![ports[1].clone(), ports[0].clone()];
            if change == 2 { wizard.health = Some(true); }
            if change == 4 { listing.retire(); }
            if change == 5 { wizard.port = ports[0].clone(); }
            assert!(listing.select(
                if change == 0 { (4, 9) } else { SCOPE },
                if change == 1 { [4; 32] } else { REV },
                PICK, &wizard, if change == 3 { &reverse } else { &ports },
            ).is_none());
            wizard.health = None;
            wizard.port.clear();
            assert!(listing.project(SCOPE, REV, &wizard, &ports).is_none());
        }
    }

    #[test]
    fn validated_stage_cannot_select_and_many_ports_are_omitted() {
        let mut wizard = Wizard::default();
        wizard.open = true;
        wizard.health = Some(true);
        let ports: Vec<_> = (0..40).map(|i| format!("fixture-{i}")).collect();
        let mut listing = Listing::from_owner(SCOPE, 6, REV, &wizard, &ports).unwrap();
        let view = listing.project(SCOPE, REV, &wizard, &ports).unwrap();
        assert_eq!(view.stage, Stage::Validated);
        assert_eq!(view.port_count, 16);
        assert!(view.more);
        assert!(listing.select(SCOPE, REV, PICK, &wizard, &ports).is_none());
    }
}
