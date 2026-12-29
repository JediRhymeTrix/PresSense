//! Pure existing camera card. Native permission, discovery, testing and
//! persistence are each executed by the Desktop owner, never this view.
use super::{colors, muted, CameraSetup};
use eframe::egui;

pub(super) struct View<'a> {
    pub jump: bool,
    pub supported: bool,
    pub permission_button: bool,
    pub busy: bool,
    pub blocker: Option<&'a str>,
    pub cameras: &'a [(String, String)],
    pub current_device: &'a str,
    pub os_idle: bool,
    pub enabled: bool,
    pub away: bool,
    pub returning: bool,
    pub away_sensitivity: u64,
    pub return_sensitivity: u64,
    pub master_label: String,
    pub away_label: String,
    pub return_label: String,
}

impl View<'_> {
    fn can_request(&self, action: CameraSetup) -> bool {
        self.supported && !self.busy && match action {
            CameraSetup::Find => true,
            CameraSetup::Permission => self.permission_button,
            CameraSetup::Test => self.blocker.is_none(),
        }
    }
}

/// This in-process view may reference the owner's camera list, not a public
/// identifier or unrestricted private wire command.
pub(super) enum Intent {
    Setup(CameraSetup),
    Device(String),
    Master(bool),
    Away(bool),
    Return(bool),
    AwaySensitivity(u64),
    ReturnSensitivity(u64),
}

pub(super) fn render(ui: &mut egui::Ui, view: View<'_>) -> Vec<Intent> {
    let heading = ui.strong("Camera presence checks");
    if view.jump { heading.scroll_to_me(Some(egui::Align::TOP)); }
    if !view.supported {
        muted(ui, "Live camera checks are available on Windows, macOS, and a signed-in KDE Plasma Wayland desktop.");
        return Vec::new();
    }
    muted(ui, "The camera stays closed between checks. Test camera shows a result and timing without a video preview.");
    if let Some(reason) = view.blocker {
        ui.label(egui::RichText::new(reason).color(colors(ui).amber));
    }
    let mut intents = Vec::new();
    ui.horizontal_wrapped(|ui| {
        let permission = if cfg!(windows) { "Open camera privacy settings" } else { "Grant camera access" };
        for (action, label) in [(CameraSetup::Find, "Find cameras"), (CameraSetup::Permission, permission),
            (CameraSetup::Test, "Test camera")]
        {
            if matches!(action, CameraSetup::Permission) && !view.permission_button { continue; }
            if ui.add_enabled(view.can_request(action), egui::Button::new(label)).clicked() {
                intents.push(Intent::Setup(action));
            }
        }
    });
    let mut choice = view.current_device;
    let title = view.cameras.iter().find(|(id, _)| id == choice)
        .map(|(_, label)| label.as_str())
        .unwrap_or(if choice.is_empty() { "Select a camera" } else { "Saved camera" });
    egui::ComboBox::from_id_salt("presence-camera").selected_text(title).show_ui(ui, |ui| {
        ui.selectable_value(&mut choice, "", "No camera");
        for (id, label) in view.cameras { ui.selectable_value(&mut choice, id.as_str(), label); }
    });
    if choice != view.current_device { intents.push(Intent::Device(choice.to_owned())); }
    let labels = [view.master_label, view.away_label, view.return_label];
    let patch = render_policy(ui, Policy {
        os_idle: view.os_idle, selected: !choice.is_empty(), enabled: view.enabled, away: view.away,
        returning: view.returning, away_sensitivity: view.away_sensitivity, return_sensitivity: view.return_sensitivity,
    }, labels, true);
    if let Some(enabled) = patch.enabled { intents.push(Intent::Master(enabled)); }
    if let Some(enabled) = patch.away { intents.push(Intent::Away(enabled)); }
    if let Some(enabled) = patch.returning { intents.push(Intent::Return(enabled)); }
    if let Some(value) = patch.away_sensitivity { intents.push(Intent::AwaySensitivity(value)); }
    if let Some(value) = patch.return_sensitivity { intents.push(Intent::ReturnSensitivity(value)); }
    ui.collapsing("Camera permissions and test tips", |ui| {
        if cfg!(windows) {
            muted(ui, "In Windows Settings > Privacy & security > Camera, check Camera access and Let desktop apps access your camera. Your organization may manage these settings.");
        } else if cfg!(target_os = "macos") {
            muted(ui, "Allow PresSense in System Settings > Privacy & Security > Camera.");
        } else {
            muted(ui, "Select a USB camera and run Test camera. Linux uses your session's existing video-device permissions. If access is denied, sign in locally and check your distribution's video ACL or group.");
        }
        muted(ui, "Pause monitoring to test in normal lighting, including while leaning back. Higher sensitivity accepts more possible detections.");
    });
    intents
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Policy {
    pub os_idle: bool,
    pub selected: bool,
    pub enabled: bool,
    pub away: bool,
    pub returning: bool,
    pub away_sensitivity: u64,
    pub return_sensitivity: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PolicyPatch {
    pub enabled: Option<bool>,
    pub away: Option<bool>,
    pub returning: Option<bool>,
    pub away_sensitivity: Option<u64>,
    pub return_sensitivity: Option<u64>,
}

impl PolicyPatch {
    pub(crate) fn valid_for(self, saved: Policy) -> bool {
        let effective_master = self.enabled.unwrap_or(saved.enabled);
        let enabling = [self.enabled, self.away, self.returning].contains(&Some(true));
        (!enabling || saved.selected && effective_master) &&
            [self.away_sensitivity, self.return_sensitivity].into_iter().flatten().all(|value| (1..=100).contains(&value))
    }
}

pub(crate) fn render_policy(ui: &mut egui::Ui, view: Policy, [master_label, away_label, return_label]: [String; 3],
    allow_activation_without_device: bool) -> PolicyPatch
{
    let mut patch = PolicyPatch::default();
    let mut master = view.enabled;
    if ui.add_enabled(allow_activation_without_device || view.selected || view.enabled,
        egui::Checkbox::new(&mut master, master_label)).changed()
    {
        patch.enabled = Some(master);
    }
    if !master {
        muted(ui, "Automatic checks are off. Test camera uses your camera once.");
    } else if view.os_idle {
        muted(ui, "Your system controls the display. Automatic camera checks need a PresSense display action.");
    } else {
        muted(ui, "Checks run before supported display changes. They never sign you in.");
    }
    for (away, mut enabled, sensitivity, label) in [
        (true, view.away, view.away_sensitivity, away_label),
        (false, view.returning, view.return_sensitivity, return_label),
    ] {
        if ui.add_enabled(master && (allow_activation_without_device || view.selected || enabled),
            egui::Checkbox::new(&mut enabled, label)).changed()
        {
            if away { patch.away = Some(enabled); } else { patch.returning = Some(enabled); }
        }
        ui.add_enabled_ui(master && enabled, |ui| {
            let mut value = sensitivity.clamp(1, 100);
            if ui.add(egui::Slider::new(&mut value, 1..=100).text("Sensitivity")).changed() {
                if away { patch.away_sensitivity = Some(value); } else { patch.return_sensitivity = Some(value); }
            }
        });
    }
    patch
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_camera_policy_refuses_activation_without_an_existing_camera_and_bounds_sensitivity() {
        let base = Policy { os_idle: true, selected: false, enabled: false, away: false, returning: false,
            away_sensitivity: 50, return_sensitivity: 50 };
        let enable = PolicyPatch { enabled: Some(true), ..Default::default() };
        assert!(!enable.valid_for(base));
        assert!(enable.valid_for(Policy { selected: true, ..base }));
        assert!(PolicyPatch { enabled: Some(false), ..Default::default() }.valid_for(base));
        assert!(!PolicyPatch { away_sensitivity: Some(101), ..Default::default() }.valid_for(base));
        assert!(!PolicyPatch { away: Some(true), ..Default::default() }.valid_for(Policy { selected: true, ..base }));
    }

    #[test]
    fn typed_camera_card_does_not_offer_busy_unsupported_or_blocked_native_actions() {
        let mut view = View { jump: false, supported: true, permission_button: true, busy: false,
            blocker: Some("Select camera"), cameras: &[], current_device: "", os_idle: true,
            enabled: false, away: false, returning: false, away_sensitivity: 25, return_sensitivity: 50,
            master_label: "Camera".into(), away_label: "Away".into(), return_label: "Return".into() };
        assert!(view.can_request(CameraSetup::Find));
        assert!(view.can_request(CameraSetup::Permission));
        assert!(!view.can_request(CameraSetup::Test));
        view.blocker = None;
        assert!(view.can_request(CameraSetup::Test));
        view.busy = true;
        assert!(!view.can_request(CameraSetup::Find));
        assert!(!view.can_request(CameraSetup::Test));
        view.busy = false;
        view.supported = false;
        assert!(!view.can_request(CameraSetup::Permission));
    }
}
