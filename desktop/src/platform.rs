use std::path::Path;
use std::sync::mpsc::Sender;

use eframe::egui;

pub const SUPPORTED: bool = cfg!(any(windows, target_os = "macos"));

pub fn live_supported() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
            && std::env::var("XDG_CURRENT_DESKTOP")
                .is_ok_and(|value| value.split(':').any(|name| name == "KDE"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        SUPPORTED
    }
}

#[derive(Clone, Copy)]
#[allow(dead_code)]
pub enum Action {
    Open,
    Restore,
    CameraSettings,
    InputSettings,
    Shortcut(usize),
    Input(u64, usize),
    Quit,
}

#[cfg(any(windows, target_os = "macos", test))]
#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct TrayStatus {
    monitoring: bool,
    camera_enabled: bool,
    feedback: bool,
}

#[cfg(any(windows, target_os = "macos", test))]
impl TrayStatus {
    fn pixels(self) -> Vec<u8> {
        let ring = if self.monitoring { [91, 223, 163] } else { [255, 194, 96] };
        let center = if self.camera_enabled { [255, 95, 110] } else { ring };
        let center_size = if self.feedback { 19 } else { 5 };
        let mut pixels = Vec::with_capacity(16 * 16 * 4);
        for y in -8i32..8 {
            for x in -8i32..8 {
                let distance = x * x + y * y;
                let pixel = if distance < center_size {
                    [center[0], center[1], center[2], 255]
                } else if (20..=48).contains(&distance) {
                    [ring[0], ring[1], ring[2], 255]
                } else {
                    [0; 4]
                };
                pixels.extend_from_slice(&pixel);
            }
        }
        pixels
    }

    fn description(self) -> &'static str {
        match (self.monitoring, self.camera_enabled) {
            (true, true) => "Monitoring on · Camera checks enabled",
            (true, false) => "Monitoring on · Camera checks off",
            (false, true) => "Monitoring inactive · Camera checks configured",
            (false, false) => "Monitoring inactive · Camera checks off",
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub struct Tray {
    native: tray_icon::TrayIcon,
    status: std::cell::Cell<TrayStatus>,
    pause: tray_icon::menu::CheckMenuItem,
    camera: tray_icon::menu::CheckMenuItem,
    inputs: tray_icon::menu::Submenu,
}
#[cfg(not(any(windows, target_os = "macos")))]
pub struct Tray;

impl Tray {
    #[cfg(any(windows, target_os = "macos"))]
    pub fn bind(ctx: &egui::Context, send: Sender<Action>) {
        let repaint = ctx.clone();
        tray_icon::menu::MenuEvent::set_event_handler(Some(
            move |event: tray_icon::menu::MenuEvent| {
                let action = match event.id.0.as_str() {
                    "pressense.open" => Action::Open,
                    "pressense.pause" => Action::Restore,
                    "pressense.camera" => Action::Shortcut(1),
                    "pressense.camera.settings" => Action::CameraSettings,
                    "pressense.inputs.settings" => Action::InputSettings,
                    "pressense.quit" => Action::Quit,
                    id => match crate::inputs::menu_action(id) {
                        Some((epoch, slot)) => Action::Input(epoch, slot),
                        None => return,
                    },
                };
                let _ = send.send(action);
                repaint.request_repaint();
            },
        ));
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn bind(_: &egui::Context, _: Sender<Action>) {}

    #[cfg(any(windows, target_os = "macos"))]
    pub fn open() -> Result<Self, String> {
        use tray_icon::{
            menu::{CheckMenuItem, Menu, MenuItem, Submenu},
            TrayIconBuilder,
        };
        let menu = Menu::new();
        let pause = CheckMenuItem::with_id(
            "pressense.pause",
            "Pause presence monitoring",
            true,
            false,
            None,
        );
        let camera = CheckMenuItem::with_id(
            "pressense.camera",
            "Use camera for presence checks",
            true,
            false,
            None,
        );
        let inputs = Submenu::new("Switch monitor input", false);
        menu.append_items(&[
            &MenuItem::with_id("pressense.open", "Open PresSense", true, None),
            &pause,
            &camera,
            &MenuItem::with_id("pressense.camera.settings", "Camera settings…", true, None),
            &inputs,
            &MenuItem::with_id("pressense.quit", "Quit PresSense", true, None),
        ])
        .map_err(|error| error.to_string())?;
        let status = TrayStatus::default();
        let icon = Self::icon(status)?;
        TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon(icon)
            .with_tooltip("PresSense")
            .with_icon_as_template(false)
            .build()
            .map(|native| Self {
                native,
                status: std::cell::Cell::new(status),
                pause,
                camera,
                inputs,
            })
            .map_err(|error| error.to_string())
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn set_inputs(&self, epoch: u64, routes: &crate::inputs::Targets) -> Result<(), String> {
        use tray_icon::menu::MenuItem;
        for index in (0..self.inputs.items().len()).rev() {
            self.inputs.remove_at(index);
        }
        for (slot, route) in routes.iter().enumerate().filter(|(_, route)| route.active()) {
            self.inputs.append(&MenuItem::with_id(
                format!("pressense.input.{epoch}.{slot}"),
                route.label.trim().replace('&', "&&"),
                true,
                None,
            )).map_err(|error| error.to_string())?;
        }
        let setup = if routes.iter().any(crate::inputs::Target::active) {
            "Manage input targets..."
        } else {
            "Set up monitor inputs..."
        };
        self.inputs.append(&MenuItem::with_id("pressense.inputs.settings", setup, true, None))
            .map_err(|error| error.to_string())?;
        self.inputs.set_enabled(true);
        Ok(())
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn set_inputs(&self, _: u64, _: &crate::inputs::Targets) -> Result<(), String> {
        Ok(())
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn icon(status: TrayStatus) -> Result<tray_icon::Icon, String> {
        tray_icon::Icon::from_rgba(status.pixels(), 16, 16).map_err(|error| error.to_string())
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn set_status_icon(&self, status: TrayStatus) {
        if status != self.status.get() {
            if let Ok(icon) = Self::icon(status) {
                if self.native.set_icon(Some(icon)).is_ok() {
                    self.status.set(status);
                }
            }
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn feedback(&self, active: bool) {
        self.set_status_icon(TrayStatus { feedback: active, ..self.status.get() });
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn feedback(&self, _: bool) {}

    #[cfg(any(windows, target_os = "macos"))]
    pub fn status(&self, paused: bool, camera: bool) {
        self.pause.set_checked(paused);
        self.camera.set_checked(camera);
        let status = TrayStatus {
            monitoring: !paused,
            camera_enabled: camera,
            ..self.status.get()
        };
        self.set_status_icon(status);
        let _ = self.native.set_tooltip(Some(status.description()));
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn status(&self, _: bool, _: bool) {}

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn open() -> Result<Self, String> {
        Err("The system tray integration is available on Windows and macOS.".into())
    }
}

#[cfg(windows)]
const LOGIN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(windows)]
pub fn login_enabled() -> bool {
    crate::native::command(Path::new("reg.exe"))
        .args(["query", LOGIN_KEY, "/v", "PresSenseDesktop"])
        .output()
        .is_ok_and(|out| out.status.success())
}

#[cfg(windows)]
pub fn login(enable: bool, path: &Path) -> Result<(), String> {
    let mut command = crate::native::command(Path::new("reg.exe"));
    if enable {
        let quoted = format!("\"{}\" --background", path.display());
        command.args([
            "add",
            LOGIN_KEY,
            "/v",
            "PresSenseDesktop",
            "/t",
            "REG_SZ",
            "/d",
            &quoted,
            "/f",
        ]);
    } else {
        command.args(["delete", LOGIN_KEY, "/v", "PresSenseDesktop", "/f"]);
    }
    if command.status().is_ok_and(|status| status.success()) {
        return Ok(());
    }
    Err("Windows could not change the per-user Run entry.".into())
}

#[cfg(target_os = "macos")]
fn plist() -> Option<std::path::PathBuf> {
    Some(
        directories::BaseDirs::new()?
            .home_dir()
            .join("Library/LaunchAgents/local.pressense.desktop.plist"),
    )
}

#[cfg(target_os = "macos")]
pub fn login_enabled() -> bool {
    plist().is_some_and(|path| path.is_file())
}

#[cfg(target_os = "macos")]
pub fn login(enable: bool, path: &Path) -> Result<(), String> {
    let plist = plist().ok_or("Could not resolve the user's LaunchAgents folder")?;
    if !enable {
        return match std::fs::remove_file(plist) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        };
    }
    let path = path
        .to_str()
        .ok_or("The app path must be valid UTF-8 for the LaunchAgent")?
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let xml=format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>Label</key><string>local.pressense.desktop</string><key>ProgramArguments</key><array><string>{path}</string><string>--background</string></array><key>RunAtLoad</key><true/><key>LimitLoadToSessionType</key><string>Aqua</string></dict></plist>\n");
    crate::native::save_file(&plist, xml.as_bytes())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn login_enabled() -> bool {
    false
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn login(_: bool, _: &Path) -> Result<(), String> {
    Err("Per-user login integration is available on Windows and macOS.".into())
}

#[cfg(test)]
mod tray_tests {
    use super::TrayStatus;

    #[test]
    fn icon_preserves_camera_center_through_pause_and_shortcut_feedback() {
        for (monitoring, expected) in [(false, [255, 194, 96, 255]), (true, [91, 223, 163, 255])] {
            let mut status = TrayStatus { monitoring, ..TrayStatus::default() };
            let pixels = status.pixels();
            let pixel = |x: usize, y: usize| (y * 16 + x) * 4;
            let center = pixel(8, 8);
            let ring = pixel(13, 8);
            let gap = pixel(11, 8);
            assert_eq!(&pixels[center..center + 4], &expected);
            assert_eq!(&pixels[ring..ring + 4], &expected);
            assert_eq!(&pixels[gap..gap + 4], &[0; 4]);
            assert!(status.description().contains("checks off"));
            status.camera_enabled = true;
            for feedback in [false, true] {
                status.feedback = feedback;
                let pixels = status.pixels();
                assert_eq!(&pixels[center..center + 4], &[255, 95, 110, 255]);
                assert_eq!(&pixels[ring..ring + 4], &expected);
                assert_eq!(pixels[gap + 3] == 255, feedback);
                assert!(status.description().contains(if monitoring { "checks enabled" } else { "checks configured" }));
            }
        }
    }
}
