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

impl Action {
    pub fn trace_label(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Restore => "monitoring toggle",
            Self::CameraSettings => "camera settings",
            Self::InputSettings => "input settings",
            Self::Shortcut(_) => "shortcut",
            Self::Input(_, _) => "input switch",
            Self::Quit => "quit",
        }
    }
}

#[cfg(windows)]
pub(crate) const TRAY_QUEUE_MESSAGE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 0x247;

#[derive(Clone, Default)]
pub struct WindowRoute {
    trace: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<(&'static str, &'static str)>>>,
    #[cfg(windows)]
    hwnd: std::sync::Arc<std::sync::atomic::AtomicIsize>,
}

impl WindowRoute {
    pub fn note(&self, stage: &'static str, event: &'static str) {
        if let Ok(mut trace) = self.trace.lock() {
            if trace.len() == 24 { trace.pop_front(); }
            trace.push_back((stage, event));
        }
    }

    pub fn events(&self) -> Vec<(&'static str, &'static str)> {
        self.trace.lock().map(|trace| trace.iter().copied().collect()).unwrap_or_default()
    }

    pub fn bind_root(&self, cc: &eframe::CreationContext<'_>) {
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = cc.window_handle() {
                if let RawWindowHandle::Win32(win) = handle.as_raw() {
                    self.hwnd.store(win.hwnd.get(), std::sync::atomic::Ordering::Release);
                }
            }
        }
        #[cfg(not(windows))]
        let _ = cc;
    }

    pub fn clear_root(&self) {
        #[cfg(windows)]
        self.hwnd.store(0, std::sync::atomic::Ordering::Release);
    }

    pub fn dispatch(&self, ctx: &egui::Context, send: &Sender<Action>, action: Action) {
        #[cfg(windows)]
        {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.enqueue(ctx, send, action);
            }));
            if result.is_err() {
                use std::io::Write as _;
                let _ = writeln!(std::io::stderr().lock(), "PresSense native: tray enqueue callback failed");
            }
        }
        #[cfg(not(windows))]
        self.enqueue(ctx, send, action);
    }

    fn enqueue(&self, ctx: &egui::Context, send: &Sender<Action>, action: Action) {
        self.note("dispatch received", action.trace_label());
        if send.send(action).is_ok() {
            self.note("queued", action.trace_label());
            #[cfg(windows)]
            if self.wake(action) { return; }
            ctx.request_repaint_of(egui::ViewportId::ROOT);
            self.note("egui repaint requested", action.trace_label());
        } else {
            self.note("dispatch queue closed", action.trace_label());
        }
    }

    #[cfg(windows)]
    pub(crate) fn owns_window(&self, hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
        !hwnd.is_null() && self.hwnd.load(std::sync::atomic::Ordering::Acquire) == hwnd as isize
    }

    #[cfg(all(windows, debug_assertions))]
    pub fn visible(&self) -> bool { self.probe_window().1 }

    #[cfg(all(windows, debug_assertions))]
    pub fn probe_window(&self) -> (bool, bool, bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow, IsWindowVisible};
        let root = self.hwnd.load(std::sync::atomic::Ordering::Acquire)
            as windows_sys::Win32::Foundation::HWND;
        if root.is_null() { return (false, false, false); }
        // Only report booleans, never the window handle or title.
        unsafe { (IsWindow(root) != 0, IsWindowVisible(root) != 0, IsIconic(root) != 0) }
    }

    #[cfg(all(windows, debug_assertions))]
    pub(crate) fn probe_titlebar_close(&self) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
        let root = self.hwnd.load(std::sync::atomic::Ordering::Acquire) as windows_sys::Win32::Foundation::HWND;
        if root.is_null() { return false; }
        let ok = unsafe { PostMessageW(root, WM_CLOSE, 0, 0) != 0 };
        self.note(if ok { "native close posted" } else { "native close failed" }, "scratch titlebar");
        ok
    }

    #[cfg(windows)]
    pub(crate) fn prepare_hidden_exit(&self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindowAsync, SW_SHOWNOACTIVATE};
        let root = self.hwnd.load(std::sync::atomic::Ordering::Acquire) as windows_sys::Win32::Foundation::HWND;
        // Eframe consumes its close command on a frame. A hidden HWND needs to
        // become paintable after the guard passes; this show never activates it.
        let ok = !root.is_null() && unsafe { ShowWindowAsync(root, SW_SHOWNOACTIVATE) != 0 };
        self.note(if ok { "nonactivating close frame requested" } else { "nonactivating close frame failed" }, "quit");
    }

    #[cfg(windows)]
    pub(crate) fn post_tray_wake(&self, label: &'static str) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
        let root = self.hwnd.load(std::sync::atomic::Ordering::Acquire) as windows_sys::Win32::Foundation::HWND;
        let ok = !root.is_null() && unsafe { PostMessageW(root, TRAY_QUEUE_MESSAGE, 0, 0) != 0 };
        self.note(if ok { "native tray wake posted" } else { "native tray wake failed" }, label);
        ok
    }

    #[cfg(windows)]
    pub(crate) fn wake(&self, action: Action) -> bool {
        use windows_sys::Win32::{
            Graphics::Gdi::InvalidateRect,
            UI::WindowsAndMessaging::{IsIconic, IsWindowVisible, ShowWindowAsync, SW_RESTORE, SW_SHOW},
        };
        let root = self.hwnd.load(std::sync::atomic::Ordering::Acquire) as windows_sys::Win32::Foundation::HWND;
        if root.is_null() { self.note("native root unavailable", action.trace_label()); return false; }
        // Only target the root HWND captured from eframe. WM_CLOSE still goes through the app's close guard.
        unsafe {
            match action {
                Action::Open | Action::CameraSettings | Action::InputSettings => {
                    if IsIconic(root) != 0 {
                        let ok = ShowWindowAsync(root, SW_RESTORE) != 0;
                        self.note(if ok { "native restore posted" } else { "native restore failed" }, action.trace_label());
                    } else if IsWindowVisible(root) == 0 {
                        let ok = ShowWindowAsync(root, SW_SHOW) != 0;
                        self.note(if ok { "native show posted" } else { "native show failed" }, action.trace_label());
                    } else {
                        self.note("native window already visible", action.trace_label());
                    }
                    let ok = InvalidateRect(root, std::ptr::null(), 0) != 0;
                    self.note(if ok { "native invalidation accepted" } else { "native invalidation failed" }, action.trace_label());
                }
                Action::Quit | Action::Restore | Action::Shortcut(_) | Action::Input(_, _) => {
                    return self.post_tray_wake(action.trace_label());
                }
            }
        }
        false
    }
}

#[cfg(any(windows, target_os = "macos", test))]
#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct TrayStatus {
    monitoring: bool,
    camera_enabled: bool,
}

#[cfg(any(windows, target_os = "macos", test))]
impl TrayStatus {
    fn pixels(self) -> Vec<u8> {
        let ring = if self.monitoring { [91, 223, 163] } else { [255, 194, 96] };
        crate::brand::render(16, ring, self.camera_enabled, false)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonitoringMenu { Stopped, Paused, Running }

impl MonitoringMenu {
    pub fn from_live(live: bool, paused: bool) -> Self {
        if !live { Self::Stopped } else if paused { Self::Paused } else { Self::Running }
    }

    pub fn action(self) -> &'static str {
        match self {
            Self::Stopped => "Start monitoring",
            Self::Paused => "Resume monitoring",
            Self::Running => "Pause monitoring",
        }
    }

    fn status(self) -> &'static str {
        match self {
            Self::Stopped => "Monitoring stopped",
            Self::Paused => "Monitoring paused",
            Self::Running => "Monitoring active",
        }
    }
}

pub struct Tray {
    status:std::cell::Cell<TrayStatus>,
    feedback:std::cell::Cell<bool>,
}
impl Drop for Tray {fn drop(&mut self){crate::lab::set("tray","off");}}
impl Tray {
    pub fn bind(ctx:&egui::Context, send:Sender<Action>,route:WindowRoute){
        let repaint=ctx.clone();
        crate::lab::set("tray","off");
        static DISPATCH:std::sync::OnceLock<crate::lab::Listener>=std::sync::OnceLock::new();
        DISPATCH.get_or_init(||crate::lab::listen("menu",move |event|{
            if crate::lab::get("tray","off")!="on" { return; }
                let action = match event {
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

            route.dispatch(&repaint,&send,action);
        }));
    }
    pub fn open()->Result<Self,String>{
        if crate::lab::get("tray_error","off")=="on"{return Err("System tray unavailable.".into());}
        crate::lab::set("tray","on");
        Ok(Self{status:Default::default(),feedback:Default::default()})
    }
    pub fn set_inputs(&self, epoch: u64, routes: &crate::inputs::Targets,
        keys: &std::collections::BTreeMap<String, String>, discovery: &crate::inputs::Discovery,
    ) -> Result<(), String> {
        use crate::{inputs, shortcuts::action_label};
        let mut items=vec![];
        for (slot, route) in routes.iter().enumerate().filter(|(_, route)| route.active()) {
            items.push((
                format!("pressense.input.{epoch}.{slot}"),
                action_label(route.label.trim(), keys, inputs::BINDINGS[slot].0).replace('&', "&&"),
                !discovery.blocks_switch(route.monitor.trim()),
            ));
        }
        if cfg!(windows) {
            for (slot, route) in routes.iter().enumerate().filter(|(slot, _)| inputs::cycle_owner(routes, *slot) == Some(*slot)) {
                if let Some(label) = inputs::cycle_label(routes, slot) {
                    let id = inputs::SLOTS + slot;
                    items.push((
                        format!("pressense.cycle.{epoch}.{slot}"),
                        action_label(&label, keys, inputs::BINDINGS[id].0).replace('&', "&&"),
                        !discovery.blocks_switch(route.monitor.trim()),
                    ));
                }
            }
        }
        let setup = if routes.iter().any(crate::inputs::Target::active) {
            "Manage input targets..."
        } else {
            "Set up monitor inputs..."
        };
        items.push(("pressense.inputs.settings".to_string(),setup.to_string(),true));
        crate::lab::set("tray_inputs",&serde_json::to_string(&items).unwrap());
        Ok(())
    }


    pub fn feedback(&self, active:bool){ self.feedback.set(active); crate::lab::set("feedback",if active{"on"}else{"off"}); }
    pub fn status(&self,monitoring:MonitoringMenu,can_start:bool,camera:bool,configured:&str,keys:&std::collections::BTreeMap<String,String>){
        use crate::shortcuts::action_label;
        let status=TrayStatus{monitoring:monitoring==MonitoringMenu::Running,camera_enabled:camera};
        self.status.set(status);
        let msg=serde_json::json!([monitoring.status(),action_label(monitoring.action(),keys,"pause"),can_start||monitoring!=MonitoringMenu::Stopped,action_label("Use camera for presence checks",keys,"camera_master"),camera,configured,status.pixels()]);
        crate::lab::set("tray_status",&msg.to_string());
    }
    #[cfg(debug_assertions)]
    pub fn probe_status(&self)->(bool,bool){let s=self.status.get();(s.monitoring,s.camera_enabled)}
}
pub fn login_enabled()->bool{crate::lab::get("login","off")=="on"}
pub fn login(enable:bool,_:&Path)->Result<(),String>{
    if crate::lab::get("login_error","off")=="on"{return Err("Windows could not change the per-user Run entry.".into());}
    crate::lab::set("login",if enable{"on"}else{"off"}); Ok(())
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

#[cfg(windows)]
pub fn reopen(frame: &eframe::Frame) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };

    let Ok(handle) = frame.window_handle() else { return; };
    let RawWindowHandle::Win32(win) = handle.as_raw() else { return; };
    let window = win.hwnd.get() as windows_sys::Win32::Foundation::HWND;
    // The handle is borrowed from the existing root viewport on its event thread.
    unsafe {
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        } else if IsWindowVisible(window) == 0 {
            ShowWindow(window, SW_SHOW);
        }
        SetForegroundWindow(window);
    }
}

#[cfg(not(windows))]
pub fn reopen(_: &eframe::Frame) {}

#[cfg(test)]
mod tray_tests {
    use super::TrayStatus;

    #[test]
    fn glyph_is_a_status_ring_and_independent_camera_dot() {
        for (monitoring, ring) in [(false, [255, 194, 96, 255]), (true, [91, 223, 163, 255])] {
            for camera_enabled in [false, true] {
                let status = TrayStatus { monitoring, camera_enabled };
                let pixels = status.pixels();
                let pixel = |x: usize, y: usize| &pixels[(y * 16 + x) * 4..(y * 16 + x) * 4 + 4];
                assert_eq!(pixel(8, 3), &ring);
                assert_eq!(pixel(8, 8), if camera_enabled { &[255, 32, 46, 255] } else { &[0; 4] });
                assert_eq!(pixel(12, 9), &[0; 4]);
                assert_eq!(pixel(14, 7), &ring);
                assert_eq!(pixel(0, 0), &[0; 4]);
                assert!(status.description().contains(if monitoring { "Monitoring on" } else { "Monitoring inactive" }));
            }
        }
        assert_eq!(TrayStatus::default().pixels(), TrayStatus { monitoring: false, camera_enabled: false }.pixels());
    }
}

#[cfg(test)]
#[test]
fn monitoring_menu_separates_current_status_and_action() {
    for (live, paused, status, action) in [
        (false, false, "Monitoring stopped", "Start monitoring"),
        (false, true, "Monitoring stopped", "Start monitoring"),
        (true, true, "Monitoring paused", "Resume monitoring"),
        (true, false, "Monitoring active", "Pause monitoring"),
    ] {
        let menu = MonitoringMenu::from_live(live, paused);
        assert_eq!(menu.status(), status);
        assert_eq!(menu.action(), action);
    }
}
