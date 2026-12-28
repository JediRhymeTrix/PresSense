//! Render-only setup navigation and USB selection. The owner retains all checks and hardware actions.
use super::port_label;
use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Navigation { Open, Close }

pub(crate) fn open(ui: &mut egui::Ui, available: bool) -> (egui::Rect, Option<Navigation>) {
    let button = ui.add_enabled(available, egui::Button::new("Set up & validate radar"));
    (button.rect, button.clicked().then_some(Navigation::Open))
}

pub(crate) fn close(ui: &mut egui::Ui, busy: bool) -> Option<Navigation> {
    ui.add_enabled(!busy, egui::Button::new("Close setup")).clicked().then_some(Navigation::Close)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PortIntent { Select(usize), Refresh }

fn initial_selection(ports: &[String], selected: Option<usize>) -> Option<usize> {
    selected.or_else(|| (ports.len() == 1).then_some(0))
}

pub(super) fn port_selector(
    ui: &mut egui::Ui, ports: &[String], port: &str, busy: bool, simulated: bool,
) -> [Option<PortIntent>; 2] {
    ui.label(if simulated {
        "Select the simulated bridge to practice. No USB connection is needed."
    } else if cfg!(target_os = "macos") {
        "Use a direct USB data cable and approve the accessory while your Mac is unlocked."
    } else if cfg!(target_os = "linux") {
        "Use a direct USB data cable. If access is denied, your account must already have permission to open the serial device."
    } else {
        "Use a direct USB data cable. Close other serial tools and check Windows recognizes the USB device."
    });

    let before = ports.iter().position(|candidate| candidate == port);
    let mut selected = before;
    let refreshed = ui.add_enabled_ui(!busy, |ui| {
        egui::ComboBox::from_id_salt("wizard-port")
            .selected_text(before.map_or("Select an Espressif board".into(), |index| port_label(port, index)))
            .show_ui(ui, |ui| {
                for (index, port) in ports.iter().enumerate() {
                    ui.selectable_value(&mut selected, Some(index), port_label(port, index));
                }
            });
        selected = initial_selection(ports, selected);
        ui.button(if simulated { "Refresh simulated bridge" } else { "Refresh USB devices" }).clicked()
    }).inner;
    [
        selected.filter(|next| Some(*next) != before).map(PortIntent::Select),
        refreshed.then_some(PortIntent::Refresh),
    ]
}

pub(super) fn identification_help(
    ui: &mut egui::Ui, busy: bool, identified: bool, write_unresolved: bool,
    has_health: bool, has_ports: bool, manual_boot: bool,
) {
    if !busy && !identified && !write_unresolved && !has_health {
        if !has_ports {
            ui.strong("No compatible USB device found. Check the cable and refresh USB devices.");
        } else {
            ui.strong("Already running PresSense?");
            ui.label("Validate the bridge and radar to check live reports without restarting the board.");
        }
    }
    if !busy && has_ports {
        ui.label("Identify and check board enters BOOT and pauses reports. Advanced firmware recovery appears only for a supported PresSense factory layout matching the bundled version. It requires separate confirmation. Missing radar data alone does not indicate a firmware fault.");
    }
    if manual_boot && !busy && !identified {
        ui.label("If automatic BOOT entry did not work, hold BOOT, tap RESET, release BOOT, then refresh and retry.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn singleton_port_draft_selection_never_requests_a_usb_check() {
        let ctx = egui::Context::default();
        let mut effects = [None; 2];
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                effects = port_selector(ui, &["fixture".into()], "", false, false);
            });
        });
        assert_eq!(effects, [Some(PortIntent::Select(0)), None]);
        assert_eq!(initial_selection(&[], None), None);
        assert_eq!(initial_selection(&["one".into(), "two".into()], None), None);
    }

    #[test]
    fn idle_setup_navigation_does_not_open_or_close() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert_eq!(open(ui, true).1, None);
                assert_eq!(close(ui, false), None);
            });
        });
    }
}
