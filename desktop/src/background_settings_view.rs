//! Renders background/login choices without opening OS login settings or a tray.
use super::{muted, egui};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackgroundState {
    pub supported: bool,
    pub portable: bool,
    pub demo: bool,
    pub tray: bool,
    pub start_monitoring: bool,
    pub registered: bool,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct BackgroundIntent {
    pub tray: Option<bool>,
    pub start_monitoring: Option<bool>,
    pub registration: Option<bool>,
}

impl BackgroundState {
    pub(crate) fn can_edit_start_monitoring(self) -> bool { self.supported && !self.portable && !self.demo }
}

pub(crate) fn render_standard(ui: &mut egui::Ui, state: BackgroundState, registration_ready: bool) -> BackgroundIntent {
    render_with(ui, state, true, registration_ready)
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) fn render_scoped(ui: &mut egui::Ui, state: BackgroundState, has_tray: bool) -> BackgroundIntent {
    render_with(ui, state, has_tray, false)
}

fn render_with(ui: &mut egui::Ui, state: BackgroundState, can_edit_tray: bool, can_edit_registration: bool) -> BackgroundIntent {
    let mut edit = BackgroundIntent::default();
    ui.strong("Background & login");
    if state.demo {
        muted(ui, "System tray, login and global shortcut registration are off in simulation.");
        return edit;
    }
    let mut tray = state.tray;
    if ui.add_enabled(state.supported && can_edit_tray, egui::Checkbox::new(&mut tray,
        "Keep monitoring in the tray when I close the window")).changed()
    {
        edit.tray = Some(tray);
    }
    if state.portable {
        muted(ui, "Portable mode keeps saves in the chosen folder and disables OS login changes.");
    } else if state.supported {
        let mut start_monitoring = state.start_monitoring;
        if ui.checkbox(&mut start_monitoring, "Start monitoring on login launch").changed() {
            edit.start_monitoring = Some(start_monitoring);
        }
        if can_edit_registration {
            let label = if state.registered { "Disable launch at login" } else { "Enable launch at login" };
            if ui.button(label).clicked() { edit.registration = Some(!state.registered); }
        }
        muted(ui, "Login launch starts in your signed-in desktop session.");
    } else {
        muted(ui, "Tray and login support are available on Windows and macOS.");
    }
    if !can_edit_tray {
        muted(ui, "Open standard Settings to set up the tray.");
    } else if !can_edit_registration && !state.tray {
        muted(ui, "Closing Settings will quit PresSense after it safely restores the displays.");
    }
    edit
}

#[cfg(test)]
#[test]
fn portable_or_simulation_cannot_change_login_monitoring() {
    let state = BackgroundState { supported: true, portable: false, demo: false, tray: true,
        start_monitoring: false, registered: false };
    assert!(state.can_edit_start_monitoring());
    assert!(!BackgroundState { portable: true, ..state }.can_edit_start_monitoring());
    assert!(!BackgroundState { demo: true, ..state }.can_edit_start_monitoring());
    assert!(!BackgroundState { supported: false, ..state }.can_edit_start_monitoring());
}
