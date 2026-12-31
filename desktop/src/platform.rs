use std::path::Path;
use std::sync::mpsc::Sender;

use eframe::egui;

pub const SUPPORTED: bool = cfg!(any(windows, target_os = "macos"));

pub fn live_supported() -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::profile_fields::plasma_wayland_session()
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
    #[cfg(windows)]
    HdrQuick { generation: u64, follow: bool },
    #[cfg(windows)]
    HdrHotkey { epoch: u64, registration: Option<(u64, i32)> },
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    RegisteredShortcut { index: usize, actor: u64, token: i32 },
    Input(u64, usize),
    Quit,
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    RendererQuitWithoutTray,
}

impl Action {
    pub fn trace_label(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Restore => "monitoring toggle",
            Self::CameraSettings => "camera settings",
            Self::InputSettings => "input settings",
            Self::Shortcut(_) => "shortcut",
            #[cfg(windows)]
            Self::HdrQuick { .. } | Self::HdrHotkey { .. } => "HDR quick action",
            #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
            Self::RegisteredShortcut { .. } => "shortcut",
            Self::Input(_, _) => "input switch",
            Self::Quit => "quit",
            #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
            Self::RendererQuitWithoutTray => "quit",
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

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub fn visible(&self) -> bool { self.probe_window().1 }

    #[cfg(all(windows, any(test, any(debug_assertions, pressense_transient))))]
    pub fn probe_window(&self) -> (bool, bool, bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow, IsWindowVisible};
        let root = self.hwnd.load(std::sync::atomic::Ordering::Acquire)
            as windows_sys::Win32::Foundation::HWND;
        if root.is_null() { return (false, false, false); }
        // Only report booleans, never the window handle or title.
        unsafe { (IsWindow(root) != 0, IsWindowVisible(root) != 0, IsIconic(root) != 0) }
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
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
                #[cfg(any(debug_assertions, pressense_transient))]
                Action::RegisteredShortcut { .. } | Action::RendererQuitWithoutTray => return self.post_tray_wake(action.trace_label()),
                Action::Quit | Action::Restore | Action::Shortcut(_) | Action::Input(_, _) | Action::HdrQuick { .. } | Action::HdrHotkey { .. } => {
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

#[cfg(any(windows, target_os = "macos"))]
pub struct Tray {
    native: tray_icon::TrayIcon,
    status: std::cell::Cell<TrayStatus>,
    monitoring_label: tray_icon::menu::MenuItem,
    pause: tray_icon::menu::MenuItem,
    camera: tray_icon::menu::CheckMenuItem,
    #[cfg(windows)]
    media: tray_icon::menu::CheckMenuItem,
    #[cfg(windows)]
    oled: tray_icon::menu::CheckMenuItem,
    #[cfg(windows)]
    hdr: (tray_icon::menu::Menu, std::cell::RefCell<Option<HdrTrayItems>>),
    inputs: tray_icon::menu::Submenu,
    feedback: std::cell::Cell<bool>,
    configured_rate: std::cell::RefCell<String>,
}
#[cfg(windows)]
struct HdrTrayItems {
    generation: u64,
    toggle: tray_icon::menu::MenuItem,
    follow: tray_icon::menu::MenuItem,
    showing_follow: bool,
}
#[cfg(not(any(windows, target_os = "macos")))]
pub struct Tray;

impl Tray {
    #[cfg(windows)]
    pub(crate) fn hdr(&self, state: Option<crate::hdr_manager::QuickMenu>, keys: &std::collections::BTreeMap<String, String>) {
        use tray_icon::menu::MenuItem;
        let (menu, items) = &self.hdr;
        let mut items = items.borrow_mut();
        if items.as_ref().is_some_and(|old| Some(old.generation) != state.as_ref().map(|hdr| hdr.generation)) {
            if let Some(old) = items.take() {
                old.toggle.set_enabled(false);
                old.follow.set_enabled(false);
                if old.showing_follow { let _ = menu.remove(&old.follow); }
                let _ = menu.remove(&old.toggle);
            }
        }
        let Some(state) = state else { return; };
        if items.is_none() {
            let toggle = MenuItem::with_id(format!("pressense.hdr.toggle.{}", state.generation), "Toggle Dolby Vision", false, None);
            let follow = MenuItem::with_id(format!("pressense.hdr.follow.{}", state.generation), "Follow HDR automation", false, None);
            if menu.insert(&toggle, 5).is_err() { return; }
            *items = Some(HdrTrayItems { generation: state.generation, toggle, follow, showing_follow:false });
        }
        let Some(active) = items.as_mut() else { return; };
        if state.follow && !active.showing_follow {
            active.showing_follow = menu.insert(&active.follow, 6).is_ok();
        } else if !state.follow && active.showing_follow {
            active.showing_follow = menu.remove(&active.follow).is_err();
        }
        let label = if state.label.is_empty() { "Toggle Dolby Vision".to_owned() }
            else { format!("Toggle Dolby Vision ({})", state.label) };
        let label = if !state.ready && !state.reason.is_empty() { format!("{label}: {}", state.reason) } else { label };
        active.toggle.set_text(crate::shortcuts::action_label(&label, keys, crate::shortcuts::HDR_KEY));
        active.toggle.set_enabled(state.ready);
        active.follow.set_enabled(state.follow);
    }
    #[cfg(windows)]
    pub fn media(&self, enabled: bool, toggle: bool, keys: &std::collections::BTreeMap<String, String>) {
        let label = crate::app::quick_access::away_media_label(toggle);
        self.media.set_text(crate::shortcuts::action_label(label, keys, crate::profile_fields::MEDIA_ENABLED));
        self.media.set_checked(enabled);
    }
    #[cfg(windows)]
    pub fn oled(&self,enabled:bool){self.oled.set_checked(enabled);}
    #[cfg(any(windows, target_os = "macos"))]
    pub fn bind(ctx: &egui::Context, send: Sender<Action>, route: WindowRoute) {
        let repaint = ctx.clone();
        #[cfg(windows)]
        {
            use tray_icon::{MouseButton, TrayIconEvent};
            let dispatch = send.clone();
            let root = route.clone();
            let context = repaint.clone();
            TrayIconEvent::set_event_handler(Some(move |event| {
                if matches!(event, TrayIconEvent::DoubleClick { button: MouseButton::Left, .. }) {
                    root.dispatch(&context, &dispatch, Action::Open);
                }
            }));
        }
        tray_icon::menu::MenuEvent::set_event_handler(Some(
            move |event: tray_icon::menu::MenuEvent| {
                let action = match event.id.0.as_str() {
                    "pressense.open" => Action::Open,
                    "pressense.pause" => Action::Restore,
                    #[cfg(windows)]
                    "pressense.media" => Action::Shortcut(crate::shortcuts::MEDIA),
                    "pressense.camera" => Action::Shortcut(1),
                    "pressense.camera.settings" => Action::CameraSettings,
                    "pressense.inputs.settings" => Action::InputSettings,
                    "pressense.quit" => Action::Quit,
                    #[cfg(windows)]
                    "pressense.oled" => Action::Shortcut(crate::shortcuts::OLED),
                    #[cfg(windows)]
                    id if id.starts_with("pressense.hdr.") => {
                        let Some((action, generation)) = id.strip_prefix("pressense.hdr.").and_then(|part| part.split_once('.')) else { return; };
                        let Ok(generation) = generation.parse::<u64>() else { return; };
                        let follow = match action { "toggle" => false, "follow" => true, _ => return };
                        Action::HdrQuick { generation, follow }
                    }
                    id => match crate::inputs::menu_action(id) {
                        Some((epoch, slot)) => Action::Input(epoch, slot),
                        None => return,
                    },
                };
                route.dispatch(&repaint, &send, action);

            },
        ));
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn bind(_: &egui::Context, _: Sender<Action>, _: WindowRoute) {}

    #[cfg(any(windows, target_os = "macos"))]
    pub fn open() -> Result<Self, String> {
        use tray_icon::{
            menu::{CheckMenuItem, Menu, MenuItem, Submenu},
            TrayIconBuilder,
        };
        let menu = Menu::new();
        let monitoring_label = MenuItem::new(MonitoringMenu::Stopped.status(), false, None);
        let pause = MenuItem::with_id("pressense.pause", MonitoringMenu::Stopped.action(), true, None);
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
            &monitoring_label,
            &pause,
            &camera,
            &MenuItem::with_id("pressense.camera.settings", "Camera settings…", true, None),
            &inputs,
            &MenuItem::with_id("pressense.quit", "Quit PresSense", true, None),
        ])
        .map_err(|error| error.to_string())?;
        #[cfg(windows)]
        let oled=CheckMenuItem::with_id("pressense.oled","OLED protection",true,false,None);
        #[cfg(windows)]
        menu.insert(&oled,3).map_err(|error|error.to_string())?;
        #[cfg(windows)]
        let media = CheckMenuItem::with_id("pressense.media", "Pause media when away", true, false, None);
        #[cfg(windows)]
        menu.insert(&media, 4).map_err(|error| error.to_string())?;
        #[cfg(windows)]
        let hdr = (menu.clone(), std::cell::RefCell::new(None));
        let status = TrayStatus::default();
        let icon = Self::icon(status)?;
        TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(!cfg!(windows))
            .with_icon(icon)
            .with_tooltip("PresSense · Monitoring inactive")
            .with_icon_as_template(false)
            .build()
            .map(|native| Self {
                native,
                status: std::cell::Cell::new(status),
                monitoring_label,
                #[cfg(windows)]
                media,
                #[cfg(windows)]
                oled,
                #[cfg(windows)]
                hdr,
                pause,
                camera,
                inputs,
                feedback: std::cell::Cell::new(false),
                configured_rate: std::cell::RefCell::new(String::new()),
            })
            .map_err(|error| error.to_string())
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn set_inputs(&self, epoch: u64, routes: &crate::inputs::Targets,
        keys: &std::collections::BTreeMap<String, String>, discovery: &crate::inputs::Discovery,
    ) -> Result<(), String> {
        use crate::{inputs, shortcuts::action_label};
        use tray_icon::menu::MenuItem;
        for index in (0..self.inputs.items().len()).rev() {
            self.inputs.remove_at(index);
        }
        for (slot, route) in routes.iter().enumerate().filter(|(_, route)| route.active()) {
            self.inputs.append(&MenuItem::with_id(
                format!("pressense.input.{epoch}.{slot}"),
                action_label(route.label.trim(), keys, inputs::BINDINGS[slot].0).replace('&', "&&"),
                !discovery.blocks_switch(route.monitor.trim()),
                None,
            )).map_err(|error| error.to_string())?;
        }
        if cfg!(windows) {
            for (slot, route) in routes.iter().enumerate().filter(|(slot, _)| inputs::cycle_owner(routes, *slot) == Some(*slot)) {
                if let Some(label) = inputs::cycle_label(routes, slot) {
                    let id = inputs::SLOTS + slot;
                    self.inputs.append(&MenuItem::with_id(
                        format!("pressense.cycle.{epoch}.{slot}"),
                        action_label(&label, keys, inputs::BINDINGS[id].0).replace('&', "&&"),
                        !discovery.blocks_switch(route.monitor.trim()), None,
                    )).map_err(|error| error.to_string())?;
                }
            }
        }
        let count = routes.iter().filter(|route| route.active()).count();
        let setup = if count > 0 {
            "Manage input targets..."
        } else {
            "Set up monitor inputs..."
        };
        self.inputs.append(&MenuItem::with_id("pressense.inputs.settings", setup, true, None))
            .map_err(|error| error.to_string())?;
        self.inputs.set_text(crate::app::settings_view::counted_label("Switch monitor input", count));
        self.inputs.set_enabled(true);
        Ok(())
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn set_inputs(&self, _: u64, _: &crate::inputs::Targets,
        _: &std::collections::BTreeMap<String, String>, _: &crate::inputs::Discovery,
    ) -> Result<(), String> {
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
        self.feedback.set(active);
        self.update_tooltip(self.status.get());
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn feedback(&self, _: bool) {}

    #[cfg(any(windows, target_os = "macos"))]
    pub fn status(&self, monitoring: MonitoringMenu, can_start: bool, camera: bool, configured: &str,
        keys: &std::collections::BTreeMap<String, String>,
    ) {
        use crate::shortcuts::action_label;
        let mut lines = configured.lines();
        let single = lines.next().filter(|_| lines.next().is_none());
        if let Ok(mut rate) = self.configured_rate.try_borrow_mut() {
            *rate = single.and_then(|line| line.split_once(" | "))
                .map(|(_, timing)| timing).filter(|timing| timing.len() <= 58)
                .unwrap_or_default().to_string();
        }
        self.monitoring_label.set_text(if monitoring == MonitoringMenu::Stopped && !can_start {
            "Monitoring stopped · check Devices"
        } else {
            monitoring.status()
        });
        self.pause.set_enabled(can_start || monitoring != MonitoringMenu::Stopped);
        self.camera.set_text(action_label("Use camera for presence checks", keys, "camera_master"));
        self.camera.set_checked(camera);
        let status = TrayStatus {
            monitoring: monitoring == MonitoringMenu::Running,
            camera_enabled: camera,
        };
        self.set_status_icon(status);
        self.pause.set_text(action_label(monitoring.action(), keys, "pause"));
        self.update_tooltip(status);
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub fn probe_status(&self) -> (bool, bool) {
        let status = self.status.get();
        (status.monitoring, status.camera_enabled)
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn update_tooltip(&self, status: TrayStatus) {
        let suffix = if self.feedback.get() { " · Setting changed" } else { "" };
        let rate = self.configured_rate.try_borrow().ok()
            .filter(|rate| !rate.is_empty()).map(|rate| format!(" · {rate}")).unwrap_or_default();
        let _ = self.native.set_tooltip(Some(format!("PresSense · {}{rate}{suffix}", status.description()).chars().take(127).collect::<String>()));
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn status(&self, _: MonitoringMenu, _: bool, _: bool, _: &str,
        _: &std::collections::BTreeMap<String, String>,
    ) {}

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
