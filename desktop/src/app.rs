use crate::wizard::{port_label, Wizard};
use std::path::{Path, PathBuf};
use std::sync::{atomic::Ordering, mpsc};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Frame, RichText, Sense, Stroke, Vec2};

use crate::{
    inputs::{self, Targets},
    native::{self, Live, Paths, Preferences, DEFAULT_PROFILE},
    platform::{self, Action, Tray, WindowRoute},
    shortcuts::{self, Shortcuts},
    telemetry::{Event, Frame as Reading, Link, Observation, Presence, Sensor, View},
    tuning::Tuning,
    tuning_model::Draft,
    updates::{self, Candidate, Channel},
};

struct Palette {
    back: Color32,
    panel: Color32,
    border: Color32,
    text: Color32,
    muted: Color32,
    mint: Color32,
    amber: Color32,
    hero: Color32,
}

fn palette(dark: bool) -> Palette {
    let rgb = Color32::from_rgb;
    if dark {
        Palette {
            back: rgb(15, 22, 23), panel: rgb(23, 33, 34), border: rgb(49, 68, 68),
            text: rgb(244, 249, 244), muted: rgb(165, 187, 182), mint: rgb(139, 228, 183),
            amber: rgb(255, 200, 116), hero: rgb(25, 57, 51),
        }
    } else {
        Palette {
            back: rgb(238, 244, 239), panel: rgb(251, 253, 249), border: rgb(188, 205, 194),
            text: rgb(23, 43, 35), muted: rgb(73, 97, 86), mint: rgb(19, 94, 64),
            amber: rgb(113, 64, 8), hero: rgb(215, 240, 225),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Appearance { System, Light, Dark, Oled }

impl Appearance {
    const ALL: [Self; 4] = [Self::System, Self::Light, Self::Dark, Self::Oled];

    fn from_bytes(value: &[u8]) -> Self {
        match value {
            b"system\n" => Self::System,
            b"light\n" => Self::Light,
            b"oled\n" => Self::Oled,
            _ => Self::Dark,
        }
    }

    fn bytes(self) -> &'static [u8] {
        match self {
            Self::System => b"system\n",
            Self::Light => b"light\n",
            Self::Dark => b"dark\n",
            Self::Oled => b"oled\n",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::Oled => "OLED",
        }
    }

    fn resolve(self, system: Option<egui::Theme>) -> Self {
        match (self, system) {
            (Self::System, Some(egui::Theme::Light)) => Self::Light,
            (Self::System, _) => Self::Dark,
            _ => self,
        }
    }

    fn palette(self) -> Palette {
        let mut colors = palette(self != Self::Light);
        if self == Self::Oled {
            colors.back = Color32::BLACK;
            colors.panel = Color32::from_rgb(13, 17, 17);
            colors.border = Color32::from_gray(71);
            colors.hero = Color32::from_rgb(16, 43, 34);
            colors.text = Color32::from_rgb(243, 250, 247);
            colors.muted = Color32::from_rgb(177, 198, 190);
            colors.mint = Color32::from_rgb(125, 245, 189);
            colors.amber = Color32::from_rgb(255, 200, 113);
        }
        colors
    }
}

fn visual_palette(visuals: &egui::Visuals) -> Palette {
    let mode = if !visuals.dark_mode { Appearance::Light }
        else if visuals.extreme_bg_color == Color32::BLACK { Appearance::Oled }
        else { Appearance::Dark };
    mode.palette()
}

fn colors(ui: &egui::Ui) -> Palette {
    visual_palette(ui.visuals())
}

pub fn build_label() -> String {
    let identity = option_env!("PRESSENSE_BUILD_ID").unwrap_or("local");
    let short: String = identity.chars().take(12).collect();
    format!("{} · Workspace {short}", env!("CARGO_PKG_VERSION"))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Page {
    Live,
    Tune,
    Effects,
    Devices,
    Monitors,
    Settings,
}

impl Page {
    const ALL: [Self; 6] = [Self::Live, Self::Tune, Self::Devices, Self::Monitors, Self::Effects, Self::Settings];

    fn navigation_label(self) -> &'static str {
        match self {
            Self::Live => "Overview",
            Self::Tune => "Tune",
            Self::Devices => "Devices",
            Self::Monitors => "Monitors",
            other => other.label(),
        }
    }

    fn paint_glyph(self, ui: &egui::Ui, origin: egui::Pos2, color: Color32) {
        let stroke = Stroke::new(1.4_f32, color);
        let painter = ui.painter();
        let path = |points: &[(f32, f32)]| {
            painter.add(egui::Shape::line(points.iter().map(|&(x, y)| origin + Vec2::new(x, y)).collect(), stroke));
        };
        match self {
            Self::Live => path(&[(-7., 0.), (0., -6.), (7., 0.), (5., 0.), (5., 6.), (-5., 6.), (-5., 0.), (-7., 0.)]),
            Self::Tune => {
                for (y, x) in [(-4., -2.), (0., 3.), (4., -3.)] {
                    path(&[(-7., y), (7., y)]);
                    path(&[(x, y - 2.), (x, y + 2.)]);
                }
            }
            Self::Devices => {
                path(&[(-5., -4.), (5., -4.), (5., 6.), (-5., 6.), (-5., -4.)]);
                path(&[(-2., -4.), (-2., -7.), (2., -7.), (2., -4.)]);
            }
            Self::Monitors => {
                path(&[(-7., -5.), (7., -5.), (7., 3.), (-7., 3.), (-7., -5.)]);
                path(&[(0., 3.), (0., 6.)]);
                path(&[(-4., 6.), (4., 6.)]);
            }
            Self::Effects => path(&[(0., -7.), (2., -2.), (7., 0.), (2., 2.), (0., 7.), (-2., 2.), (-7., 0.), (-2., -2.), (0., -7.)]),
            Self::Settings => {
                painter.circle_stroke(origin, 5., stroke);
                for (x, y) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
                    path(&[(5. * x, 5. * y), (7. * x, 7. * y)]);
                }
                painter.circle_stroke(origin, 1.5, stroke);
            }
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Live => "Presence overview",
            Self::Tune => "Tune presence",
            Self::Effects => "Effects",
            Self::Devices => "Devices & updates",
            Self::Monitors => "Monitor tools",
            Self::Settings => "Settings",
        }
    }
}

const MISSING_DISPLAY: &str = "Missing display · ";

struct Replay {
    timeline: Vec<(u64, Event)>,
    stale: Duration,
    start: Instant,
    cursor: usize,
    sensor: Sensor,
}

fn replay_timeout(local: bool) -> Duration {
    let profile = if local { DEFAULT_PROFILE } else { native::DEMO_PROFILE };
    Duration::from_millis(Draft::load(profile).stale)
}

impl Replay {
    fn tick(&mut self, now: Instant) -> Duration {
        let elapsed = now.saturating_duration_since(self.start).as_millis() as u64;
        let end = self.timeline.last().map_or(0, |entry| entry.0) + 1300;
        if elapsed >= end {
            self.start = now;
            self.cursor = 0;
            self.sensor = Sensor::default();
            return Duration::from_millis(1);
        }
        while let Some(&(ms, event)) = self.timeline.get(self.cursor) {
            if ms > elapsed {
                return Duration::from_millis(ms - elapsed);
            }
            self.sensor
                .accept(self.start + Duration::from_millis(ms), event);
            self.cursor += 1;
        }
        Duration::from_millis(end - elapsed)
    }
}

#[derive(Clone)]
struct Profile(String);

impl Profile {
    fn value(&self, key: &str) -> &str {
        crate::profile_fields::value(&self.0,key)
    }

    fn requires_coverage(&self, prefs:&Preferences)->bool{
        let policy=self.value("away_action");
        policy=="system_screensaver" || (policy=="sleep" && (!prefs.overlay.is_empty() || !prefs.groups.is_empty()))
    }

    fn screen_sleep(&self, prefs: &Preferences) -> bool {
        self.value("away_action") == "sleep"
            && (!cfg!(target_os = "linux") || self.value("linux_experimental_dpms") == "true")
            && !prefs.port.is_empty()
            && prefs.port != "auto"
            && self.value("wake_route_port") == prefs.port
            && (!prefs.overlay.is_empty() || !prefs.groups.is_empty())
    }

    // Snapshot the profile used to launch/reload the agent, never an unsaved edit.
    fn display_policy(&self, prefs: &Preferences, windows: bool) -> &'static str {
        let selected = !prefs.overlay.is_empty() || !prefs.groups.is_empty();
        match self.value("away_action") {
            "os_idle" => "OS idle",
            "system_screensaver" if !windows => "OS idle · saver requires Windows",
            "system_screensaver" if !selected => "OS idle · select all displays for saver",
            "system_screensaver" => "System Screensaver configured",
            "software_shade" if !windows => "OS idle · Custom requires Windows",
            "software_shade" if !selected => "OS idle · select a display for Custom",
            "software_shade" => "Custom configured",
            "sleep" if !selected => "OS idle · select all displays",
            "sleep" if self.screen_sleep(prefs) => "Sleep & wake configured",
            "sleep" if cfg!(target_os = "linux") && self.value("linux_experimental_dpms") != "true" =>
                "OS idle · KWin power disabled",
            "sleep" => "OS idle · verify USB wake route",
            _ => "Unknown policy · check Settings",
        }
    }

    fn set(&mut self, key: &str, value: impl ToString) {
        let setting = format!("{key}={}", value.to_string());
        let mut replaced = false;
        let mut result = String::with_capacity(self.0.len() + setting.len() + 1);
        for line in self.0.lines() {
            if !replaced
                && line
                    .split_once('=')
                    .is_some_and(|(name, _)| name.trim() == key)
            {
                result.push_str(&setting);
                replaced = true;
            } else {
                result.push_str(line);
            }
            result.push('\n');
        }
        if !replaced {
            result.push_str(&setting);
            result.push('\n');
        }
        self.0 = result;
    }

    fn number(&self, key: &str) -> u64 {
        self.value(key).parse().unwrap_or_default()
    }

    fn slider(
        &mut self,
        ui: &mut egui::Ui,
        key: &str,
        label: &str,
        range: std::ops::RangeInclusive<u64>,
    ) {
        let mut current = self.number(key).clamp(*range.start(), *range.end());
        if ui
            .add(egui::Slider::new(&mut current, range).text(label))
            .changed()
        {
            self.set(key, current);
        }
    }
}

#[derive(Clone, Copy)]
enum CameraSetup {
    Find,
    Permission,
    Test,
}

enum CameraSetupResult {
    Devices(Vec<(String, String)>),
    Notice(String),
    Tested(String, native::CameraTiming),
}

#[derive(Default)]
struct AutoSave {
    input_error: String,
    due: Option<Instant>,
    settings: bool,
    inputs: bool,
    error: String,
}

impl AutoSave {
    fn schedule(&mut self, now: Instant, settings: bool, inputs: bool) {
        if !settings && !inputs { return; }
        self.settings |= settings;
        self.inputs |= inputs;
        self.due = Some(now + Duration::from_millis(350));
    }
}

#[cfg(windows)]
#[path = "oled_control.rs"]
mod oled_control;
#[cfg(windows)]
#[path = "desktop_control.rs"]
mod desktop_control;
#[cfg(windows)]
#[path = "review.rs"]
mod review;
#[cfg(windows)]
#[path = "prepared.rs"]
mod prepared;
#[cfg(windows)]
#[path = "display_scan.rs"]
mod display_scan;

pub struct Desktop {
    #[cfg(windows)]
    oled: crate::oled::Controller,
    #[cfg(windows)]
    control: Option<mpsc::Receiver<crate::owner::Pending>>,
    #[cfg(windows)]
    review: Option<review::Review>,
    #[cfg(windows)]
    undo: Option<review::Undo>,
    autosave: AutoSave,
    match_theme: bool,
    alert_preview: Option<crate::alerts::Worker>,
    paths: Paths,
    executable: PathBuf,
    tuning: Tuning,
    appearance: Appearance,
    applied_appearance: Appearance,
    prefs: Preferences,
    alert_draft: crate::alerts::Settings,
    shortcut_draft: std::collections::BTreeMap<String, String>,
    profile: Profile,
    profile_source: Option<String>,
    page: Page,
    live: Option<Live>,
    replay: Option<Replay>,
    ports: Vec<String>,
    display_choices: Vec<(String, String)>,
    displays_checked: bool,
    group_ids: Vec<String>,
    live_ids: Vec<String>,
    display_names: std::collections::HashMap<String, String>,
    #[cfg(windows)]
    display_view: Option<Page>,
    #[cfg(windows)]
    display_scan: Option<display_scan::Scan>,
    #[cfg(windows)]
    display_save: Option<display_scan::Save>,
    #[cfg(windows)]
    display_close: display_scan::AfterSave,
    #[cfg(windows)]
    display_start: Option<display_scan::Start>,
    #[cfg(windows)]
    monitor_drain: Option<display_scan::Drain>,
    #[cfg(windows)]
    display_detail: Option<display_scan::Detail>,
    #[cfg(windows)]
    display_retry_required: bool,
    show_verdict: bool,
    saved_prefs: Preferences,
    displays: String,
    tray: Option<Tray>,
    tray_rx: mpsc::Receiver<Action>,
    window_route: WindowRoute,
    action_tx: mpsc::Sender<Action>,
    registered_keys: Option<Shortcuts>,
    active_keys: std::collections::BTreeMap<String, String>,
    input_path: PathBuf,
    input_targets: Targets,
    input_draft: Targets,
    input_epoch: u64,
    shortcut_epoch: u64,
    input_slot: usize,
    input_task: Option<mpsc::Receiver<Result<String, String>>>,
    input_last_request: Option<Instant>,
    recorder: shortcuts::Recorder,
    input_demo: bool,
    recording: Option<Vec<(u64, Event)>>,
    simulated_input: usize,
    sim_preview: Option<Instant>,
    discovery: inputs::Discovery,
    input_report: String,
    monitor_timing: String,
    cameras: Vec<(String, String)>,
    camera_timing: Option<native::CameraTiming>,
    sharing: Option<crate::diagnostics::Share>,
    camera_task: Option<mpsc::Receiver<CameraSetupResult>>,
    jump_to_camera: bool,
    hidden: bool,
    pending_tray_reopen: bool,
    #[cfg(windows)]
    resident_context: Option<egui::Context>,
    #[cfg(windows)]
    resident_exit_ready: bool,
    #[cfg(windows)]
    display_quit_until: Option<Instant>,
    #[cfg(all(windows, debug_assertions))]
    tray_probe: Option<TrayProbe>,
    feedback_until: Option<Instant>,
    closing: bool,
    retire_deadline: Option<Instant>,
    login: bool,
    notice: String,
    preview: Vec<Vec<Vec<u8>>>,
    preview_index: usize,
    playing: Option<Instant>,
    shade_demo: bool,
    doctor: bool,
    platform_report: String,
    feed: String,
    key: String,
    channel: Channel,
    candidate: Option<Candidate>,
    check: Option<mpsc::Receiver<Result<Candidate, String>>>,
    wizard: Wizard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SaverCapability { Unavailable, StartAndWakeOnly, StartAndOwnedStop }

impl SaverCapability {
    fn for_platform() -> Self {
        if cfg!(windows) { Self::StartAndOwnedStop } else { Self::Unavailable }
    }

    fn automatic(self) -> bool {
        self == Self::StartAndOwnedStop
    }

    fn fallback(self, requested: &str) -> &str {
        if requested == "system_screensaver" && !self.automatic() {
            if cfg!(windows) { "software_shade" } else { "os_idle" }
        } else {
            requested
        }
    }
}

fn banner_style(ctx: &egui::Context, appearance: Appearance, follow: bool, _system: bool) {
    let palette = |appearance: Appearance| {
        let colors = appearance.palette();
        crate::alerts::Banner { bg: colors.back, text: colors.text, accent: colors.mint }
    };
    let style = if follow { palette(appearance) } else { crate::alerts::Banner::default() };
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("banner-theme"), style));
    #[cfg(windows)]
    crate::alerts::Banner::set_system_palette(
        ctx,
        (follow && _system).then(|| (palette(Appearance::Light), palette(Appearance::Dark))),
    );
}

fn theme(ctx: &egui::Context, appearance: Appearance) {
    let light = appearance == Appearance::Light;
    let colors = appearance.palette();
    ctx.set_theme(if light { egui::Theme::Light } else { egui::Theme::Dark });
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(10., 9.);
    style.spacing.button_padding = Vec2::new(12., 8.);
    style.spacing.interact_size.y = 30.;
    for role in [egui::TextStyle::Body, egui::TextStyle::Button] {
        style.text_styles.insert(role, egui::FontId::proportional(14.));
    }
    style.visuals = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    style.visuals.panel_fill = colors.back;
    style.visuals.window_fill = colors.panel;
    style.visuals.extreme_bg_color = colors.back;
    style.visuals.override_text_color = Some(colors.text);
    style.visuals.selection.bg_fill = colors.hero;
    if appearance == Appearance::Oled {
        let widgets = &mut style.visuals.widgets;
        widgets.inactive.weak_bg_fill = colors.panel;
        widgets.inactive.bg_stroke = Stroke::new(1_f32, colors.border);
        widgets.hovered.weak_bg_fill = colors.hero;
        widgets.hovered.bg_fill = colors.hero;
        widgets.hovered.bg_stroke = Stroke::new(1_f32, colors.mint);
        widgets.active.weak_bg_fill = colors.hero;
        widgets.active.bg_fill = colors.hero;
        widgets.active.bg_stroke = Stroke::new(2_f32, colors.mint);
        style.visuals.selection.stroke = Stroke::new(1_f32, colors.mint);
        style.visuals.hyperlink_color = colors.mint;
        style.visuals.warn_fg_color = colors.amber;
    }
    ctx.set_style(style);
}

fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(colors(ui).panel)
        .corner_radius(12)
        .stroke(Stroke::new(1_f32, colors(ui).border))
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            content(ui);
        });
}

#[cfg(windows)]
fn pick_file(_notice: &mut String) -> Option<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let mut buffer = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    // This synchronous API borrows the UTF-16 buffer for the duration of the call.
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 { return None; }
    String::from_utf16(&buffer[..buffer.iter().position(|&c| c == 0)?]).ok()
}

#[cfg(any(not(windows), test))]
fn picked_path(bytes: &[u8]) -> Option<String> {
    let line = std::str::from_utf8(bytes).ok()?;
    let path = line.strip_suffix('\n').unwrap_or(line);
    (path.starts_with('/') && !path.chars().any(char::is_control)).then(|| path.to_owned())
}

#[cfg(not(windows))]
fn pick_file(notice: &mut String) -> Option<String> {
    // Fixed OS commands only. Never interpolate paths or run a shell.
    let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("/usr/bin/osascript", &["-e", "POSIX path of (choose file)"])
    } else if Path::new("/usr/bin/kdialog").is_file() {
        ("/usr/bin/kdialog", &["--getopenfilename"])
    } else {
        ("/usr/bin/zenity", &["--file-selection"])
    };
    match std::process::Command::new(program).args(args).output() {
        Ok(out) if out.status.success() => {
            let selected = picked_path(&out.stdout);
            if selected.is_none() { *notice = "Choose a single file with a valid path.".into(); }
            selected
        }
        Ok(_) => None, // Cancel leaves the previous selection intact.
        Err(_) => {
            *notice = if cfg!(target_os = "macos") {
                "Could not open the macOS file chooser."
            } else { "File selection requires KDialog or Zenity in /usr/bin." }.into();
            None
        }
    }
}

#[test]
fn picker_accepts_only_one_absolute_path_and_preserves_spaces() {
    assert_eq!(picked_path(b"/a folder/a file \n").as_deref(), Some("/a folder/a file "));
    for bad in ["", "relative", "/a\n/b\n", "/a\0b"] {
        assert!(picked_path(bad.as_bytes()).is_none());
    }
}

fn unix_displays(text: &str, mac: bool) -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    let mut rows = Vec::new();
    for line in text.lines() {
        let Some((id, detail)) = line.split_once(if mac { "  " } else { "  DPMS " }) else { continue };
        if id.is_empty() || id.trim() != id || id == "(unnamed)" || id.chars().any(char::is_control) { continue; }
        let key = if mac { id.to_ascii_lowercase() } else { id.to_owned() };
        if !seen.insert(key) { return Vec::new(); }
        if mac {
            if id.len() != 36 || !id.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
            }) { continue; }
            if let Some(name) = detail.strip_suffix("  SDR candidate") {
                rows.push((format!("{} (Display {})", name, rows.len() + 1), id.to_owned()));
            }
        } else if matches!(detail, "on" | "off" | "standby" | "suspend") {
            rows.push((format!("{id} ({detail})"), id.to_owned()));
        }
    }
    rows
}

#[test]
fn unix_picker_uses_exact_supported_outputs() {
    let lines = "DP-1  DPMS on\nDP-2  DPMS unavailable\n(unnamed)  DPMS on\nHDMI-A-1  DPMS off";
    let rows = unix_displays(lines, false);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].1, "HDMI-A-1");
    assert!(unix_displays(&format!("{lines}\nDP-1  DPMS unavailable"), false).is_empty());
    let id = "ABCD1234-0000-0000-0000-000000000000";
    let mac = format!("{id}  Office display  SDR candidate");
    assert_eq!(unix_displays(&mac, true)[0].1, id);
    assert!(unix_displays(&format!("{mac}\n{}", mac.to_lowercase()), true).is_empty());
    assert!(unix_displays(&mac.replace("SDR candidate", "mirrored or EDR"), true).is_empty());
}

fn choose(ui: &mut egui::Ui, id: &str, value: &mut String, rows: &[(String, String)]) {
    let current = rows.iter().find(|(_, key)| key == value);
    let label = current.map(|(label, _)| label.as_str()).unwrap_or_else(|| {
        if value.is_empty() { "Choose..." } else if id == "overlay-monitor" {
            "Selected display missing from last scan"
        } else { "Saved selection unavailable or needs refresh" }
    });
    egui::ComboBox::from_id_salt(id).selected_text(label).show_ui(ui, |ui| {
        for (label, key) in rows {
            ui.selectable_value(value, key.clone(), label);
        }
    });
}

fn muted(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).color(colors(ui).muted));
}

#[derive(Clone, Copy)]
enum QuickIcon { Refresh, Dismiss }

fn quick_icon(ui: &mut egui::Ui, icon: QuickIcon, label: &str) -> egui::Response {
    let response = ui.add(egui::Button::new("").min_size(Vec2::splat(30.)));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let origin = response.rect.center();
    let stroke = Stroke::new(1.4_f32, colors(ui).text);
    let line = |points: &[(f32, f32)]| {
        ui.painter().add(egui::Shape::line(
            points.iter().map(|&(x, y)| origin + Vec2::new(x, y)).collect(), stroke,
        ));
    };
    match icon {
        QuickIcon::Refresh => {
            line(&[(5., -2.), (2., -5.), (-2., -5.), (-5., -2.), (-5., 2.), (-2., 5.), (2., 5.), (5., 2.)]);
            line(&[(5., -6.), (5., -2.), (1., -2.)]);
        }
        QuickIcon::Dismiss => {
            line(&[(-4., -4.), (4., 4.)]);
            line(&[(-4., 4.), (4., -4.)]);
        }
    }
    response.on_hover_text(label)
}

fn action(ui: &mut egui::Ui, text: &str) -> bool {
    ui.add(
        egui::Button::new(
            RichText::new(text)
                .color(colors(ui).back)
                .strong(),
        )
        .fill(colors(ui).mint)
        .stroke(Stroke::NONE),
    )
    .clicked()
}

fn show_native_calibration(view: bool, demo: bool, live: bool, paused: bool) -> bool {
    view && !demo && live && !paused
}

#[test]
fn calibration_copy_describes_only_active_live_ownership() {
    use crate::telemetry::CalibrationMode::*;
    assert!(show_native_calibration(true, false, true, false));
    for (view, demo, live, paused) in [
        (false, false, true, false), (true, true, true, false),
        (true, false, false, false), (true, false, true, true),
    ] {
        assert!(!show_native_calibration(view, demo, live, paused));
    }
    assert_eq!(calibration_mode_copy(Legacy).0, "Native detector: threshold mode");
    assert!(calibration_mode_copy(Synchronizing).1.contains("not confirmed"));
    assert!(calibration_mode_copy(Active).1.contains("does not confirm a display action"));
    assert!(calibration_mode_copy(Frozen).0.ends_with("held"));
}

fn calibration_mode_copy(mode: crate::telemetry::CalibrationMode) -> (&'static str, &'static str) {
    use crate::telemetry::CalibrationMode::*;
    match mode {
        Legacy => ("Native detector: threshold mode", "The monitor reports that it is using ordinary motion and still thresholds."),
        Synchronizing => ("Native learned detector: synchronizing", "The monitor has not confirmed active learned detection for this connection."),
        Active => ("Native learned detector: active", "The live monitor reports that the learned detector owns decisions. This does not confirm a display action or grant permission to Apply."),
        Frozen => ("Native learned detector: held", "The monitor reports that learned detection is held for this connection."),
    }
}

fn calibration_pose_name(pose: &str) -> &str {
    match pose { "sit" => "Sit", "lean" => "Lean", "away" => "Away", "return" => "Return", _ => pose }
}

fn display_file(ui: &mut egui::Ui, notice: &mut String) -> Option<String> {
    if ui.button("Choose displays.groups").clicked() { pick_file(notice) } else { None }
}

const RESUME_WAIT: &str = "Presence monitoring resumed. Waiting for fresh radar data.";

fn phase_cue(phase: usize) -> (&'static str, &'static str) {
    [
        ("Sit normally", "Stay seated until you mark Lean, then lean back immediately."),
        ("Lean back", "Hold this position until you start the departure countdown."),
        ("Leave now", "Move out of radar range before the countdown ends."),
        ("Stay away until Return", "Remain out of range until the return cue."),
        ("Return now", "Return to your seat now and settle into Sit before the countdown ends."),
        ("Stay seated", "Hold your position until Finish verification is available."),
    ][phase]
}

#[test]
fn each_verification_cue_matches_its_phase() {
    for (phase, expected) in ["Sit normally", "Lean back", "Leave now", "Stay away until Return", "Return now", "Stay seated"].iter().enumerate() {
        let (title, help) = phase_cue(phase);
        assert_eq!(title, *expected);
        if (2..=3).contains(&phase) { assert!(!help.contains("seat")); }
    }
}

fn saver_configured(status: &str) -> bool {
    status.lines().any(|line| line == "Screen saving enabled: yes") &&
        status.lines().any(|line| line == "Configured saver path: yes")
}

fn header(ui: &mut egui::Ui, page: Page, subtitle: &str) {
    ui.label(RichText::new(page.label()).size(32.).strong());
    muted(ui, subtitle);
    ui.add_space(10.);
}

struct ProfileEdit<'a> {
    draft: &'a str,
    expected: Option<&'a str>,
}

impl ProfileEdit<'_> {
    fn check_revision(&self, path: &Path) -> Result<(), String> {
        if native::read(path, 8192)?.as_deref() != self.expected.map(str::as_bytes) {
            return Err("The saved radar profile changed. Reopen PresSense and reapply your edits. No settings were saved.".into());
        }
        Ok(())
    }

    fn restore(&self, path: &Path) -> Result<(), String> {
        match self.expected {
            Some(old) => native::save_file(path, old.as_bytes()),
            None => std::fs::remove_file(path).map_err(|e| e.to_string()),
        }
    }
}

fn profile_check(agent:&Path, file:&Path, groups:&str) -> std::process::Command {
    let mut command=native::command(agent);
    if groups.is_empty(){ command.arg("validate").arg(file); }
    else { command.arg("display-plan").arg(file).arg(groups); }
    command
}

fn save_settings(
    paths: &Paths,
    profile: Option<ProfileEdit<'_>>,
    prefs: &Preferences,
    validate: impl FnOnce(&Path, &str) -> Result<(), String>,
    mut register: impl FnMut(bool) -> Result<(), String>,
) -> Result<(), String> {
    if profile.is_some() && !prefs.overlay.is_empty() && !prefs.groups.is_empty() {
        return Err("Choose a single display or a group manifest.".into());
    }
    let bytes = serde_json::to_vec_pretty(prefs).map_err(|e| e.to_string())?;
    if bytes.len() > 4096 || profile.as_ref().is_some_and(|edit| edit.draft.len() > 8192) {
        return Err("Settings exceed the profile size limit. Shorten paths or remove unused entries.".into());
    }
    // Validate outside the lock, then recheck the original revision before registration.
    if let Some(edit) = &profile {
        edit.check_revision(&paths.profile)?;
        crate::posture_holdout::protect_ordinary_save(edit.expected, edit.draft)?;
        native::with_profile(edit.draft, |file| validate(file, &prefs.groups))?;
    }
    let _writer = native::profile_writer(paths)?;
    if let Some(edit) = &profile { edit.check_revision(&paths.profile)?; }
    register(false)?;
    let changed = profile.filter(|edit| edit.expected != Some(edit.draft));
    let saved = (|| {
        if let Some(edit) = &changed {
            native::save_file(&paths.profile, edit.draft.as_bytes())?;
        }
        if paths.prefs.is_file() && local_preferences(&paths.prefs).is_ok_and(|old| old == *prefs) {
            return Ok(());
        }
        native::save_file(&paths.prefs, &bytes).map_err(|error| {
            if let Some(edit) = &changed {
                if let Err(reason) = edit.restore(&paths.profile) {
                    return format!("{error} Could not restore the profile. {reason}");
                }
            }
            error
        })
    })();
    if let Err(error) = saved {
        register(true).map_err(|reason| format!("Save failed. {error} Could not restore shortcuts. {reason}"))?;
        return Err(format!("Settings were not saved. {error}"));
    }
    Ok(())
}

fn check_preferences_revision(path: &Path, saved: &Preferences) -> Result<(), String> {
    if local_preferences(path)? != *saved {
        return Err("Preferences changed elsewhere. Reopen PresSense to load them.".into());
    }
    Ok(())
}

fn local_preferences(path: &Path) -> Result<Preferences, String> {
    match native::read(path, 4096)? {
        Some(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
        None => Ok(Preferences::default()),
    }
}

fn profile_source(path: &Path) -> Result<Option<String>, String> {
    match native::read(path, 8192)? {
        Some(bytes) => String::from_utf8(bytes).map(Some).map_err(|error| error.to_string()),
        None => Ok(None),
    }
}

fn local_profile(path: &Path) -> Result<String, String> {
    Ok(profile_source(path)?.unwrap_or_else(|| DEFAULT_PROFILE.into()))
}

fn update_feed_blocker(feed: &str, key: &str) -> Option<&'static str> {
    match (feed.is_empty(), key.is_empty()) {
        (true, true) => Some("Choose a feed manifest.json and a trusted public key file."),
        (true, false) => Some("Choose manifest.json from the signed feed."),
        (false, true) => Some("Choose the trusted public key file for this feed."),
        (false, false) => None,
    }
}

const CAMERA_CHOICE: &str = "Choose a camera, check camera permissions, and test it.";

fn camera_test_blocker(busy: bool, monitoring: bool, selected: bool, listed: bool) -> Option<&'static str> {
    if busy {
        Some("Wait for the current camera task to finish.")
    } else if monitoring {
        Some("Pause presence monitoring to test the camera. Resume it when finished.")
    } else if !selected && listed {
        Some("Select a camera from the list.")
    } else if !selected {
        Some("Choose Find cameras, then select a camera from the list.")
    } else {
        None
    }
}

#[test]
fn camera_test_requires_an_idle_agent_and_selection() {
    assert!(camera_test_blocker(true, true, true, false).unwrap().contains("Wait"));
    assert!(camera_test_blocker(false, true, true, false).unwrap().contains("Pause"));
    assert!(camera_test_blocker(false, false, false, false).unwrap().contains("Find"));
    assert_eq!(camera_test_blocker(false, false, true, false), None);
}

impl Desktop {
    pub fn bind_root(&self, cc: &eframe::CreationContext<'_>) {
        self.window_route.bind_root(cc);
    }

    pub fn open_tuning(&mut self) {
        self.navigate(Page::Tune);
    }

    #[cfg(debug_assertions)]
    pub fn load_tuning_fixture(&mut self, frames: &[(Duration, crate::telemetry::Frame)]) {
        let mut saved = Draft::load(DEFAULT_PROFILE);
        saved.absence = 1500;
        saved.motion = [20; 9];
        saved.still = [20; 9];
        let mut draft = saved.clone();
        draft.absence = 4000;
        draft.return_delay = 1000;
        draft.stale = 1100;
        let start = Instant::now();
        for &(offset, frame) in frames.iter().take_while(|(offset, _)| *offset < Duration::from_secs(15)) {
            let timestamp = start + offset;
            self.tuning.comparison.saved.update(&saved, Some((timestamp, frame)), timestamp);
            self.tuning.comparison.draft.update(&draft, Some((timestamp, frame)), timestamp);
            self.tuning.frame = Some(frame);
        }
        self.tuning.baseline = Some(saved);
        self.tuning.draft = Some(draft);
        self.tuning.fixture_view = true;
    }

    pub fn new(
        ctx: &egui::Context,
        paths: Paths,
        executable: PathBuf,
        demo: bool,
        background: bool,
    ) -> Self {
        Self::new_inner(ctx, paths, executable, demo, background, false)
    }

    pub(crate) fn new_inner(
        ctx: &egui::Context, paths: Paths, executable: PathBuf,
        demo: bool, background: bool, scratch: bool,
    ) -> Self {
        let mut notice = String::new();
        let prefs = local_preferences(&paths.prefs).unwrap_or_else(|error| {
            notice = error;
            Preferences::default()
        });
        let input_path = paths.root.join("monitor-inputs.json");
        let input_targets = if demo || !platform::SUPPORTED {
            Targets::default()
        } else {
            inputs::load(&input_path).unwrap_or_else(|error| {
                notice = format!("Monitor input targets are disabled. {error}");
                Targets::default()
            })
        };
        let profile_source = profile_source(&paths.profile).unwrap_or_else(|error| {
            notice = error;
            None
        });
        let profile = Profile(profile_source.clone().unwrap_or_else(|| DEFAULT_PROFILE.into()));
        let (send, tray_rx) = mpsc::channel();
        let window_route = WindowRoute::default();
        if !demo && !cfg!(test) { Tray::bind(ctx, send.clone(), window_route.clone()); }
        let login = !demo && !paths.portable && platform::login_enabled();
        let appearance = native::read(&paths.root.join("appearance"), 16)
            .ok().flatten().as_deref().map_or(Appearance::Dark, Appearance::from_bytes);
        let applied_appearance = appearance.resolve(ctx.system_theme());
        theme(ctx, applied_appearance);
        let match_theme = native::read(&paths.root.join("notification-theme"), 16)
            .ok().flatten().as_deref() != Some(b"neutral");
        banner_style(ctx, applied_appearance, match_theme, appearance == Appearance::System);
        let mut app = Self {
            #[cfg(windows)]
            control: None,
            #[cfg(windows)]
            oled: crate::oled::Controller::open(&paths,ctx,!demo && !scratch && !cfg!(test),prefs.paused),
            #[cfg(windows)]
            review: None,
            #[cfg(windows)]
            undo: None,
            autosave: AutoSave::default(),
            match_theme,
            alert_preview: None,
            paths,
            executable,
            tuning: Tuning::default(),
            appearance,
            applied_appearance,
            alert_draft: prefs.notifications,
            shortcut_draft: prefs.shortcuts.clone(),
            saved_prefs: prefs.clone(),
            prefs,
            profile,
            profile_source,
            login,
            notice,
            tray_rx,
            window_route,
            action_tx: send,
            registered_keys: None,
            active_keys: Default::default(),
            input_path,
            input_draft: input_targets.clone(),
            input_targets,
            input_epoch: 1,
            shortcut_epoch: 1,
            input_slot: 0,
            input_task: None,
            input_last_request: None,
            recorder: Default::default(),
            input_demo: demo,
            recording: None,
            simulated_input: 0,
            sim_preview: None,
            discovery: Default::default(),
            input_report: String::new(),
            monitor_timing: String::new(),
            cameras: Vec::new(),
            camera_timing: None,
            sharing: None,
            camera_task: None,
            jump_to_camera: false,
            page: Page::Live,
            live: None,
            replay: None,
            tray: None,
            hidden: false,
            pending_tray_reopen: false,
            #[cfg(windows)]
            resident_context: None,
            #[cfg(windows)]
            resident_exit_ready: false,
            #[cfg(windows)]
            display_quit_until: None,
            #[cfg(all(windows, debug_assertions))]
            tray_probe: None,
            feedback_until: None,
            closing: false,
            retire_deadline: None,
            ports: Vec::new(),
            display_choices: Vec::new(),
            displays_checked: false,
            group_ids: Vec::new(),
            live_ids: Vec::new(),
            display_names: Default::default(),
            #[cfg(windows)]
            display_view: None,
            #[cfg(windows)]
            display_scan: None,
            #[cfg(windows)]
            display_save: None,
            #[cfg(windows)]
            display_close: Default::default(),
            #[cfg(windows)]
            display_start: None,
            #[cfg(windows)]
            monitor_drain: None,
            #[cfg(windows)]
            display_detail: None,
            #[cfg(windows)]
            display_retry_required: false,
            show_verdict: false,
            displays: String::new(),
            preview: Vec::new(),
            preview_index: 0,
            playing: None,
            shade_demo: false,
            doctor: false,
            platform_report: String::new(),
            feed: String::new(),
            key: String::new(),
            channel: Channel::App,
            candidate: None,
            wizard: Wizard::default(),
            check: None,
        };
        app.wizard.simulated = demo;
        if demo { app.refresh(); }
        if cfg!(test) || scratch { return app; }
        if !demo {
            app.apply_tray();
            app.apply_shortcuts(ctx);
            app.refresh_tray();
        }
        if demo {
            app.demo();
        } else {
            if platform::live_supported() { app.refresh(); }
            if background && app.prefs.start_at_login {
                app.start(ctx);
            }
        }
        if background && app.tray.is_some() {
            app.hide(ctx);
        }
        app
    }

    fn refresh(&mut self) {
        if self.input_demo {
            self.ports = vec!["simulation".into()];
            return;
        }
        match native::discover(&self.paths.agent) {
            Ok(ports) => self.ports = ports,
            Err(error) => {
                self.ports.clear();
                self.notice = error;
            }
        }
    }

    // Discovery is a suggestion, never a preferences edit. Keep a running
    // session bound to its launch route even if the device list changes.
    fn radar_port(&self) -> &str {
        if !self.prefs.port.is_empty() || self.input_demo {
            return &self.prefs.port;
        }
        if let Some(live) = &self.live {
            return &live.launch_route().port;
        }
        match self.ports.as_slice() {
            [only] => only,
            _ => "",
        }
    }

    fn apply_tray(&mut self) {
        if self.input_demo { return; }
        if self.prefs.tray && platform::SUPPORTED {
            if self.tray.is_none() {
                match Tray::open() {
                    Ok(tray) => {
                        if let Err(error) = tray.set_inputs(self.input_epoch, &self.input_targets, self.displayed_shortcuts(), &self.discovery) {
                            self.notice = error;
                        }
                        self.tray = Some(tray);
                        self.refresh_tray();
                    }
                    Err(error) => self.notice = error,
                }
            }
        } else {
            self.tray = None;
        }
    }

    fn apply_shortcuts(&mut self, ctx: &egui::Context) -> bool {
        let keys = inputs::bindings(&self.prefs.shortcuts, &self.input_targets);
        let applied = self.replace_shortcuts(keys, self.input_epoch, ctx);
        self.refresh_tray_inputs();
        self.refresh_tray();
        applied
    }

    fn replace_shortcuts(
        &mut self,
        keys: std::collections::BTreeMap<String, String>,
        epoch: u64,
        ctx: &egui::Context,
    ) -> bool {
        if keys == self.active_keys && epoch == self.shortcut_epoch &&
            (keys.is_empty() || self.registered_keys.is_some()) {
            return true;
        }
        if let Err(error) = shortcuts::validate(&keys) {
            self.notice = error;
            return false;
        }
        self.registered_keys = None;
        let repaint = self.worker_context(ctx);
        let register = |values, generation| {
            Shortcuts::register(values, &repaint, self.action_tx.clone(), self.window_route.clone(), generation)
        };
        match register(&keys, epoch) {
            Ok(registered) => {
                self.active_keys = keys;
                self.shortcut_epoch = epoch;
                self.registered_keys = registered;
                true
            }
            Err(error) => {
                self.notice = error;
                match register(&self.active_keys, self.shortcut_epoch) {
                    Ok(previous) => self.registered_keys = previous,
                    Err(reason) => {
                        self.notice.push_str(&format!(" Could not restore previous shortcuts. {reason}"));
                        self.refresh_tray_inputs();
                        self.refresh_tray();
                    }
                }
                false
            }
        }
    }

    fn clear_input_error(&mut self) {
        let reason = &self.autosave.input_error;
        if !reason.is_empty() && (self.notice == *reason ||
            (self.notice.starts_with("Some changes could not be saved.") && self.notice.contains(reason))) {
            self.notice.clear();
        }
        self.autosave.input_error.clear();
    }

    fn commit_inputs(&mut self, ctx: &egui::Context) {
        if self.input_demo || !platform::SUPPORTED || self.input_targets == self.input_draft {
            return;
        }
        self.input_report.clear();
        self.clear_input_error();
        if !inputs::load(&self.input_path).is_ok_and(|saved| saved == self.input_targets) {
            self.autosave.input_error = "Input targets changed or could not be read. Reopen PresSense to check them.".into();
            return;
        }
        if let Err(error) = inputs::validate_targets(&self.input_draft) {
            self.autosave.input_error = error;
            return;
        }
        // Use the currently registered presence settings. Saving input targets must not
        // activate unrelated edits waiting in the presence settings form.
        let previous = self.active_keys.clone();
        let keys = inputs::bindings(&previous, &self.input_draft);
        let epoch = self.input_epoch + 1;
        if !self.replace_shortcuts(keys, epoch, ctx) {
            self.autosave.input_error.clone_from(&self.notice);
            return;
        }
        if let Err(error) = inputs::save(&self.input_path, &self.input_draft) {
            self.replace_shortcuts(previous, self.input_epoch, ctx);
            self.autosave.input_error = error;
            return;
        }
        self.input_targets.clone_from(&self.input_draft);
        self.input_epoch = epoch;
        self.input_report = "Monitor input targets saved on this computer.".into();
        if let Some(tray) = &self.tray {
            if let Err(error) = tray.set_inputs(epoch, &self.input_targets, self.displayed_shortcuts(), &self.discovery) {
                self.input_report = error;
            }
        }
    }

    fn input_job(
        &mut self,
        ctx: &egui::Context,
        job: impl FnOnce(&Path) -> Result<String, String> + Send + 'static,
    ) {
        if self.input_task.is_some() || self.input_demo || self.closing {
            return;
        }
        #[cfg(windows)]
        self.oled.suspend(&self.paths,ctx,true);
        #[cfg(windows)]
        let barrier=self.oled.input_barrier(self.paths.root.clone());
        #[cfg(windows)]
        { self.input_report="Waiting for OLED restoration and monitor access…".into(); }
        let agent = self.paths.agent.clone();
        let repaint = self.worker_context(ctx);
        let (send, result) = mpsc::channel();
        match std::thread::Builder::new().name("pressense-input".into()).spawn(move || {
            #[cfg(windows)]
            if let Err(e)=barrier(){let _=send.send(Err(e));repaint.request_repaint();return;}
            let _ = send.send(job(&agent));
            repaint.request_repaint();
        }) {
            Ok(_) => self.input_task = Some(result),
            Err(error) => self.input_report = error.to_string(),
        }
    }

    fn switch_input(&mut self, epoch: u64, slot: usize, ctx: &egui::Context) {
        if self.input_demo || self.input_task.is_some() || self.closing || self.wizard.busy() ||
            self.input_last_request.is_some_and(|last| last.elapsed() < Duration::from_millis(700))
        {
            return;
        }
        #[cfg(windows)]
        if let Some(owner) = slot.checked_sub(inputs::SLOTS) {
            if inputs::selected(&self.input_targets, self.input_epoch, epoch, owner).is_some()
                && inputs::cycle_owner(&self.input_targets, owner) == Some(owner)
                && !self.discovery.blocks_switch(self.input_targets[owner].monitor.trim())
            {
                let targets = self.input_targets.clone();
                self.input_last_request = Some(Instant::now());
                self.input_job(ctx, move |agent| inputs::perform_cycle(agent, &targets, owner));
            }
            return;
        }
        let Some(target) = inputs::selected(&self.input_targets, self.input_epoch, epoch, slot).cloned()
        else {
            return;
        };
        if self.discovery.blocks_switch(target.monitor.trim()) {
            self.notice = "Switch unavailable on this monitor. Run a new read-only scan or use the monitor controls.".into();
            return;
        }
        self.input_last_request = Some(Instant::now());
        self.input_job(ctx, move |agent| inputs::perform(agent, &target));
    }

    fn displayed_shortcuts(&self) -> &std::collections::BTreeMap<String, String> {
        static EMPTY: std::sync::OnceLock<std::collections::BTreeMap<String, String>> = std::sync::OnceLock::new();
        if self.registered_keys.is_some() { &self.active_keys } else { EMPTY.get_or_init(Default::default) }
    }

    fn shortcut_label(&self, label: &str, key: &str) -> String {
        shortcuts::action_label(label, self.displayed_shortcuts(), key)
    }

    fn monitoring_menu(&self) -> platform::MonitoringMenu {
        platform::MonitoringMenu::from_live(
            self.live.as_ref().is_some_and(|agent| !agent.finished.load(Ordering::Acquire)),
            self.prefs.paused,
        )
    }

    fn can_start_from_menu(&self) -> bool {
        #[cfg(windows)]
        if self.monitor_drain.is_some() || self.display_start.is_some() {return false}
        !self.wizard.open && !self.radar_port().is_empty() && platform::live_supported() && !self.input_demo
    }

    fn refresh_tray_inputs(&mut self) {
        if let Some(tray) = &self.tray {
            if let Err(error) = tray.set_inputs(self.input_epoch, &self.input_targets,
                self.displayed_shortcuts(), &self.discovery)
            {
                self.input_report = error;
            }
        }
    }

    fn refresh_tray(&self) {
        if let Some(tray) = &self.tray {
            let profile = Profile(
                local_profile(&self.paths.profile).unwrap_or_else(|_| DEFAULT_PROFILE.into()),
            );
            #[cfg(windows)]
            tray.oled(self.oled.settings.armed());
            #[cfg(windows)]
            tray.media(
                profile.value(crate::profile_fields::MEDIA_ENABLED) == "true",
                profile.value(crate::profile_fields::MEDIA_TOGGLE) == "true",
                self.displayed_shortcuts(),
            );
            tray.status(
                self.monitoring_menu(),
                self.can_start_from_menu(),
                profile.value("camera_master") == "true",
                &self.monitor_timing,
                self.displayed_shortcuts(),
            );
        }
    }

    fn shortcut_feedback(&mut self, ctx: &egui::Context) {
        if let Some(tray) = &self.tray {
            let duration = Duration::from_millis(1200);
            self.feedback_until = Some(Instant::now() + duration);
            tray.feedback(true);
            ctx.request_repaint_after(duration);
        }
    }

    fn toggle_presence(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        if self.display_start.take().is_some(){
            self.monitor_drain=None;
            self.notice="Start canceled.".into();
            return;
        }
        if self.autosave.due.is_some() { self.flush_edits(ctx); }
        if self.input_demo {
            if self.replay.is_some() { self.restore(); } else { self.demo(); }
            return;
        }
        if self.wizard.open {
            self.notice = "Close Setup before starting presence monitoring.".into();
            return;
        }
        if self.live.is_none() {
            if self.settings_changed() || !self.autosave.error.is_empty() {
                self.notice = "Resolve the settings error before starting monitoring.".into();
                return;
            }
            #[cfg(not(windows))]
            { self.prefs.paused = false; }
            self.start(ctx);
            #[cfg(windows)]
            if let Some(job) = &mut self.display_start { job.unpause = true; }
            self.refresh_tray();
            self.shortcut_feedback(ctx);
            return;
        }
        let pause = !self.prefs.paused;
        if let Some(live) = &mut self.live {
            if let Err(error) = live.control(if pause { 'P' } else { 'R' }) {
                self.stop_transport();
                self.notice = error;
                self.refresh_tray();
                return;
            }
        }
        self.prefs.paused = pause;
        self.notice = match self.save_preferences() {
            Ok(()) if pause => "Presence monitoring paused.".into(),
            Ok(()) => RESUME_WAIT.into(),
            Err(error) => error,
        };
        self.refresh_tray();
        self.shortcut_feedback(ctx);
    }

    fn toggle_feature(&mut self, index: usize, ctx: &egui::Context) {
        if !shortcuts::supported(index) {
            return;
        }
        #[cfg(windows)]
        if index == shortcuts::OLED {
            if !self.input_demo {
                let enabled=!self.oled.settings.armed();
                if let Err(e)=self.oled.set_enabled(&self.paths,&self.worker_context(ctx),enabled){ self.notice=e; }
                self.refresh_tray();
            }
            return;
        }
        if index == 0 {
            self.toggle_presence(ctx);
            return;
        }
        #[cfg(windows)]
        if index == shortcuts::MEDIA {
            self.begin_media_toggle(ctx);
            self.refresh_tray();
            return;
        }
        let (key, title) = shortcuts::FEATURES[index];
        self.notice = match self.persist_feature(key) {
            Ok(enabled) => format!(
                "{} {}.",
                title.trim_start_matches("Toggle "),
                if enabled { "on" } else { "off" }
            ),
            Err(error) => error,
        };
        self.refresh_tray();
        self.shortcut_feedback(ctx);
    }

    fn persist_feature(&mut self, key: &str) -> Result<bool, String> {
        let _writer = native::profile_writer(&self.paths)?;
        let source = profile_source(&self.paths.profile)?;
        let mut saved = Profile(source.clone().unwrap_or_else(|| DEFAULT_PROFILE.into()));
        let mut grace_ms = self.prefs.lock_grace_ms;
        let (enabled, value) = match key {
            "away_action" => {
                let enable = saved.value(key) != "sleep";
                (enable, if enable { "sleep" } else { "os_idle" }.into())
            }
            "auto_lock_ms" => {
                let duration = saved.number(key);
                if duration > 0 {
                    grace_ms = duration;
                    (false, "0".into())
                } else {
                    let grace = if grace_ms > 0 {
                        grace_ms
                    } else {
                        30000
                    };
                    (true, grace.to_string())
                }
            }
            _ => {
                let enable = saved.value(key) != "true";
                (enable, enable.to_string())
            }
        };
        saved.set(key, &value);
        native::validate_and_write_locked(&self.paths, &saved.0, &_writer)?;
        // A stale editor with unsaved changes must stay stale. Never bless its
        // unrelated fields by advancing the comparison baseline under them.
        if self.profile.0 == self.profile_source.as_deref().unwrap_or(DEFAULT_PROFILE) {
            self.profile = saved.clone();
            self.profile_source = Some(saved.0.clone());
        } else {
            self.profile.set(key, &value);
            if self.profile_source == source {
                self.profile_source = Some(saved.0.clone());
            }
        }
        drop(_writer);
        self.reload_feature(&saved)?;
        if self.prefs.lock_grace_ms != grace_ms {
            self.prefs.lock_grace_ms = grace_ms;
            self.save_preferences().map_err(|e| format!("Profile changed but the remembered lock delay could not be saved. {e}"))?;
        }
        Ok(enabled)
    }

    fn reload_feature(&mut self, saved: &Profile) -> Result<(), String> {
        if let Some(live) = &mut self.live {
            live.control('C')?;
            live.display_policy = saved.display_policy(live.launch_route(), cfg!(windows));
        }
        Ok(())
    }

    fn camera_blocker(&self) -> Option<&'static str> {
        camera_test_blocker(self.camera_task.is_some(), self.live.is_some() && !self.prefs.paused,
            !self.profile.value("camera_device").is_empty(), !self.cameras.is_empty())
    }

    fn camera_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let heading = ui.strong("Camera presence checks");
        if self.jump_to_camera {
            self.jump_to_camera = false;
            heading.scroll_to_me(Some(egui::Align::TOP));
        }
        if !self.input_demo && !platform::live_supported() {
            muted(ui, "Live camera checks are available on Windows, macOS, and a signed-in KDE Plasma Wayland desktop.");
            return;
        }
        muted(ui, "The camera stays closed between checks. Test camera shows a result and timing without a video preview.");
        let blocked = self.camera_blocker();
        if let Some(reason) = blocked {
            ui.label(RichText::new(reason).color(colors(ui).amber));
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.camera_task.is_none(),
                    egui::Button::new("Find cameras"),
                )
                .clicked()
            {
                self.begin_camera_task(ctx, CameraSetup::Find);
            }
            if platform::SUPPORTED && ui
                .add_enabled(
                    self.camera_task.is_none(),
                    egui::Button::new(if cfg!(windows) {
                        "Open camera privacy settings"
                    } else {
                        "Grant camera access"
                    }),
                )
                .clicked()
            {
                self.begin_camera_task(ctx, CameraSetup::Permission);
            }
            if ui
                .add_enabled(
                    blocked.is_none() && self.camera_task.is_none(),
                    egui::Button::new("Test camera"),
                )
                .clicked()
            {
                self.begin_camera_task(ctx, CameraSetup::Test);
            }
        });
        let mut choice = self.profile.value("camera_device").to_owned();
        let title = self
            .cameras
            .iter()
            .find(|(id, _)| *id == choice)
            .map(|(_, label)| label.as_str())
            .unwrap_or(if choice.is_empty() {
                "Select a camera"
            } else {
                "Saved camera"
            });
        egui::ComboBox::from_id_salt("presence-camera")
            .selected_text(title)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut choice, String::new(), "No camera");
                for (id, label) in &self.cameras {
                    ui.selectable_value(&mut choice, id.clone(), label);
                }
            });
        if choice != self.profile.value("camera_device") {
            self.profile.set("camera_device", &choice);
            if !choice.is_empty() && self.notice == CAMERA_CHOICE {
                self.notice.clear();
                ctx.request_repaint();
            }
        }

        let mut master = self.profile.value("camera_master") == "true";
        if ui
            .checkbox(&mut master, self.shortcut_label("Use camera for presence checks", "camera_master"))
            .changed()
        {
            self.profile.set("camera_master", master);
        }
        if !master {
            muted(ui, "Automatic checks are off. Test camera uses your camera once.");
        } else if self.profile.value("away_action") == "os_idle" {
            muted(ui, "Your system controls the display. Automatic camera checks need a PresSense display action.");
        } else {
            muted(ui, "Checks run before supported display changes. They never sign you in.");
        }
        for (key, sensitivity, label) in [
            (
                "camera_pre_sleep",
                "camera_sleep_sensitivity",
                "Check when I step away",
            ),
            (
                "camera_pre_wake",
                "camera_wake_sensitivity",
                "Check when I return",
            ),
        ] {
            let mut enabled = self.profile.value(key) == "true";
            if ui
                .add_enabled(master, egui::Checkbox::new(&mut enabled, self.shortcut_label(label, key)))
                .changed()
            {
                self.profile.set(key, enabled);
            }
            ui.add_enabled_ui(master && enabled, |ui| {
                self.profile.slider(ui, sensitivity, "Sensitivity", 1..=100)
            });
        }
        ui.collapsing("Camera permissions and test tips", |ui| {
            if cfg!(windows) {
                muted(ui, "In Windows Settings > Privacy & security > Camera, check Camera access and Let desktop apps access your camera. Your organization may manage these settings.");
            } else if cfg!(target_os = "macos") {
                muted(
                    ui,
                    "Allow PresSense in System Settings > Privacy & Security > Camera.",
                );
            } else {
                muted(ui, "Select a USB camera and run Test camera. Linux uses your session’s existing video-device permissions. If access is denied, sign in locally and check your distribution’s video ACL or group.");
            }
            muted(ui, "Pause monitoring to test in normal lighting, including while leaning back. Higher sensitivity accepts more possible detections.");
        });
    }

    fn begin_camera_task(&mut self, ctx: &egui::Context, request: CameraSetup) {
        if self.input_demo {
            self.notice = match request {
                CameraSetup::Find => {
                    self.cameras = vec![("0".repeat(64), "Desk camera · simulated".into())];
                    "One simulated camera found."
                }
                CameraSetup::Permission => "Simulation uses no camera permission.",
                CameraSetup::Test => "Simulation · person detected. No camera was opened.",
            }.into();
            return;
        }
        let agent = self.paths.agent.clone();
        let selected = self.profile.value("camera_device").to_owned();
        let level = self
            .profile
            .number("camera_sleep_sensitivity")
            .clamp(1, 100);
        let wake_level = self.profile.number("camera_wake_sensitivity").clamp(1, 100);
        let (send, receive) = mpsc::channel();
        let repaint = self.worker_context(ctx);
        let launched = std::thread::Builder::new()
            .name("pressense-camera-setup".into())
            .spawn(move || {
                let result = match request {
                    CameraSetup::Find => match native::camera_devices(&agent) {
                        Ok(devices) => CameraSetupResult::Devices(devices),
                        Err(error) => CameraSetupResult::Notice(error),
                    },
                    CameraSetup::Permission => {
                        CameraSetupResult::Notice(native::camera_permission(&agent))
                    }
                    CameraSetup::Test => {
                        let mut timing = native::CameraTiming::default();
                        let message = native::test_camera(&agent, &selected, level, wake_level, &mut timing);
                        CameraSetupResult::Tested(message, timing)
                    }
                };
                let _ = send.send(result);
                repaint.request_repaint();
            });
        match launched {
            Ok(_) => {
                self.camera_task = Some(receive);
                self.notice = match request {
                    CameraSetup::Find => "Finding available cameras…",
                    CameraSetup::Permission if cfg!(windows) => {
                        "Opening Windows camera privacy settings…"
                    }
                    CameraSetup::Permission => "Waiting for macOS camera consent…",
                    CameraSetup::Test => "Checking the selected camera…",
                }
                .into();
            }
            Err(error) => self.notice = error.to_string(),
        }
    }

    fn worker_context(&self, ctx: &egui::Context) -> egui::Context {
        #[cfg(windows)]
        if let Some(owner) = &self.resident_context { return owner.clone(); }
        ctx.clone()
    }

    fn hide(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        if self.resident_context.is_some() { self.reset_view_review(); }
        self.hidden = true;
        self.tuning.stop();
        self.playing = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    #[cfg(not(windows))]
    fn stop_transport(&mut self) {
        if let Some(live) = self.live.take() { native::retire(move || drop(live)); }
    }

    fn latch_quit_if_no_tray(&mut self) {
        if self.tray.is_none() && !self.tray_quit_blocked() { self.closing = true; }
    }

    fn request_validated_close(&mut self, ctx: &egui::Context) {
        // The current close-request frame will run the guards itself.
        if ctx.input(|input| input.viewport().close_requested()) { return; }
        if self.closing {
            if self.wait_for_transport_close(ctx) { return; }
            #[cfg(windows)]
            if !self.display_ready_to_quit(ctx, Instant::now()) { return; }
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    #[cfg(windows)]
    fn display_ready_to_quit(&mut self, ctx: &egui::Context, now: Instant) -> bool {
        if !self.oled.restoring() && self.input_task.is_none() {
            self.display_quit_until = None;
            return true;
        }
        let until = *self.display_quit_until.get_or_insert(now + Duration::from_secs(3));
        if now >= until {
            self.closing = false;
            self.display_quit_until = None;
            self.pending_tray_reopen = self.hidden;
            self.notice = "Quit canceled because a display change is still finishing. PresSense kept its recovery information. Wait for the operation to finish before quitting again.".into();
        } else {
            self.notice = "Finishing display changes before closing.".into();
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        false
    }

    #[cfg(windows)]
    fn advance_dormant_quit(&mut self, ctx: &egui::Context, now: Instant) {
        if !self.closing {
            self.display_quit_until = None;
            return;
        }
        if !self.wait_for_transport_close(ctx) && self.display_ready_to_quit(ctx, now) {
            self.resident_exit_ready = true;
        }
    }

    fn wait_for_transport_close(&mut self, ctx: &egui::Context) -> bool {
        self.tuning.stop();
        self.stop_transport();
        if !native::retiring() {
            self.retire_deadline = None;
            return false;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        let until = self.retire_deadline.get_or_insert_with(|| Instant::now() + Duration::from_secs(3));
        if Instant::now() >= *until {
            self.closing = false;
            self.retire_deadline = None;
            self.pending_tray_reopen = self.hidden;
            self.notice = "Could not confirm the radar helper closed. Quit canceled. If it remains blocked, use your system’s process manager to close PresSense. Confirm its radar helper has exited before reopening.".into();
        } else {
            self.closing = true;
            ctx.request_repaint_after(Duration::from_millis(50));
            self.notice = "Waiting for the radar helper to close…".into();
        }
        true
    }

    fn restore(&mut self) {
        #[cfg(windows)]
        {self.display_start=None;
            if let Some(job)=&mut self.monitor_drain{job.resume=false;}
        }
        self.tuning.stop();
        self.stop_transport();
        self.replay = None;
        self.playing = None;
        self.notice = if native::retiring() {
            "Waiting for the radar helper to close…"
        } else {
            "Monitoring stopped. PresSense cleared its display action."
        }.into();
        self.refresh_tray();
    }

    pub fn use_recording(&mut self, timeline: Vec<(u64, Event)>) {
        self.recording = Some(timeline);
        self.demo();
    }

    fn demo(&mut self) {
        self.stop_transport();
        self.refresh_tray();
        match self.recording.clone().map(Ok).unwrap_or_else(|| native::replay(&self.paths.agent)) {
            Ok(timeline) => {
                self.replay = Some(Replay {
                    timeline,
                    stale: replay_timeout(self.recording.is_some()),
                    start: Instant::now(),
                    cursor: 0,
                    sensor: Sensor::default(),
                });
                self.notice.clear();
            }
            Err(error) => self.notice = error,
        }
    }

    fn save_preferences(&mut self) -> Result<(), String> {
        // Pause, setup and shortcuts must not commit an unrelated invalid display edit.
        let mut prefs = self.saved_prefs.clone();
        prefs.port.clone_from(&self.prefs.port);
        prefs.lock_grace_ms = self.prefs.lock_grace_ms;
        prefs.paused = self.prefs.paused;
        if prefs == self.saved_prefs { return Ok(()); }
        let _writer = native::profile_writer(&self.paths)?;
        check_preferences_revision(&self.paths.prefs, &self.saved_prefs)?;
        let bytes = serde_json::to_vec_pretty(&prefs).map_err(|error| error.to_string())?;
        if bytes.len() > 4096 { return Err("Settings exceed the profile size limit.".into()); }
        native::save_file(&self.paths.prefs, &bytes)?;
        self.saved_prefs = prefs;
        Ok(())
    }

    fn start(&mut self, ctx: &egui::Context) {
        if self.input_demo {
            self.notice = "Exit demo mode before connecting a physical radar.".into();
            return;
        }
        if self.tuning.validation.active() {
            self.notice = "Finish or cancel verification before starting monitoring.".into();
            return;
        }
        self.tuning.stop();
        if self.live.is_some() || self.wizard.open {
            return;
        }
        self.replay = None;
        #[cfg(windows)]
        {
            if self.radar_port().is_empty(){self.notice="Select a USB serial data port in Devices first.".into();return}
            self.begin_checked_start(ctx);
            return;
        }
        #[cfg(not(windows))]
        {
        let result = (|| {
            if !platform::live_supported() {
                return Err("Live monitoring on Linux requires KDE Plasma on Wayland.".into());
            }
            if self.radar_port().is_empty() {
                return Err("Select a USB serial data port in Devices first.".into());
            }
            if !self.paths.profile.is_file() {
                if self.profile_source.is_some() {
                    return Err("The saved profile is missing. Reopen PresSense before starting monitoring.".into());
                }
                native::save_profile(&self.paths, &self.profile.0)?;
                self.profile_source = Some(self.profile.0.clone());
            }
            self.launch_monitor(ctx)
        })();
        self.attach_monitor(result);
        }
    }

    fn launch_monitor(&mut self, ctx:&egui::Context)->Result<Live,String>{
            let actual = Profile(local_profile(&self.paths.profile)?);
            let stale = Duration::from_millis(actual.number("stale_ms").clamp(200, 10000));
            self.save_preferences()?;
            let mut launch = self.prefs.clone();
            launch.port = self.radar_port().to_owned();
            Live::start(
                &self.paths,
                &launch,
                stale,
                actual.display_policy(&launch, cfg!(windows)),
                &self.worker_context(ctx),
            )
    }

    fn attach_monitor(&mut self, result:Result<Live,String>) {
        match result {
            Ok(mut live) => {
                if self.prefs.paused {
                    if let Err(error) = live.control('P') {
                        native::retire(move || drop(live));
                        self.notice = error;
                        return;
                    }
                }
                self.live_ids = self.selected_ids().to_vec();
                self.live = Some(live);
                self.notice.clear();
                self.refresh_tray();
            }
            Err(error) => self.notice = error,
        }
    }

    fn set_banner_style(&self, ctx: &egui::Context) {
        banner_style(ctx, self.applied_appearance, self.match_theme, self.appearance == Appearance::System);
        #[cfg(windows)]
        if let Some(owner) = &self.resident_context {
            banner_style(owner, self.applied_appearance, self.match_theme, self.appearance == Appearance::System);
        }
    }

    fn settings_changed(&self) -> bool {
        let saved = &self.saved_prefs;
        self.profile.0 != self.profile_source.as_deref().unwrap_or(DEFAULT_PROFILE)
            || self.prefs.overlay != saved.overlay || self.prefs.groups != saved.groups
            || self.prefs.tray != saved.tray || self.prefs.start_at_login != saved.start_at_login
            || self.alert_draft != saved.notifications
            || self.shortcut_draft.iter().any(|(k, v)| saved.shortcuts.get(k).map_or(!v.is_empty(), |old| old != v))
    }

    #[cfg(not(windows))]
    fn scan_displays(&mut self) -> Result<(), String> {
        #[cfg(windows)]
        { self.display_scan = None; }
        self.displays_checked = false;
        self.display_choices.clear();
        self.displays.clear();
        self.group_ids.clear();
        let out = native::output(native::command(&self.paths.agent).arg("monitors"))
            .map_err(|_| "Display discovery failed. Check the desktop session and list displays again.")?;
        self.install_displays(Self::parse_displays(&out.stdout)?);
        Ok(())
    }

    fn parse_displays(output: &[u8]) -> Result<Vec<(String,String)>,String> {
        let text = std::str::from_utf8(output).map_err(|_| "Invalid display list.")?;
        let choices = if cfg!(windows) {
            inputs::monitors(text)
        } else { unix_displays(text, cfg!(target_os = "macos")) };
        if choices.is_empty() || (cfg!(windows) && choices.len() != text.lines().count()) {
            return Err("Cannot identify every active display. Check for missing or cloned screens and list displays again.".into());
        }
        Ok(choices)
    }

    fn install_displays(&mut self, choices: Vec<(String,String)>) {
        self.group_ids.clear();
        self.displays.clear();
        self.displays_checked = true;
        for (label, id) in &choices {
            self.display_names.insert(id.to_ascii_lowercase(), label.clone());
        }
        self.display_choices = choices;
    }

    fn select_all_displays(&mut self) -> Result<(), String> {
        use sha2::{Digest, Sha256};
        if !self.displays_checked || !(2..=16).contains(&self.display_choices.len()) {
            return Err("List between 2 and 16 unique displays first.".into());
        }
        let mut ids = Vec::new();
        let mut plan = String::new();
        for (_, id) in &self.display_choices {
            if id.is_empty() || id.contains('"') || id.chars().any(char::is_control)
                || ids.iter().any(|prior: &String| prior.eq_ignore_ascii_case(id)) {
                return Err("A display identifier is ambiguous. List displays again.".into());
            }
            plan.push_str(&format!("display \"{id}\" \"-\" \"-\"\n"));
            ids.push(id.clone());
        }
        // A different selection must never modify a running agent's manifest.
        let filename = format!("displays-{}.groups", hex::encode(Sha256::digest(plan.as_bytes())));
        let file = self.paths.root.join(filename);
        let path = file.to_str().ok_or("Cannot represent the local group path.")?;
        if native::read(&file, 65536)?.as_deref() != Some(plan.as_bytes()) {
            native::save_file(&file, plan.as_bytes())?;
        }
        self.prefs.groups = path.to_owned();
        self.prefs.overlay.clear();
        self.group_ids = ids;
        self.displays.clear();
        Ok(())
    }

    #[cfg(not(windows))]
    fn validate_group(&mut self, profile: &str) -> Result<(), String> {
        self.group_ids.clear();
        self.displays.clear();
        if self.prefs.groups.is_empty() { return Ok(()); }
        let result = native::with_profile(profile, |file| {
            native::output(native::command(&self.paths.agent).arg("display-plan").arg(file).arg(&self.prefs.groups))
        }).map_err(|_| "Invalid display group. Check the file, unique display IDs and referenced profiles.")?;
        self.install_group(result.stdout)
    }

    fn install_group(&mut self, bytes: Vec<u8>) -> Result<(),String>{
        let plan = String::from_utf8(bytes).map_err(|_| "Unreadable group plan.")?;
        self.group_ids = plan.lines().map(|line| line.rsplit_once("  opacity=")
            .map(|(id, _)| id.to_owned()).ok_or("Unrecognized group plan."))
            .collect::<Result<Vec<_>, _>>()?;
        self.displays = plan;
        Ok(())
    }

    #[cfg(windows)]
    fn invalidate_display_view(&mut self) {
        self.display_view = None;
        self.displays_checked = false;
        self.display_scan = None;
    }

    #[cfg(windows)]
    fn display_refresh_due(&mut self, focused: bool) -> bool {
        if !focused {
            if self.display_view.is_some() { self.invalidate_display_view(); }
            return false;
        }
        if self.input_task.is_some() { return false; }
        if self.display_view == Some(self.page) { return false; }
        self.display_view = Some(self.page);
        if !matches!(self.page, Page::Live | Page::Settings | Page::Devices) { return false; }

        // Recheck presence coverage on entry. OLED-only navigation keeps the
        // last verified list until focus loss or a display-change notification.
        let coverage = !self.prefs.overlay.is_empty() || !self.prefs.groups.is_empty()
            || (self.live.is_some() && !self.live_ids.is_empty());
        if coverage { self.displays_checked = false; }
        let screens = self.page == Page::Settings
            && (!self.oled.settings.screens.is_empty() || !self.display_names.is_empty());
        !self.displays_checked && (coverage || screens) && !self.display_retry_required
            && self.display_scan.is_none()
    }

    #[cfg(windows)]
    fn refresh_display_view(&mut self, focused: bool, ctx: &egui::Context) {
        if !self.input_demo && self.display_refresh_due(focused) {
            self.request_displays(ctx, false);
        }
    }

    fn selected_ids(&self) -> &[String] {
        if self.prefs.groups.is_empty() && !self.prefs.overlay.is_empty() {
            std::slice::from_ref(&self.prefs.overlay)
        } else if self.prefs.overlay.is_empty() { &self.group_ids } else { &[] }
    }

    fn selection_problem(&self, ids: &[String]) -> Option<String> {
        if !self.displays_checked { return Some("List displays to check coverage.".into()); }
        let missing = ids.iter().find(|id| !self.display_choices.iter()
            .any(|(_, active)| active.eq_ignore_ascii_case(id)))?;
        let label = self.display_names.get(&missing.to_ascii_lowercase()).unwrap_or(missing);
        let clear = if ids.len() > 1 || !self.prefs.groups.is_empty() { "Clear group" } else { "Clear single display" };
        let next = if let [(name, _)] = self.display_choices.as_slice() {
            format!("choose {name}")
        } else { "select the active displays".into() };
        Some(format!("{MISSING_DISPLAY}{label}. OS idle while the layout is incomplete. Reconnect it or open Settings, select {clear} and {next}."))
    }

    fn live_display_summary(&self) -> Option<String> {
        let policy = self.live.as_ref()?.display_policy;
        if !cfg!(windows) || !matches!(policy, "System Screensaver configured" | "Sleep & wake configured") {
            return Some(policy.into());
        }
        if let Some(reason) = self.selection_problem(&self.live_ids) { return Some(reason); }
        if !self.covers_displays(&self.live_ids) { return Some("Display layout changed · select all active displays in Settings".into()); }
        Some(format!("{policy} · last display check"))
    }

    fn all_displays_selected(&self) -> bool { self.covers_displays(self.selected_ids()) }

    fn covers_displays(&self, ids: &[String]) -> bool {
        self.displays_checked && !self.display_choices.is_empty() && self.display_choices.len() == ids.len() && self.display_choices.iter()
            .all(|(_, id)| ids.iter().any(|selected| selected.eq_ignore_ascii_case(id)))
    }

    fn require_coverage(&self) -> Result<(),String>{
        if !self.all_displays_selected() {
            return Err(self.selection_problem(self.selected_ids()).unwrap_or_else(||
                "Incomplete display selection. In Settings select all active displays or choose OS idle.".into()));
        }
        Ok(())
    }

    fn check_saver(status:&[u8]) -> Result<(),String>{
        if !saver_configured(&String::from_utf8_lossy(status)) {
            return Err("The screensaver is unavailable. Check Windows screensaver in Settings or choose OS idle.".into());
        }
        Ok(())
    }

    fn save(&mut self, ctx: &egui::Context) {
        self.save_ready(ctx, #[cfg(windows)] None);
    }

    fn save_ready(&mut self, ctx: &egui::Context, #[cfg(windows)] proof: Option<&prepared::Prepared>) {
        #[cfg(windows)]
        let checked = proof.is_some();
        #[cfg(not(windows))]
        let checked = false;
        let route = self.prefs.overlay != self.saved_prefs.overlay || self.prefs.groups != self.saved_prefs.groups;
        let profile_changed = self.profile.0 != self.profile_source.as_deref().unwrap_or(DEFAULT_PROFILE);
        let write_profile = route || profile_changed;
        #[cfg(windows)]
        let media_reload = proof.filter(|p| p.media_only());
        #[cfg(windows)]
        let restart = write_profile && media_reload.is_none();
        #[cfg(not(windows))]
        let restart = write_profile;
        #[cfg(windows)]
        if write_profile && !checked && !self.input_demo {
            self.begin_display_save(ctx);
            return;
        }
        let demo = self.input_demo;
        let expected = self.profile_source.clone();
        let previous = self.active_keys.clone();
        let proposed = inputs::bindings(&self.shortcut_draft, &self.input_targets);
        let paths = self.paths.clone();
        let profile = self.profile.0.clone();
        let mut prefs = self.prefs.clone();
        prefs.notifications = self.alert_draft;
        prefs.shortcuts.clone_from(&self.shortcut_draft);
        prefs.shortcuts.retain(|key, value| !value.is_empty() || self.saved_prefs.shortcuts.contains_key(key));
        let keys_changed = prefs.shortcuts != self.saved_prefs.shortcuts;
        let alerts_changed = prefs.notifications != self.saved_prefs.notifications;
        let tray_changed = prefs.tray != self.saved_prefs.tray;
        let edit = write_profile.then_some(ProfileEdit { draft: &profile, expected: expected.as_deref() });
        let result = save_settings(
            &paths, edit, &prefs,
            |file, groups| {
                #[cfg(windows)]
                if let Some(ready) = proof {return ready.check_draft(file,groups)}
                native::output(&mut profile_check(&paths.agent, file, if demo { "" } else { groups })).map(|_| ())
            },
            |restore| {
                if !restore { check_preferences_revision(&paths.prefs, &self.saved_prefs)?; }
                if !keys_changed { return Ok(()); }
                if demo { return shortcuts::validate(&proposed); }
                let keys = if restore { &previous } else { &proposed };
                if self.replace_shortcuts(keys.clone(), self.input_epoch, ctx) {
                    Ok(())
                } else {
                    Err(self.notice.clone())
                }
            },
        );
        match result {
            Ok(()) => {
                if write_profile { self.profile_source = Some(profile); }
                self.saved_prefs = prefs.clone();
                self.prefs.notifications = prefs.notifications;
                self.prefs.shortcuts = prefs.shortcuts;
                if demo {
                    self.notice = "Saved in temporary simulation only. Shortcuts are not registered.".into();
                    return;
                }
                if tray_changed { self.apply_tray(); }
                if keys_changed { self.refresh_tray_inputs(); }
                if !restart && self.live.is_some() && (write_profile || alerts_changed) {
                    // Revoke media first. A failed update must not suppress the other one.
                    #[cfg(windows)]
                    let media_error = media_reload.and_then(|media| self.reload_feature(&media.profile).err());
                    #[cfg(not(windows))]
                    let media_error: Option<String> = None;
                    let alert_error = if alerts_changed {
                        self.alert_preview = None;
                        let repaint = self.worker_context(ctx);
                        self.live.as_mut().and_then(|live| live.configure_alerts(self.alert_draft, &repaint).err())
                    } else {
                        None
                    };
                    if write_profile || alert_error.is_some() {
                        self.notice = match (media_error, alert_error) {
                            (Some(m), Some(a)) => format!("Saved, but monitoring could not reload media settings ({m}) or update alerts ({a}). Restart monitoring."),
                            (Some(m), None) => format!("Saved, but monitoring could not reload media settings. {m} Restart monitoring."),
                            (None, Some(a)) => format!("Saved, but live alerts could not update. {a} Restart monitoring."),
                            (None, None) => "Media setting saved.".into(),
                        };
                        self.refresh_tray();
                        return;
                    }
                }
                if restart && !self.closing && self.live.is_some() {
                    #[cfg(windows)]
                    if checked {
                        self.retire_monitor(ctx);
                        return;
                    }
                    let previous = self.radar_port().to_owned();
                    self.live.take();
                    if self.radar_port() != previous {
                        self.notice = "Settings saved. Monitoring stopped because the detected bridge changed. Choose a port in Devices.".into();
                        self.refresh_tray();
                        return;
                    }
                    self.start(ctx);
                    if self.live.is_none() {
                        return;
                    }
                }
                if self.notice.is_empty() || !tray_changed || !self.prefs.tray || self.tray.is_some() {
                    self.notice = "Profile saved on this computer.".into();
                }
                if tray_changed || keys_changed || write_profile { self.refresh_tray(); }
            }
            Err(error) => self.notice = error,
        }
    }

    fn flush_edits(&mut self, ctx: &egui::Context) {
        self.autosave.due = None;
        #[cfg(windows)]
        if self.autosave.settings {
            if self.display_save.take().is_some_and(|save| save.is_media()) {
                self.notice = "Settings edits replaced the pending media shortcut.".into();
            }
            let route=self.prefs.overlay!=self.saved_prefs.overlay || self.prefs.groups!=self.saved_prefs.groups;
            let profile=self.profile.0!=self.profile_source.as_deref().unwrap_or(DEFAULT_PROFILE);
            if !self.input_demo && (route || profile){
                self.autosave.settings=false;
                self.begin_display_save(ctx);
                return;
            }
        }
        if std::mem::take(&mut self.autosave.settings) {
            if self.notice.starts_with("Some changes could not be saved.") { self.notice.clear(); }
            if self.settings_changed() || self.prefs.port != self.saved_prefs.port {
                let previous = std::mem::take(&mut self.notice);
                self.save(ctx);
                if self.save_feedback() {
                    if previous != self.autosave.error && !previous.starts_with("Settings not saved.") && !previous.starts_with("Could not save") {
                        self.notice = previous;
                    } else {
                        self.notice.clear();
                    }
                }
            }
            if self.notice == self.autosave.error && !self.settings_changed() && self.prefs.port == self.saved_prefs.port {
                self.notice.clear();
            }
            self.autosave.error = if self.settings_changed() || self.prefs.port != self.saved_prefs.port {
                self.notice.clone()
            } else { String::new() };
        }
        if std::mem::take(&mut self.autosave.inputs) {
            self.commit_inputs(ctx);
            if self.input_targets == self.input_draft && self.notice.starts_with("Some changes could not be saved.") {
                self.notice.clear();
            }
        }
        ctx.request_repaint();
    }

    fn can_close_after_edits(&mut self, ctx: &egui::Context) -> bool {
        self.flush_edits(ctx);
        #[cfg(windows)]
        if self.display_save.is_some() {
            self.display_close.request(self.closing);
            self.closing=false;
            self.notice="Checking displays before saving…".into();
            return false;
        }
        let reason = if !self.autosave.error.is_empty() {
            &self.autosave.error
        } else if self.input_targets != self.input_draft {
            &self.autosave.input_error
        } else {
            return true;
        };
        self.notice = format!("Some changes could not be saved. {reason} Correct the issue or quit without those changes.");
        self.closing = false;
        false
    }

    fn tick_edits(&mut self, ctx: &egui::Context, now: Instant) {
        if let Some(due) = self.autosave.due {
            if now >= due && !ctx.input(|i| i.pointer.primary_down()) {
                self.flush_edits(ctx);
            } else {
                ctx.request_repaint_after(due.saturating_duration_since(now).max(Duration::from_millis(40)));
            }
        }
    }

    fn preview_worker(&self) -> Option<&crate::alerts::Worker> {
        self.live.as_ref().and_then(|live| live.alerts.as_ref()).or(self.alert_preview.as_ref())
    }

    fn notification_theme(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut follow = self.match_theme;
        if ui.checkbox(&mut follow, "Match PresSense theme").changed() {
            let result = if self.input_demo { Ok(()) } else {
                native::save_file(&self.paths.root.join("notification-theme"),
                    if follow { b"match" } else { b"neutral" })
            };
            match result {
                Ok(()) => {
                    self.match_theme = follow;
                    self.set_banner_style(ctx);
                    ctx.request_repaint();
                }
                Err(error) => self.notice = error,
            }
        }
        muted(ui, "Turn off for neutral colors. System alerts use your system theme.");
    }

    fn request_alert_preview(&mut self, ctx: &egui::Context) -> Result<(),String> {
        if self.preview_worker().is_none() {
            self.alert_preview = Some(crate::alerts::Worker::preview_only(self.worker_context(ctx))?);
        }
        if let Some(worker) = self.preview_worker() { worker.preview(Some(self.alert_draft)); }
        ctx.request_repaint();
        Ok(())
    }

    fn notification_preview(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.input_demo {
            muted(ui, "Notification previews are off in simulation.");
            return;
        }
        let running = self.preview_worker().is_some_and(|worker| worker.previewing());
        if running {
            if ui.button("Cancel preview").clicked() {
                if let Some(worker) = self.preview_worker() { worker.preview(None); }
            }
        } else {
            if !self.alert_draft.enabled() {
                muted(ui, "Try a five-second on-screen countdown without turning alerts on.");
            } else {
                muted(ui, "In app and On screen count down for five seconds. System alert sends one test banner that may remain afterward.");
            }
            let ready = self.autosave.due.is_none() && self.alert_draft == self.saved_prefs.notifications;
            if ui.add_enabled(ready, egui::Button::new("Preview notification")).clicked() {
                if let Err(error) = self.request_alert_preview(ctx) { self.notice = error; }
            }
        }
        if let Some(worker) = self.preview_worker() { worker.status(ui); }
    }

    fn sync_view(&mut self, ctx: &egui::Context) -> View {
        let view = ctx.input(|input| View {
            selected: self.page == Page::Live,
            focused: input.viewport().focused.unwrap_or(input.focused),
            minimized: input.viewport().minimized.unwrap_or(false),
            hidden: self.hidden || self.closing,
            closing: input.viewport().close_requested(),
        });
        if let Some(live) = &mut self.live {
            if let Err(error) = live.view(view.active()) {
                self.stop_transport();
                self.notice = error;
                self.refresh_tray();
            }
        }
        view
    }

    fn status(&self, now: Instant) -> Observation {
        if let Some(live) = &self.live {
            if let Ok(inbox) = live.inbox.lock() {
                return inbox.sensor.observation(now, live.stale);
            }
        }
        if let Some(replay) = &self.replay {
            return replay.sensor.observation(now, replay.stale);
        }
        Observation::default()
    }

    fn overview(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        view: bool,
        observation: Observation,
    ) {
        let Observation { link, frame: reading, age, detail, calibration, .. } = observation;
        ui.heading(RichText::new("Presence overview").size(30.));
        let demo = self.replay.is_some();
        let detail = detail.filter(|_| view && (demo || !self.prefs.paused));
        let calibration = calibration.filter(|_| show_native_calibration(view, demo, self.live.is_some(), self.prefs.paused));
        let port = self.radar_port();
        let selected = if self.prefs.port.is_empty() {
            format!("Detected radar port · {port}")
        } else {
            format!("Selected radar port · {port}")
        };
        let paused = self.prefs.paused && self.live.is_some();
        let hidden = !view && !paused && (self.live.is_some() || demo);
        let (title, reason, next) = match (link, reading.map(|r| r.presence)) {
            _ if paused =>
                ("Paused", "The radar stays connected while monitoring is paused.", "Resume here or use Stop monitoring in Tune to release it."),
            _ if hidden =>
                ("Telemetry hidden", "The dashboard only receives reports while focused.", "Focus this window for a fresh report."),
            (Link::Held, _) =>
                ("Session held", "The desktop session is inactive or paused.", "Return to the local session to resume."),
            _ if link == Link::Stale || observation.interrupted =>
                ("Signal lost", "Radar reports stopped. Retrying automatically.", "Check the bridge, USB cable and KVM routing."),
            (_, Some(Presence::Present)) =>
                ("Present", "The radar detects someone here.", "Monitoring is active."),
            (_, Some(Presence::Pending)) =>
                ("Checking absence", "Waiting to confirm you’ve stepped away.", "If the radar detects you again, the timer stops."),
            (_, Some(Presence::Away)) =>
                ("Away", "The absence delay has passed.", "Monitoring for your return."),
            _ if demo =>
                ("Waiting for replay", "Example reports are playing.", "Watch the next state transition."),
            _ if self.live.is_some() =>
                (if observation.rechecking { "Rechecking radar" } else { "Waiting for radar" },
                 "Waiting for a fresh, validated report. Retrying automatically.",
                 "Check the bridge, USB data cable and port in Devices if reports do not arrive."),
            _ if self.prefs.port == "auto" =>
                ("Monitoring off", "Automatic bridge selection.", "Choose a specific port in Devices to validate it."),
            _ if !port.is_empty() =>
                ("Monitoring off", selected.as_str(), if !self.ports.iter().any(|p|p==port) {
                    "Port not listed. Refresh Devices and check USB."
                } else if self.wizard.source(self.radar_port()).verified.is_some() {
                    "Last setup check passed this session. Start monitoring when ready."
                } else {
                    "Unchecked this session. Use Validate bridge & radar in Devices."
                }),
            _ =>
                ("Monitoring off", "Connect your radar to get started.", "No sensor yet? Try the demo."),
        };
        let color = colors(ui);
        Frame::new().fill(color.hero).corner_radius(18).inner_margin(22)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let compact = ui.available_width() < 535.;
                let body = |ui: &mut egui::Ui| {
                    ui.label(RichText::new(if demo { "SIMULATED RADAR" } else { "PRESENCE STATE" }).size(11.).strong().color(color.mint));
                    ui.label(RichText::new(title).size(if compact { 31. } else { 40. }).strong());
                    muted(ui, reason);
                    ui.label(RichText::new(next).strong());
                    if view && (demo || self.live.is_some() && !self.prefs.paused) {
                        if let Some(age) = age {
                            let age_label = if link == Link::Stale {
                                format!("stale · at least {} ms ago", age.as_millis())
                            } else {
                                format!("fresh · {} ms ago", age.as_millis())
                            };
                            muted(ui, &format!("Radar update · {age_label}"));
                        } else if link != Link::Held && !observation.interrupted {
                            muted(ui, "Waiting for the next radar update");
                        }
                    }
                    if let Some((received, detail)) = detail {
                        muted(ui, match detail.reason {
                            "motion" => "Evidence: motion gate",
                            "still" => "Evidence: still gate",
                            "no-evidence" => "Evidence: below saved thresholds",
                            "absence" => "Evidence: absence qualified",
                            _ => "Evidence: native radar classifier",
                        });
                        if detail.transition != "none" {
                            let remaining = Duration::from_millis(detail.remaining).saturating_sub(received.elapsed());
                            let name = if detail.transition == "return" { "Return debounce" } else { "Absence delay" };
                            if remaining.is_zero() {
                                muted(ui, &format!("{name} · waiting for fresh confirmation"));
                            } else {
                                muted(ui, &format!("{name} pending · {:.1}s", remaining.as_secs_f32()));
                                ctx.request_repaint_after(remaining.min(Duration::from_millis(250)));
                            }
                        }
                        if detail.verifying != "none" {
                            muted(ui, if detail.verifying == "wake" { "Camera verifying return" } else { "Camera verifying absence" });
                        }
                    }
                    if let Some((received, calibration)) = calibration {
                        let (mode, description) = calibration_mode_copy(calibration.mode);
                        ui.label(mode).on_hover_text(description);
                        if calibration.mode == crate::telemetry::CalibrationMode::Active {
                            if let Some(pose) = calibration.pose {
                                muted(ui, &format!("Detected posture · {}", calibration_pose_name(pose)));
                            }
                            if let Some(pending) = calibration.pending {
                                let left = Duration::from_millis(calibration.remaining).saturating_sub(received.elapsed());
                                let pending = calibration_pose_name(pending);
                                if left.is_zero() {
                                    muted(ui, &format!("{pending} pending · waiting for a fresh report."));
                                } else {
                                    muted(ui, &format!("{pending} pending · {:.1}s", left.as_secs_f32()));
                                    ctx.request_repaint_after(left.min(Duration::from_millis(250)));
                                }
                            }
                        }
                    } else if self.profile_source.as_deref().is_some_and(crate::posture_holdout::has_saved_fields) {
                        muted(ui, "Learned model saved · no fresh native activation report.");
                    }
                    if self.tuning.dirty() { muted(ui, "Tune draft unapplied. Monitoring uses saved settings."); }
                };
                if compact {
                    body(ui);
                } else {
                    ui.columns(2, |columns| {
                        body(&mut columns[0]);
                        radar_mark(&mut columns[1], reading);
                    });
                }
                ui.add_space(8.);
                ui.horizontal_wrapped(|ui| {
                    if self.live.is_some() {
                        let label = self.shortcut_label(self.monitoring_menu().action(), "pause");
                        if action(ui, &label) { self.toggle_presence(ctx); }
                    } else if demo {
                        if ui.button("Stop demo").clicked() { self.restore(); }
                    } else if self.radar_port().is_empty() {
                        if action(ui, "Set up radar") { self.navigate(Page::Devices); }
                    } else if !self.input_demo && platform::live_supported() && action(ui, &self.shortcut_label("Start monitoring", "pause")) {
                        self.toggle_presence(ctx);
                    }
                    if self.live.is_none() && !demo && ui.button("Try safe demo").clicked() { self.demo(); }
                    if action(ui, "Tune presence") { self.navigate(Page::Tune); }
                });
            });
        ui.add_space(12.);
        let ownership = match link {
            Link::Tracking if self.recording.is_some() => "Local replay",
            Link::Tracking if demo => "Synthetic replay",
            Link::Tracking => "Local bridge",
            Link::Held => "Suspended",
            Link::Validating => "Validating",
            _ => "None",
        };
        let gate = reading.and_then(|f| f.gate).map_or("—".into(), |gate| format!("Gate {gate}"));
        let fault = reading.is_some_and(|frame| !frame.display_ok);
        let summary = self.live_display_summary();
        let policy = if fault && summary.as_deref().is_some_and(|s| s.contains("configured")) {
            Some("Display action unavailable")
        } else { summary.as_deref() };
        if hidden {
            let masked = "Hidden while unfocused";
            overview_metrics(ui, masked, masked, Some(masked), demo, false);
        } else {
            overview_metrics(ui, ownership, &gate, policy, demo, fault);
        }
        if view {
            if let Some(reading) = reading {
                card(ui, |ui| {
                    ui.strong("Motion and still energy by gate");
                    graph(ui, Some(reading));
                });
            }
            if let Some(check) = self.live.as_ref().and_then(|live| live.inbox.lock().ok()?.sensor.camera) {
                muted(ui, &format!("Camera before {} · {} · {} ms", check.phase, check.result, check.elapsed));
            }
        }
        egui::CollapsingHeader::new("Local diagnostics").show(ui, |ui| {
            egui::CollapsingHeader::new("Tray and window events").show(ui, |ui| {
                for (stage, event) in self.window_route.events() { ui.label(format!("{stage} · {event}")); }
            });
            if !self.input_demo && self.sharing.is_none() {
                muted(ui, "Share a local snapshot for 60 seconds. Includes Windows test timings and optional radar event counts and times. No images or device names.");
                if ui.button("Share redacted diagnostics").clicked() {
                    let transport = self.live.as_ref().and_then(|live| live.inbox.lock().ok().map(|i| i.snapshot(link)));
                    match crate::diagnostics::Share::begin(&self.camera_timing, transport) {
                        Ok(share) => { self.sharing = Some(share); ctx.request_repaint(); }
                        Err(_) => self.notice = "Could not create a temporary local report.".into(),
                    }
                }
            }
            if let Some(live) = self.live.as_ref().filter(|_| view) {
                let now = Instant::now();
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Trace radar for 15 seconds").clicked() {
                        if let Ok(mut inbox) = live.inbox.lock() { inbox.trace.begin(now); }
                    }
                    if ui.button("Inspect transport").clicked() {
                        if let Ok(mut inbox) = live.inbox.lock() {
                            inbox.trace.snapshot = Some(inbox.report(link, false));
                        }
                    }
                    if ui.button("Stop and clear trace").clicked() {
                        if let Ok(mut inbox) = live.inbox.lock() { inbox.trace.clear(); }
                    }
                });
                if let Ok(trace) = live.inbox.lock().map(|inbox| inbox.trace.clone()) {
                    if let Some(snapshot) = &trace.snapshot {
                        ui.monospace(snapshot);
                    }
                    if trace.recording(now) {
                        ctx.request_repaint_after(Duration::from_secs(1));
                        muted(ui, "Observing decoded reports. Leaving this view clears the trace.");
                    }
                    if !trace.rows.is_empty() {
                        let text = trace.rows.join("\n");
                        let mut report = text.as_str();
                        ui.add(egui::TextEdit::multiline(&mut report).desired_rows(6).font(egui::TextStyle::Monospace));
                    }
                }
            }

        });
    }

    fn saved_learned_readout(&self, now: Instant) -> crate::saved_posture_preview::SavedReadout {
        let source = self.wizard.source(self.radar_port());
        self.tuning.saved_posture_readout(now, &source,
            self.input_demo || self.sim_preview.is_some() || self.replay.is_some(),
            self.tuning.based_on(self.profile_source.as_deref()))
    }

    fn describe_saved_preview(ui: &mut egui::Ui, reading: crate::calibrated_model::Observation) {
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

    fn tuning_readout(&self, ui: &mut egui::Ui, now: Instant) {
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            let validation = &self.tuning.validation;
            if !validation.active() && validation.learned_mode() && validation.frozen == self.tuning.draft
                && !self.tuning.has_live() && self.sim_preview.is_none() && !self.input_demo {
                if let Some(review) = &validation.learned_review {
                    ui.strong(if review.continuous_match() { "Learned holdout passed" } else { "Learned holdout did not pass" });
                    muted(ui, "Preview stopped after verification. Review the recorded results below.");
                    return;
                }
            }
            ui.horizontal_wrapped(|ui| {
                if self.tuning.posture_preview.active() {
                    ui.strong("Posture fit ready · review below");
                } else if self.tuning.posture_preview.note.is_some() {
                    ui.strong("Check the posture fit message below");
                }
                if self.sim_preview.is_some() && self.recording.is_some() {
                    ui.strong(if self.tuning.frame.is_some() { "Local replay · practice only" } else { "Local replay · waiting for radar" });
                } else if self.sim_preview.is_some() { ui.strong(self.tuning.practice_label(now)); }
                else { ui.strong(self.tuning.preview_label()); }
                if let Some(age) = self.tuning.report_age(now) {
                    muted(ui, &format!("Engineering sample · {} ms ago", age.as_millis()));
                }
                if self.tuning.setup.candidate_in_draft {
                    let accepted = self.tuning.draft.as_ref().is_some_and(|draft| self.tuning.validation.approves(draft, &self.wizard.source(self.radar_port())));
                    muted(ui, if accepted { "Fitted draft · verification accepted" } else { "Fitted draft loaded · Apply locked" });
                }
            });
            let learned_saved = self.tuning.saved_learned();
            match self.saved_learned_readout(now) {
                crate::saved_posture_preview::SavedReadout::Preview(reading) => Self::describe_saved_preview(ui, reading),
                crate::saved_posture_preview::SavedReadout::Unavailable(reason) => {
                    ui.strong("Saved learned verdict unavailable");
                    muted(ui, reason);
                }
                crate::saved_posture_preview::SavedReadout::Absent => (),
            }
            if learned_saved { muted(ui, "The readings below are legacy thresholds, not learned decisions."); }
            ui.columns(2, |columns| {
                for (cell, title, lane, draft) in [
                    (0, if learned_saved { "Legacy reference" } else { "Saved" }, &self.tuning.comparison.saved, self.tuning.baseline.as_ref()),
                    (1, if learned_saved { "Threshold draft" } else { "Draft" }, &self.tuning.comparison.draft, self.tuning.draft.as_ref()),
                ] {
                    let ui = &mut columns[cell];
                    ui.strong(format!("{title} · {}", presence_title(lane.state)));
                    muted(ui, lane.reason);
                    if let Some((bank, gate, margin)) = draft.and_then(|draft| self.tuning.fresh_frame(draft, now)
                        .and_then(|frame| lane.evidence(draft, frame)))
                    {
                        let evidence = if margin >= 0 { "match" } else { "below threshold" };
                        muted(ui, &format!("{bank} gate {gate} · {evidence} ({margin:+})"));
                    }
                    if let Some(remaining) = lane.remaining(now) {
                        let label = if lane.state == Presence::Away { "Return debounce" } else { "Absence delay" };
                        muted(ui, &format!("{label} · {:.1}s remaining", remaining.as_secs_f32()));
                        if !remaining.is_zero() && self.tuning.has_live() {
                            ui.ctx().request_repaint_after(remaining.min(Duration::from_millis(250)));
                        }
                    }
                }
            });
            if let Some(frame) = self.tuning.frame {
                graph_height(ui, Some(frame), 55.);
            }
        });
    }

    fn posture_preview_card(&mut self, ui: &mut egui::Ui) {
        use crate::calibrated_model::{Phase, Pose};
        let label = |pose| match pose {
            Pose::Sit => "Sit", Pose::Lean => "Lean", Pose::Away => "Away", Pose::Return => "Return",
        };
        let Some(draft) = self.tuning.draft.as_ref() else { return; };
        let reference_title = if self.tuning.saved_learned() { "Legacy reference" } else { "Saved" };
        let source = self.wizard.source(self.radar_port());
        let expected_agent = self.executable.with_file_name(format!("pressense{}", std::env::consts::EXE_SUFFIX));
        let packaged = !self.input_demo && expected_agent.canonicalize().ok().is_some_and(|expected|
            self.paths.agent.canonicalize().ok() == Some(expected));
        let capture_bound = self.tuning.learned_capture_bound(&source);
        let can_record = packaged && capture_bound
            && self.tuning.ready_to_freeze() && self.live.is_none() && !self.wizard.open
            && self.camera_task.is_none() && !self.tuning.validation.active()
            && crate::validation::freeze_budget_error(draft).is_none();
        let saved = self.saved_learned_readout(Instant::now());
        let mut start_holdout = false;
        let preview = &mut self.tuning.posture_preview;
        if self.tuning.setup.fit.is_none() && !preview.active() && preview.note.is_none() { return; }
        card(ui, |ui| {
            ui.strong("Learned posture preview");
            muted(ui, "Read-only draft. This does not change the saved profile, authorize Apply, or control displays or camera.");
            if preview.offline() {
                muted(ui, "Recording finished · fit completed captures offline. Live comparison and Apply are unavailable.");
            }
            let current = preview.epoch().is_some_and(|epoch| self.tuning.setup.captures_match(epoch));
            if self.tuning.setup.fit.is_some() && preview.connected() && !current {
                muted(ui, "Previous captures are from a different or incomplete session. Recapture all four postures without disconnecting preview before fitting.");
            }
            if ui.add_enabled(self.tuning.setup.fit.is_some() && current,
                egui::Button::new(if preview.offline() { "Fit completed replay captures" }
                    else { "Fit and compare posture bands" })).clicked()
            {
                if let Some(epoch) = preview.epoch() {
                    preview.activate(self.tuning.setup.fit_calibrated(epoch), draft);
                }
            }
            if let Some(note) = preview.note { muted(ui, note); }
            if !preview.active() {
                if !preview.connected() { muted(ui, "Connect radar preview and collect all four postures in the same session."); }
                return;
            }
            if preview.separated_pairs != 0b11_1111 {
                muted(ui, "Some captured postures overlap. The draft may hold its previous state rather than guessing.");
            }
            preview.refresh_timing(draft);
            let observation = preview.view(Instant::now(), draft);
            ui.columns(2, |columns| {
                if let crate::saved_posture_preview::SavedReadout::Preview(reading) = saved {
                    Self::describe_saved_preview(&mut columns[0], reading);
                } else {
                    columns[0].strong(format!("{reference_title} · {}", presence_title(self.tuning.comparison.saved.state)));
                    muted(&mut columns[0], self.tuning.comparison.saved.reason);
                }
                let ui = &mut columns[1];
                if let Some(view) = observation {
                    let state = view.stable.map_or_else(|| match view.phase {
                        Phase::Unobserved => "Waiting for evidence",
                        Phase::Occupied => "Occupied · posture unclear",
                        Phase::Away => "Away",
                        Phase::ReturnConfirmed => "Return confirmed",
                    }, label);
                    ui.strong(format!("Learned draft · {state}"));
                    if let Some(pose) = view.pending {
                        if view.remaining_ms == 0 {
                            muted(ui, &format!("Possible {} · waiting for another fresh report", label(pose)));
                        } else {
                            muted(ui, &format!("Possible {} · {:.1}s remaining",
                                label(pose), view.remaining_ms as f32 / 1000.));
                        }
                    }
                    if view.overlap {
                        let alternatives = view.ranked.iter().flatten().filter(|rank| rank.within_band)
                            .take(2).map(|rank| label(rank.pose)).collect::<Vec<_>>().join(" / ");
                        muted(ui, &format!("Unclear match · {alternatives}. Holding state."));
                    } else if let Some(pose) = view.matched {
                        muted(ui, &format!("Current report matches {}.", label(pose)));
                    } else {
                        muted(ui, "Current report fits none of the learned bands.");
                    }
                } else {
                    ui.strong(if preview.offline() { "Learned draft · offline fit only" }
                        else { "Learned draft · no fresh report" });
                }
            });
            for pose in [Pose::Sit, Pose::Lean, Pose::Away, Pose::Return] {
                let mut tolerance = preview.tolerance[pose.index()];
                if ui.add(egui::Slider::new(&mut tolerance, 1..=25)
                    .text(format!("{} tolerance", label(pose))))
                    .on_hover_text("Higher values widen this posture's learned energy band. This only changes the preview draft.").changed()
                {
                    preview.adjust(pose, tolerance, draft);
                    ui.ctx().request_repaint();
                }
            }
            if self.input_demo || preview.offline() {
                muted(ui, "Practice only. A fresh, verified real radar session is needed for a learned holdout.");
            } else if !cfg!(windows) {
                muted(ui, "Verified learned capture and holdout require Windows. Legacy preview remains available on supported sessions.");
            } else if source.verified.is_none() {
                muted(ui, "In Devices, validate the current bridge and select Use this bridge before a new learned holdout.");
            } else if !packaged {
                muted(ui, "A learned holdout needs the bundled native recorder beside PresSense.");
            } else if !capture_bound {
                muted(ui, "Connect a bridge-verified preview and capture the four postures again for learned tuning.");
            } else if let Some(error) = crate::validation::freeze_budget_error(draft) {
                muted(ui, &error);
            }
            start_holdout = ui.add_enabled(can_record && !preview.offline(),
                egui::Button::new("Verify learned draft with fresh radar")).clicked();
        });
        if start_holdout {
            if let Err(error) = self.tuning.start_learned_holdout(&self.paths, source) {
                self.tuning.validation.message = error;
            }
        }
    }

    fn tuning_validation(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let now = Instant::now();
        if self.tuning.validation.frozen.as_ref().is_some_and(|draft| Some(draft) != self.tuning.draft.as_ref()) {
            self.tuning.validation.cancel();
            self.tuning.validation.message = "Draft changed. Collect a new verification session.".into();
        }
        let learned_mode = self.tuning.validation.learned_mode();
        let threshold_reference = if self.tuning.saved_learned() { "Legacy reference" } else { "Saved" };
        if !self.tuning.setup.candidate_in_draft && !learned_mode { return; }
        card(ui, |ui| {
            ui.strong(if learned_mode { "Independent learned holdout" } else { "Independent verification" });
            if self.tuning.validation.active() {
                muted(ui, "Preview paused for verification. Keep Tune focused.");
                if ui.button("Cancel verification").clicked() {
                    self.tuning.validation.cancel();
                    return;
                }
                ctx.request_repaint_after(Duration::from_millis(250));
            } else if learned_mode {
                muted(ui, "Review the separate recording before deciding whether to apply the draft.");
            } else if self.input_demo {
                muted(ui, "Compare a second synthetic session. This exercise cannot approve real settings.");
                if ui.button("Review practice session").clicked() {
                    if let (Some(saved), Some(draft)) = (&self.tuning.baseline, &self.tuning.draft) {
                        if let Err(error) = self.tuning.validation.practice_review(&self.paths.agent, saved, draft) {
                            self.tuning.validation.message = error;
                        }
                    }
                }
            } else {
                muted(ui, "Freeze the current draft and collect a new Sit, Lean, Away, Return session. The recorder owns the port and cannot control your display or camera. After Lean, start the countdown. Take six seconds to leave. Stay away until the Return cue, then sit within six seconds. Keep Tune visible. Movement is unscored, but gaps still invalidate the run.");
            }
            let validation = &mut self.tuning.validation;
            if let Some((phase, left, finishing)) = validation.phase(now) {
                let (title, help) = phase_cue(phase);
                ui.heading(title);
                if !finishing { muted(ui, help); }
                if finishing {
                    muted(ui, "Finishing the recording.");
                } else {
                    let label = match phase {
                        2 => "Away scoring starts in",
                        3 => "Return cue in",
                        4 => "Seated scoring starts in",
                        _ => "Hold this posture",
                    };
                    ui.heading(format!("{label} {:.1}s", left.as_secs_f32()));
                    let action = match phase {
                        0 => Some("Mark Lean, then lean back"),
                        1 => Some("Start 6 s departure countdown"),
                        5 => Some("Finish verification"),
                        _ => None,
                    };
                    if action.is_some_and(|text| ui.add_enabled(left.is_zero(), egui::Button::new(text)).clicked()) {
                        if let Err(error) = validation.advance() {
                            validation.cancel();
                            validation.message = error;
                        }
                    }
                }
            }
            if !validation.message.is_empty() {
                let message = ui.strong(&validation.message);
                if std::mem::take(&mut self.show_verdict) {
                    message.scroll_to_me(Some(egui::Align::TOP));
                    ctx.request_discard("Reveal the verification result");
                    ctx.request_repaint();
                }
            }
            if let Some(review) = &validation.learned_review {
                use crate::posture_holdout::ReturnBasis;
                ui.strong(if review.continuous_match() { "Holdout passed" } else { "Holdout did not pass" });
                for (pose, score) in [("Sit", review.sit), ("Lean", review.lean),
                    ("Away", review.away), ("Returned and settled", review.returned)] {
                    ui.strong(pose);
                    muted(ui, &format!("{:.1}s matching · {:.1}s different · {:.1}s uncertain or unavailable",
                        score.matching_ms as f32 / 1000., score.different_ms as f32 / 1000.,
                        (score.uncertain_ms + score.unavailable_ms) as f32 / 1000.));
                    muted(ui, &format!("{:.1}s final continuous match · {} distinct final-second reports",
                        score.final_matching_ms as f32 / 1000., score.tail_matching_reports));
                }
                if let Some(delay) = review.away_delay_ms {
                    muted(ui, &format!("Confirmed Away at +{delay} ms relative to the Away cue{}",
                        if review.late_away { " · outside configured timing" } else { "" }));
                }
                if let Some(delay) = review.return_delay_ms {
                    let basis = match review.return_basis {
                        Some(ReturnBasis::LearnedBand) => "sustained Return band",
                        Some(ReturnBasis::OccupiedFallback) => "occupied fallback, not verified Return band",
                        None => "unavailable evidence",
                    };
                    muted(ui, &format!("Confirmed Return at +{delay} ms from approach cue · {basis}{}",
                        if review.late_return { " · outside configured timing" } else { "" }));
                }
                if review.sit.final_matching_ms < 1000 {
                    muted(ui, "Sit needs a full matching final second. Stay seated until you mark Lean.");
                }
                if review.expired_gaps != 0 || review.unexpected_transitions != 0 {
                    muted(ui, &format!("{} radar gaps · {} unexpected transitions",
                        review.expired_gaps, review.unexpected_transitions));
                }
            }
            if learned_mode && !validation.active() {
                if ui.button("Clear learned review").clicked() { validation.cancel(); }
                return;
            }
            if let Some(review) = &validation.review {
                if !review.draft[2].passed {
                    muted(ui, "Away did not pass. Leave during the six-second countdown and stay out of range until Return now. If the empty desk still reads Present after Absence delay, lower Hold sensitivity, compare again and repeat verification.");
                }
                muted(ui, "You label each posture. Detection checks presence or absence, not posture identity.");
                let phases = ["Sit", "Lean", "Away", "Return"];
                for (index, name) in phases.into_iter().enumerate() {
                    ui.strong(format!("{name} · expected {}", if index == 2 { "Away" } else { "Present" }));
                    ui.columns(2, |columns| {
                        for (column, label, score) in [(0, threshold_reference, &review.saved[index]), (1, "Threshold draft", &review.draft[index])] {
                            columns[column].label(format!("{label} · {}", if score.passed { "matched steady interval" } else { "review needed" }));
                            muted(&mut columns[column], &format!("{:.1}s matching · {:.1}s opposite",
                                score.matching as f32 / 1000., score.wrong as f32 / 1000.));
                            muted(&mut columns[column], &format!("{:.1}s pending · {:.1}s unavailable",
                                score.pending as f32 / 1000., score.unavailable as f32 / 1000.));
                            let timing = if score.during_move { "Confirmed during movement".into() } else { score.confirmation.map_or("No matching in-phase transition".into(),
                                |ms| format!("Transition at +{:.1}s", ms as f32 / 1000.)) };
                            muted(&mut columns[column], &timing);
                        }
                    });
                }
                if self.input_demo { return; }
                if review.passed() {
                    ui.checkbox(&mut validation.accepted, "I reviewed the fresh evidence. Enable Apply for this exact draft.");
                } else {
                    muted(ui, "Each phase needs fresh matching evidence after its delay. Away and Return must both transition. Retry if evidence is missing or the state remains opposite.");
                }
            }
            if !learned_mode && !self.input_demo && !validation.active() {
                let expected_agent = self.executable.with_file_name(format!("pressense{}", std::env::consts::EXE_SUFFIX));
                let packaged = expected_agent.canonicalize().ok().is_some_and(|expected|
                    self.paths.agent.canonicalize().ok() == Some(expected));
                let explicit = self.wizard.source(self.radar_port()).concrete();
                if !explicit { muted(ui, "Select a specific radar port in Devices to verify this draft."); }
                let budget_error = self.tuning.draft.as_ref().and_then(crate::validation::freeze_budget_error);
                if let Some(error) = &budget_error { muted(ui, error); }
                let can_start = packaged && explicit && budget_error.is_none() && self.tuning.ready_to_freeze()
                    && self.live.is_none() && !self.wizard.open && self.camera_task.is_none();
                if !packaged { muted(ui, "Verification needs the native helper beside the desktop launcher."); }
                if ui.add_enabled(can_start, egui::Button::new("Freeze draft & start seated")).clicked() && self.tuning.ready_to_freeze() {
                    if let Some(draft) = self.tuning.draft.clone() {
                        self.tuning.stop();
                        if let Err(error) = self.tuning.validation.start(&self.paths.agent, self.wizard.source(self.radar_port()), draft) {
                            self.tuning.validation.message = error;
                        }
                    }
                }
                if explicit && budget_error.is_none() && !can_start && !self.tuning.validation.active() && self.tuning.validation.review.is_none() {
                    muted(ui, "Reconnect preview or wait for a new radar report within the draft timeout.");
                }
            }
        });
    }

    fn learned_route_issue(&self, port: &str) -> Option<String> {
        if !self.tuning.based_on(self.profile_source.as_deref()) {
            return Some(format!("Settings changed after Tune loaded for {port}. Cancel draft discards samples and reloads settings. Then reconnect, recapture all four postures and verify again."));
        }
        let saved = Profile(self.profile_source.clone().unwrap_or_else(|| DEFAULT_PROFILE.into()));
        let wake = saved.value("wake_route_port");
        if self.profile.value("wake_route_port") != wake {
            return Some(format!("The USB wake route has unsaved changes. Check the route for {port} in Settings before starting a new verification."));
        }
        if cfg!(windows) && wake != port {
            let previous = if wake.is_empty() { "none" } else { wake };
            return Some(format!("Learned mode needs a saved USB wake route for {port}. Saved route: {previous}. In Settings, select Sleep & wake. Confirm USB continuity only after checking it, save, then recapture and verify."));
        }
        None
    }

    fn learned_profile_actions(&mut self, ui: &mut egui::Ui) {
        if self.tuning.validation.learned_review.is_none() && !self.tuning.saved_learned() { return; }
        let expected_agent = self.executable.with_file_name(format!("pressense{}", std::env::consts::EXE_SUFFIX));
        let packaged = expected_agent.canonicalize().ok().is_some_and(|expected|
            self.paths.agent.canonicalize().ok() == Some(expected));
        let quiet_blocker = if self.input_demo || native::simulation_active() || self.replay.is_some() || self.sim_preview.is_some() {
            Some("Exit practice mode before using a learned profile.")
        } else if self.live.is_some() {
            Some("In Tune, choose Stop monitoring. Tray Pause alone leaves the radar connection open.")
        } else if self.tuning.has_live() {
            Some("In Tune, choose Disconnect preview to release the radar connection.")
        } else if self.wizard.open {
            Some("In Devices, choose Close setup before using a learned profile.")
        } else if self.camera_task.is_some() {
            Some("Wait for the camera test to finish.")
        } else if self.tuning.validation.active() {
            Some("Finish or cancel the independent verification first.")
        } else { None };
        let quiet = quiet_blocker.is_none();
        let route = native::LearnedDisplayRoute::from_preferences(&self.prefs);
        let source = self.wizard.source(self.radar_port());
        let eligible = self.tuning.draft.as_ref().is_some_and(|draft|
            self.tuning.validation.can_confirm_learned(draft, &source));
        let route_issue = self.learned_route_issue(&source.port);
        card(ui, |ui| {
            ui.strong("Learned profile");
            if self.tuning.saved_learned() {
                muted(ui, "A learned model is saved. Saving it does not confirm what the native monitor is using.");
                muted(ui, "Remove it to use the threshold detector again. Other saved settings stay unchanged.");
                if !packaged { muted(ui, "Removal requires the bundled native monitor to check the remaining profile."); }
                else if let Some(reason) = quiet_blocker { muted(ui, reason); }
                if ui.add_enabled(quiet && packaged, egui::Button::new("Remove saved learned model")).clicked() {
                    let tracks = self.tuning.based_on(self.profile_source.as_deref());
                    self.notice = match self.tuning.revoke_learned(&self.paths) {
                        Ok(profile) => {
                            if tracks { self.profile_source = Some(profile); }
                            self.profile.0 = crate::posture_holdout::without_saved_fields(&self.profile.0);
                            "Learned model removed. Your other settings are unchanged.".into()
                        }
                        Err(error) => error,
                    };
                }
            }
            if self.tuning.validation.learned_review.is_none() { return; }
            if self.input_demo || self.sim_preview.is_some() || native::simulation_active() {
                muted(ui, "Practice only. A simulated or imported recording cannot authorize a learned profile.");
            } else if !eligible {
                muted(ui, "Not eligible to save. Complete a passing live holdout on this exact verified bridge and draft.");
            } else if !packaged {
                muted(ui, "Not eligible to save. Use the native monitor bundled beside this launcher.");
            } else if let Some(reason) = quiet_blocker {
                muted(ui, reason);
            } else if let Err(reason) = &route {
                muted(ui, reason);
            } else if let Some(reason) = &route_issue {
                muted(ui, reason);
            } else if let Ok(route) = &route {
                muted(ui, match self.tuning.validation.learned_support(route) {
                    None => "Native policy support has not been checked for this draft and display selection.",
                    Some(false) => "The selected native policy did not confirm learned mode. Your settings are unchanged.",
                    Some(true) => "Native policy supports this draft and display selection. Monitoring still needs to verify the live bridge and session.",
                });
            }
            let eligible = eligible && quiet && packaged && route.is_ok() && route_issue.is_none();
            if ui.add_enabled(eligible, egui::Button::new("Check learned mode support")).clicked() {
                if let Ok(route) = &route {
                    self.notice = match self.tuning.check_learned_support(&self.paths, &source, route) {
                        Ok(()) => "Native policy check passed for this selection. Review and confirm before applying. This does not start monitoring.".into(),
                        Err(error) => error,
                    };
                }
            }
            let ready = eligible && route.as_ref().is_ok_and(|route|
                self.tuning.validation.learned_support(route) == Some(true));
            let mut confirmed = self.tuning.validation.learned_confirmed();
            if ui.add_enabled(ready, egui::Checkbox::new(&mut confirmed, "I reviewed the holdout and want to use this learned draft.")).changed() {
                if confirmed {
                    if let Some(draft) = self.tuning.draft.as_ref() {
                        self.tuning.validation.confirm_learned(draft, &source);
                    }
                } else {
                    self.tuning.validation.clear_learned_confirmation();
                }
            }
            if ui.add_enabled(ready && self.tuning.validation.learned_confirmed(),
                egui::Button::new("Apply learned draft")).clicked()
            {
                let tracks = self.tuning.based_on(self.profile_source.as_deref());
                let pending_radar = crate::posture_holdout::has_pending_radar_changes(
                    self.profile_source.as_deref().unwrap_or(DEFAULT_PROFILE), &self.profile.0,
                );
                let Ok(route) = &route else { return; };
                self.notice = match self.tuning.apply_learned(&self.paths, &source, route) {
                    Ok(profile) => {
                        if tracks { self.profile_source = Some(profile.clone()); }
                        let clean = crate::posture_holdout::without_saved_fields(&self.profile.0);
                        // The six fields are locked once a learned model exists.
                        // Rebase them to the committed source instead of trapping
                        // stale owned edits behind a disabled Settings control.
                        self.profile.0 = crate::posture_holdout::rebase_bound_radar(&profile, &clean);
                        if !self.profile.0.ends_with('\n') { self.profile.0.push('\n'); }
                        for line in profile.lines().filter(|line| crate::posture_holdout::has_saved_fields(line)) {
                            self.profile.0.push_str(line);
                            self.profile.0.push('\n');
                        }
                        if pending_radar {
                            "Learned draft saved. Unsaved timing and threshold edits in Settings were reset to the saved values. Your other edits are still pending. Monitoring stays off.".into()
                        } else {
                            "Learned draft saved. Monitoring stays off.".into()
                        }
                    }
                    Err(error) => error,
                };
            }
        });
    }

    fn tune(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        header(ui, Page::Tune, "Keep Tune visible and focused. Switching windows disconnects preview and cancels unfinished capture or verification. Completed captures stay here.");
        if self.tuning.draft.is_none() {
            if let Err(error) = self.tuning.load(&self.paths) {
                self.notice = error;
                return;
            }
        }
        card(ui, |ui| {
            let names = ["Sit normally", "Lean back", "Step away", "Return to your seat"];
            let stage = self.tuning.setup.stage();
            let countdown = self.tuning.setup.countdown(Instant::now());
            Frame::new().fill(colors(ui).hero).corner_radius(11).inner_margin(14).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if stage < names.len() {
                    ui.label(format!("Step {} of {}", stage + 1, names.len()));
                }
                ui.heading(names.get(stage).copied().unwrap_or("Review your captures"));
                if let Some((capturing, remaining)) = countdown {
                    ui.label(RichText::new(format!("{}", remaining.as_secs_f32().ceil() as u32)).size(58.).strong());
                    ui.label(if capturing { "Reading the radar" } else { "Get into position" });
                }
            });
            if self.input_demo {
                muted(ui, if self.recording.is_some() {
                    "Local replay plays once from the beginning. Match labels to your recording. Gaps interrupt capture. Practice cannot authorize Apply."
                } else {
                    "The synthetic room runs on its own clock. Match captures to the room signal and allow 10 seconds per capture. Practice cannot authorize Apply."
                });
            }
            let blocker = if self.input_demo { None }
                else if !platform::live_supported() { Some("Live radar preview is unavailable in this desktop session.") }
                else if self.tuning.validation.active() { Some("Finish or cancel independent verification before reconnecting preview.") }
                else if self.wizard.open { Some("Close the setup wizard in Devices before opening preview.") }
                else if self.radar_port().is_empty() { Some("Select your radar bridge in Devices.") }
                else if self.live.is_some() { Some("Stop monitoring to release the radar port.") }
                else if self.camera_task.is_some() { Some("Wait for the camera check to finish.") }
                else if !ctx.input(|i| i.viewport().focused.unwrap_or(i.focused)) { Some("Focus this window to start capture.") }
                else { None };
            if !self.input_demo && !cfg!(windows) {
                muted(ui, "Connect preview uses legacy tuning here. Verified learned capture requires Windows.");
            }
            if let Some(reason) = blocker { muted(ui, reason); }
            ui.horizontal_wrapped(|ui| {
                if self.input_demo {
                    if self.sim_preview.is_none() && ui.button(if self.recording.is_some() { "Play local recording" } else { "Connect preview" }).clicked() {
                        self.sim_preview = Some(Instant::now());
                        ctx.request_repaint();
                    }
                } else {
                    let source = self.wizard.source(self.radar_port());
                    let verified_capture = cfg!(windows) && source.concrete() && source.verified.is_some();
                    let label = if verified_capture { "Connect verified preview" } else { "Connect preview" };
                    let ready = blocker.is_none() && !self.tuning.has_live();
                    if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
                        self.replay = None;
                        let result = if verified_capture {
                            self.tuning.start_verified(&self.paths, &source, ctx)
                        } else {
                            self.tuning.start(&self.paths, &source.port, ctx)
                        };
                        self.notice = result.err().unwrap_or_default();
                    }
                    if verified_capture && ui.add_enabled(ready && !self.tuning.has_live(), egui::Button::new("Connect legacy preview")).clicked() {
                        self.replay = None;
                        self.notice = self.tuning.start(&self.paths, &source.port, ctx).err().unwrap_or_default();
                    }
                }
                if self.wizard.open || self.radar_port().is_empty() {
                    if ui.button("Open Devices").clicked() { self.navigate(Page::Devices); }
                }
                if self.live.is_some() && ui.button("Stop monitoring").clicked() { self.restore(); }
                if self.tuning.has_live() || self.sim_preview.is_some() {
                    if countdown.is_some() {
                        if ui.button("Cancel capture").clicked() { self.tuning.setup.cancel(); }
                    } else if stage < 4 && ui.button("Start capture").clicked() {
                        self.tuning.validation.cancel();
                        self.tuning.start_capture(stage, Instant::now());
                    }
                    if ui.button("Disconnect preview").clicked() { self.sim_preview = None; self.tuning.stop(); }
                }
            });
            for (index, label) in names.into_iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    let session = if self.tuning.posture_preview.epoch()
                        .is_some_and(|epoch| self.tuning.setup.previous_session(index, epoch)) {
                        " · previous session"
                    } else { "" };
                    if let Some(retained) = self.tuning.setup.retained_reports(index) {
                        ui.label(format!("{label} · {retained} reports kept until retry succeeds{session}"));
                    } else {
                        ui.label(format!("{label} · {} reports{session}", self.tuning.setup.count(index)));
                    }
                    if ui.add_enabled((self.tuning.has_live() || self.sim_preview.is_some()) && countdown.is_none() && self.tuning.setup.count(index) > 0,
                        egui::Button::new("Retry")).clicked() {
                        self.tuning.validation.cancel();
                        self.tuning.start_capture(index, Instant::now());
                    }
                });
            }
            if let Some(warning) = self.tuning.setup.warning { muted(ui, warning); }
            if let Some(fit) = &self.tuning.setup.fit {
                ui.strong("Capture quality · original fit");
                muted(ui, "These short samples show how often a report reached an entry threshold. Timing, hold sensitivity and camera checks are excluded. Verify separately.");
                let away = &fit.quality[2];
                if away.hits > 0 {
                    ui.colored_label(colors(ui).amber, format!(
                        "Away · {} of {} reports matched presence", away.hits, away.total));
                    ui.label(format!("First 3 seconds · {}/{}    Last 3 seconds · {}/{}",
                        away.early_hits, away.early_total,
                        away.hits - away.early_hits, away.total - away.early_total));
                    muted(ui, "Retry Away. Use the countdown to clear the area and let the scene settle before capture.");
                }
                if fit.quality.iter().any(|q| q.near > 0) {
                    muted(ui, "Some readings are within one energy point of the cutoff. Small changes can flip a match.");
                }
                egui::CollapsingHeader::new("Review matches by posture").show(ui, |ui| {
                    for (label, quality) in names.into_iter().zip(&fit.quality) {
                        ui.label(format!("{label} · {}/{} matched · {} near cutoff",
                            quality.hits, quality.total, quality.near));
                    }
                    muted(ui, "Each report counts once, using the strongest margin across enabled channels. Draft edits leave these original counts intact.");
                });
                if !self.input_demo && ui.button("Save local engineering capture").on_hover_text(
                    "Writes stage labels, relative timestamps and gate energies to the local profile. No images or device IDs."
                ).clicked() {
                    self.notice = match self.tuning.setup.export(&self.paths.root) {
                        Ok(file) => format!("Capture saved locally to {}", file.display()),
                        Err(error) => error,
                    };
                }
                if fit.overlap { muted(ui, "An occupied posture overlaps the empty-desk energy band. Retry before using this candidate."); }
                egui::CollapsingHeader::new("Median energy per channel").show(ui, |ui| {
                    for (label, profile) in names.into_iter().zip(fit.baseline) {
                        ui.label(format!("{label}: {profile:?}"));
                    }
                });
                if ui.add_enabled(!fit.overlap, egui::Button::new("Compare as draft")).clicked() {
                    self.tuning.fit_in_draft();
                }
                muted(ui, "Review each posture and the gate medians before changing sensitivity.");
            }
        });
        card(ui, |ui| {
            ui.strong("Fine-tune presence");
            if self.tuning.setup.candidate_in_draft && self.tuning.setup.fit.is_some() {
                muted(ui, "Higher sensitivity lowers the fitted thresholds. Watch the pinned gate match while making a change. Each slider reapplies its fitted bank and leaves disabled gates off.");
                for (bank, label) in ["Motion sensitivity", "Still sensitivity"].into_iter().enumerate() {
                    let mut points = self.tuning.fit_offsets[bank];
                    if ui.add(egui::Slider::new(&mut points, -15..=15).text(label)).changed() {
                        self.tuning.adjust_fit(bank, points);
                        ui.ctx().request_repaint();
                    }
                }
            } else {
                muted(ui, "Choose Compare as draft to adjust the fitted thresholds.");
            }
            if let Some(draft) = &mut self.tuning.draft {
                ui.add(egui::Slider::new(&mut draft.hysteresis, 0..=30).text("Hold sensitivity"))
                    .on_hover_text("Higher values let an existing presence survive weaker signals. They do not make a new arrival easier to detect.");
            }
        });
        self.posture_preview_card(ui);
        self.tuning_validation(ui, ctx);
        self.learned_profile_actions(ui);
        card(ui, |ui| {
            let Some(draft) = self.tuning.draft.as_mut() else { return; };
            ui.strong("Radar draft");
            egui::CollapsingHeader::new("Advanced timing and gate thresholds").show(ui, |ui| {
                ui.add(egui::Slider::new(&mut draft.absence, 1000..=3_600_000).logarithmic(true).text("Absence delay (ms)"));
                ui.add(egui::Slider::new(&mut draft.stale, 200..=10_000).text("Report timeout (ms)"));
                let max_return = (draft.stale - 1).min(2000);
                draft.return_delay = draft.return_delay.min(max_return);
                ui.add(egui::Slider::new(&mut draft.return_delay, 0..=max_return).text("Return debounce (ms)"));
                ui.checkbox(&mut draft.reduced_motion, "Reduce motion");
                for (bank, label) in [(&mut draft.motion, "Motion"), (&mut draft.still, "Still")] {
                    ui.strong(label);
                    ui.horizontal_wrapped(|ui| {
                        for (gate, value) in bank.iter_mut().enumerate() {
                            ui.label(format!("{gate}"));
                            ui.add(egui::DragValue::new(value).range(0..=100).suffix("%"))
                                .on_hover_text(format!("{label}, gate {gate}"));
                        }
                    });
                }
            });
            ui.horizontal_wrapped(|ui| {
                let verified = self.tuning.draft.as_ref().is_some_and(|draft| self.tuning.validation.approves(draft, &self.wizard.source(self.radar_port())));
                if self.input_demo { muted(ui, "Practice only · Apply requires fresh independent radar verification."); } else if self.tuning.setup.candidate_in_draft && !verified {
                    muted(ui, "Apply is locked until you accept fresh verification for this draft.");
                }
                let learned_saved = self.tuning.saved_learned();
                if learned_saved { muted(ui, "Remove the saved learned model to apply a separate threshold draft."); }
                if ui.add_enabled(self.tuning.dirty() && (!self.tuning.setup.candidate_in_draft || verified) && !learned_saved && !self.input_demo && self.live.is_none() && !self.tuning.has_live() && !self.tuning.validation.active(),
                    egui::Button::new("Apply radar draft")).clicked() {
                    let old = self.tuning.baseline.clone();
                    let edit = self.tuning.draft.clone();
                    let current = self.tuning.based_on(self.profile_source.as_deref());
                    self.notice = match self.tuning.apply(&self.paths, &self.wizard.source(self.radar_port())) {
                        Ok(committed) => {
                            if current { self.profile_source = Some(committed); }
                            if let Some(edit) = edit {
                                self.profile.0 = edit.write_into(&self.profile.0, old.as_ref());
                            }
                            "Radar settings saved.".into()
                        }
                        Err(error) => error,
                    };
                }
                if ui.button("Reset draft to defaults").clicked() {
                    self.tuning.draft = Some(Draft::load(DEFAULT_PROFILE));
                    self.tuning.setup.candidate_in_draft = false;
                    self.tuning.validation.cancel();
                }
            });
            if (0..4).any(|i| self.tuning.setup.count(i) > 0 || self.tuning.setup.retained_reports(i).is_some()) {
                muted(ui, "Cancel draft discards all posture samples and verification results.");
            }
            if ui.button("Cancel draft").clicked() {
                self.tuning = Tuning::default();
                if let Err(error) = self.tuning.load(&self.paths) { self.notice = error; }
            }
        });
        card(ui, |ui| {
            ui.strong("Display preview");
            muted(ui, "Preview the configured animation in this window.");
            if ui.button("Render preview").clicked() {
                match native::preview(&self.paths.agent, &self.profile.0) {
                    Ok(frames) => {
                        self.preview = frames;
                        self.preview_index = if self.tuning.draft.as_ref().is_some_and(|draft| draft.reduced_motion) { 20 } else { 10 };
                    }
                    Err(error) => self.notice = error,
                }
            }
            if let Some(frame) = self.preview.get(self.preview_index) {
                draw_display_preview(ui, frame);
                ui.add(egui::Slider::new(&mut self.preview_index, 0..=20)
                    .text("Transition position")
                    .custom_formatter(|index, _| format!("{}%", index as usize * 5)));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.link("Camera and presence actions").clicked() {
                self.jump_to_camera = true;
                self.navigate(Page::Settings);
            }
            if ui.link("Monitor animation preview").clicked() { self.navigate(Page::Effects); }
        });
    }

    fn play_effect(&mut self, preview:Vec<Vec<Vec<u8>>>) {
        self.preview = preview;
        let animate = self.profile.value("reduced_motion") != "true"
            && self.profile.number("fade_ms") > 0;
        self.preview_index = if animate { 0 } else { 20 };
        self.playing = animate.then(Instant::now);
    }

    fn effects(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        header(
            ui,
            Page::Effects,
            "Build a preset and preview it on a synthetic SDR ramp.",
        );
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut animation = self.profile.value("animation").to_string();
                egui::ComboBox::from_id_salt("effect")
                    .selected_text(&animation)
                    .show_ui(ui, |ui| {
                        for &(key, label) in crate::effects::OPTIONS {
                            ui.selectable_value(&mut animation, key.into(), label);
                        }
                    });
                if animation != self.profile.value("animation") {
                    self.profile.set("animation", animation);
                }
                let mut distance = self.profile.value("target") == "distance";
                if ui
                    .checkbox(&mut distance, "Use distance for transition intensity")
                    .changed()
                {
                    self.profile
                        .set("target", if distance { "distance" } else { "fixed" });
                }
                let mut reduced = self.profile.value("reduced_motion") == "true";
                if ui.checkbox(&mut reduced, "Reduce motion").changed() {
                    self.profile.set("reduced_motion", reduced);
                    self.playing = None;
                }
            });
            self.profile
                .slider(ui, "opacity", "Away opacity (%)", 1..=95);
            self.profile
                .slider(ui, "fade_ms", "Duration (ms)", 0..=10000);
            self.profile
                .slider(ui, "effect_intensity", "Effect intensity (%)", 0..=100);
            self.profile
                .slider(ui, "effect_black_point", "Effect black point (%)", 0..=35);
            muted(ui,"Black point controls the effect’s shading curve. The app leaves display calibration and HDR settings alone.");
            if self.profile.value("target") == "distance" {
                egui::CollapsingHeader::new("Distance target").show(ui, |ui| {
                    let far = self.profile.number("distance_far_gate").clamp(1, 8);
                    self.profile
                        .slider(ui, "distance_near_gate", "Near gate", 0..=far - 1);
                    let near = self.profile.number("distance_near_gate").min(7);
                    self.profile
                        .slider(ui, "distance_far_gate", "Far gate", near + 1..=8);
                    self.profile
                        .slider(ui, "distance_opacity", "Far opacity (%)", 1..=95);
                    self.profile.slider(
                        ui,
                        "distance_debounce_ms",
                        "Distance debounce (ms)",
                        0..=2000,
                    );
                });
            }
            egui::CollapsingHeader::new("Custom effect curve").show(ui, |ui| {
                let current = self
                    .profile
                    .value("effect_curve")
                    .split(',')
                    .filter_map(|part| part.trim().parse::<u16>().ok())
                    .collect::<Vec<_>>();
                let mut points: [u16; 5] = current.try_into().unwrap_or([0, 250, 500, 750, 1000]);
                if points[0] != 0
                    || points[4] != 1000
                    || points.windows(2).any(|pair| pair[0] > pair[1])
                {
                    points = [0, 250, 500, 750, 1000];
                }
                let mut changed = false;
                for index in 1..4 {
                    let range = points[index - 1]..=points[index + 1];
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut points[index], range)
                                .text(format!("{}% of transition", index * 25)),
                        )
                        .changed();
                }
                if ui.button("Reset curve").clicked() {
                    points = [0, 250, 500, 750, 1000];
                    changed = true;
                }
                if changed {
                    self.profile.set(
                        "effect_curve",
                        points.map(|point| point.to_string()).join(","),
                    );
                }
            });
        });
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if action(ui, "Preview effect") {
                    match native::preview(&self.paths.agent, &self.profile.0) {
                        Ok(preview) => self.play_effect(preview),
                        Err(error) => self.notice = error,
                    }
                }
            });
            if let Some(start) = self.playing {
                self.preview_index = (start.elapsed().as_millis() * 20
                    / u128::from(self.profile.number("fade_ms").max(1)))
                .min(20) as usize;
                if self.preview_index == 20 {
                    self.playing = None;
                } else {
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
            }
            if let Some(frame) = self.preview.get(self.preview_index) {
                draw_display_preview(ui, frame);
                if ui
                    .add(
                        egui::Slider::new(&mut self.preview_index, 0..=20)
                            .text("Preview position")
                            .custom_formatter(|index, _| format!("{}%", index as usize * 5)),
                    )
                    .changed()
                {
                    self.playing = None;
                }
            }
        });
    }

    fn open_radar_setup(&mut self) {
        self.restore();
        self.refresh();
        self.begin_setup();
    }

    fn begin_setup(&mut self) {
        self.tuning.validation.cancel();
        self.wizard.start(&self.ports);
        if self.ports.contains(&self.prefs.port) {
            self.wizard.port.clone_from(&self.prefs.port);
        }
    }

    fn doctor_display(&self) -> (&'static str, &'static str) {
        match &self.live {
            Some(live) => ("Display · agent configuration", live.display_policy),
            None => ("Display · editor draft", self.profile.display_policy(&self.prefs, cfg!(windows))),
        }
    }

    fn devices(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        header(
            ui,
            Page::Devices,
            "Connect a bridge, validate the radar, then start monitoring.",
        );
        let mut setup_location = None;
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("Radar setup");
                if !self.wizard.open {
                    let setup = ui.add_enabled(self.input_task.is_none(),
                        egui::Button::new("Set up & validate radar"));
                    setup_location = Some(setup.rect);
                    if setup.clicked() { self.open_radar_setup(); }
                }
                if self.wizard.open && ui.add_enabled(!self.wizard.busy(),
                    egui::Button::new("Close setup")).clicked()
                {
                    self.wizard.open = false;
                }
            });
            if self.wizard.open {
                let mut refresh = false;
                if let Some(port) = self.wizard.draw(ui, ctx, &self.executable, &self.paths.root,
                    &self.ports, &mut self.candidate, &mut refresh)
                {
                    self.prefs.port = port;
                    self.notice = match self.save_preferences() {
                        Ok(()) => "Verified bridge selected. Start monitoring when ready.".into(),
                        Err(error) => error,
                    };
                    self.wizard.open = false;
                }
                if refresh {
                    self.refresh();
                }
            } else {
                let hint = if self.ports.is_empty() {
                    "Connect the bridge with a USB data cable, then refresh the device list below."
                } else if self.prefs.port.is_empty() || (self.prefs.port != "auto" && !self.ports.contains(&self.prefs.port)) {
                    "Choose the matching USB data port below or open setup to identify and validate a bridge."
                } else {
                    "For an existing setup, keep the radar connected and choose Validate bridge & radar."
                };
                muted(ui, hint);
                muted(ui, "Setup stops monitoring and releases the port. Start monitoring again when you’re ready.");
                if self.input_task.is_some() { muted(ui, "Wait for the monitor input check to finish."); }
            }
        });
        card(ui, |ui| {
            ui.strong("Radar bridge");
            ui.horizontal_wrapped(|ui| {
                let label = if self.prefs.port.is_empty() && !self.radar_port().is_empty() {
                    format!("Detected · {}", port_label(self.radar_port(), 0))
                } else if self.prefs.port == "auto" {
                    "Follow one Espressif bridge".into()
                } else {
                    self.ports
                        .iter()
                        .position(|port| port == &self.prefs.port)
                        .map_or("Select a data port".into(), |index| {
                            port_label(&self.prefs.port, index)
                        })
                };
                ui.add_enabled_ui(self.live.is_none(), |ui| {
                    egui::ComboBox::from_id_salt("sensor-port")
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            for (index, port) in self.ports.iter().enumerate() {
                                ui.selectable_value(
                                    &mut self.prefs.port,
                                    port.clone(),
                                    port_label(port, index),
                                );
                            }
                            if cfg!(any(target_os = "macos", target_os = "linux")) {
                                ui.selectable_value(
                                    &mut self.prefs.port,
                                    "auto".into(),
                                    "Follow one Espressif bridge",
                                );
                            }
                        });
                });
                if self.live.is_some() { muted(ui, "Use Stop monitoring in Tune before changing the radar port."); }
                if quick_icon(ui, QuickIcon::Refresh, "Refresh radar devices").clicked() {
                    self.refresh();
                }
                if self.live.is_some() {
                    let label = self.shortcut_label(self.monitoring_menu().action(), "pause");
                    if ui.button(label).clicked() {
                        self.toggle_presence(ctx);
                    }
                } else if ui
                    .add_enabled(
                        platform::live_supported(),
                        egui::Button::new(self.shortcut_label("Start monitoring", "pause")),
                    )
                    .clicked()
                {
                    self.toggle_presence(ctx);
                }
            });
            if let Some(rect) = setup_location {
                if !self.wizard.open && !ui.clip_rect().intersects(rect) && ui.link("Back to radar setup").clicked() {
                    ui.scroll_to_rect(rect, Some(egui::Align::TOP));
                }
            }
            if self.ports.is_empty() {
                muted(ui, "No radar port found. If you use a KVM, switch USB to this computer.");
            }
            if cfg!(target_os = "macos") {
                muted(ui,"Unlock Apple silicon laptops to approve a new accessory. A powered board may have no serial data.");
            }
        });
        if self.input_demo {
            card(ui, |ui| {
                ui.strong("Simulated diagnostics");
                ui.label(self.wizard.last_check());
                muted(ui, "Updates and system checks are unavailable in simulation.");
            });
            return;
        }
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong("Doctor · troubleshoot devices");
                if ui.button("Run local checks").clicked() {
                    self.refresh();
                    if !self.input_demo && cfg!(target_os = "linux") {
                        self.platform_report = match native::output(
                            native::command(&self.paths.agent).arg("linux-probe"),
                        ) {
                            Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
                            Err(error) => error,
                        };
                    }
                    self.doctor = true;
                }
            });
            if self.doctor {
                for (label, value) in [
                    (
                        "USB data",
                        if self.ports.is_empty() {
                            "No supported data port. Check cable, accessory approval and KVM routing."
                        } else {
                            "Espressif USB data port detected."
                        },
                    ),
                    (
                        "Serial & heartbeat",
                        if self.live.is_some() {
                            "Open Live telemetry to confirm exclusive ownership and a fresh report."
                        } else {
                            self.wizard.last_check()
                        },
                    ),
                    if cfg!(windows) && !self.input_demo && self.live.is_some() && !self.live_ids.is_empty()
                        && !self.covers_displays(&self.live_ids) {
                        ("Display · agent configuration", "Check the current display layout in Settings.")
                    } else if cfg!(windows) && !self.input_demo && self.live.is_none()
                        && matches!(self.profile.value("away_action"), "sleep" | "system_screensaver")
                        && !self.all_displays_selected() {
                        ("Display · editor draft", "Check the current display layout in Settings.")
                    } else { self.doctor_display() },
                    (
                        "Firmware",
                        "In Radar setup, select Validate bridge & radar to check live firmware and reports without entering BOOT.",
                    ),
                    (
                        "Login",
                        if self.login {
                            "Per-user login launch is enabled."
                        } else {
                            "Per-user login launch is disabled."
                        },
                    ),
                    (
                        "App update",
                        if self
                            .candidate
                            .as_ref()
                            .is_some_and(|item| item.channel == Channel::App)
                        {
                            "Signed candidate verified."
                        } else {
                            "Run a local signed update check on demand."
                        },
                    ),
                ] {
                    ui.strong(label);
                    muted(ui, value);
                }
                if !self.platform_report.is_empty() {
                    ui.monospace(&self.platform_report);
                }
                muted(ui, "Local checks do not open the serial port or change display power.");
            }
        });
        card(ui, |ui| {
            ui.collapsing("Local update feed", |ui| {
                let previous = self.channel;
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.channel, Channel::App, "Desktop app");
                    ui.selectable_value(&mut self.channel, Channel::Firmware, "Radar firmware");
                });
                if self.channel != previous {
                    self.candidate = None;
                }
                let folder_changed = ui.button("Choose feed manifest.json").clicked() && pick_file(&mut self.notice).is_some_and(|file| {
                    let path = Path::new(&file);
                    if path.file_name() == Some(std::ffi::OsStr::new("manifest.json")) {
                        if let Some(parent) = path.parent() {
                            self.feed = parent.to_string_lossy().into_owned();
                            return true;
                        }
                    }
                    self.notice = "Select manifest.json from the signed feed.".into();
                    false
                });
                ui.label(&self.feed);
                ui.label("Trusted Ed25519 public key");
                let key_changed = ui.button("Choose trusted public key file").clicked() && pick_file(&mut self.notice).is_some_and(|file| {
                    let Some(bytes) = native::read(Path::new(&file), 128).ok().flatten() else {
                        self.notice = "Choose a public key file containing 64 hexadecimal characters.".into();
                        return false;
                    };
                    let value = std::str::from_utf8(&bytes).unwrap_or_default().trim();
                    if value.len() != 64 || !value.bytes().all(|c| c.is_ascii_hexdigit()) {
                        self.notice = "Invalid public key file. Obtain the key separately from the feed.".into();
                        return false;
                    }
                    self.key = value.into();
                    true
                });
                muted(ui, "Obtain the public key separately from the feed and verify it before checking updates.");
                ui.monospace(&self.key);
                if folder_changed || key_changed {
                    self.candidate = None;
                    self.check = None;
                }
                if let Some(hint) = update_feed_blocker(&self.feed, &self.key) {
                    muted(ui, hint);
                }
                if ui
                    .add_enabled(self.check.is_none(), egui::Button::new("Check signed feed"))
                    .clicked()
                {
                    self.check_feed(ctx);
                }
                if self.check.is_some() {
                    ui.spinner();
                }
                if let Some(candidate) = &self.candidate {
                    ui.label(format!(
                        "Verified {} · {} · {}",
                        candidate.version, candidate.target, candidate.asset
                    ));
                    if candidate.channel == Channel::App
                        && ui.button("Stage verified app package").clicked()
                    {
                        self.notice = match crate::updates::stage_app(candidate, &self.paths.root) {
                            Ok(())=>"Verified package staged in the local profile folder. Installation is a separate step.".into(),
                            Err(error)=>error,
                        };
                    } else if candidate.channel == Channel::Firmware {
                        muted(ui, "Use Radar setup to identify this board and apply the verified signed update.");
                    }
                }
            });
        });
    }

    fn check_feed(&mut self, ctx: &egui::Context) {
        self.candidate = None;
        if let Some(hint) = update_feed_blocker(&self.feed, &self.key) {
            self.notice = hint.into();
            return;
        }
        let (send, receive) = mpsc::channel();
        let directory = PathBuf::from(&self.feed);
        let key = self.key.clone();
        let channel = self.channel;
        let repaint = self.worker_context(ctx);
        match std::thread::Builder::new()
            .name("pressense-update-check".into())
            .spawn(move || {
                let installed =
                    semver::Version::parse(env!("CARGO_PKG_VERSION")).expect("valid app version");
                let _ = send.send(updates::verify(
                    &directory,
                    &key,
                    channel,
                    (channel == Channel::App).then_some(&installed),
                ));
                repaint.request_repaint();
            }) {
            Ok(_) => self.check = Some(receive),
            Err(error) => self.notice = error.to_string(),
        }
    }

    fn scan_input(&mut self, ctx: &egui::Context) {
        let draft = self.input_draft[self.input_slot].clone();
        let path = draft.monitor.clone();
        self.discovery.choices.clear();
        self.input_job(ctx, move |agent| inputs::availability(agent, &draft));
        if self.input_task.is_some() { self.discovery.pending = Some(path); }
    }

    fn input_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.strong("Monitor inputs");
        if !platform::SUPPORTED {
            muted(ui, "The KDE Wayland backend can manage display power. Input switching, tray, and app hotkeys are unavailable here.");
            return;
        }
        if self.input_demo {
            muted(ui, "Monitor controls are disabled in the hardware-free demo.");
            return;
        }
        muted(ui, "Choose a target. Clearing its label disables it automatically.");
        ui.strong(if cfg!(windows) { "1. Choose a monitor" } else { "1. Find Shortcuts" });
        let prior_slot = self.input_slot;
        let keys = self.displayed_shortcuts().clone();
        egui::ComboBox::from_id_salt("monitor-input-slot")
            .selected_text(format!("Target {}", self.input_slot + 1))
            .show_ui(ui, |ui| {
                for (slot, entry) in self.input_draft.iter().enumerate() {
                    ui.selectable_value(
                        &mut self.input_slot,
                        slot,
                        if entry.active() {
                            if entry == &self.input_targets[slot] {
                                format!("{} · {}", slot + 1, shortcuts::action_label(entry.label.trim(), &keys, inputs::BINDINGS[slot].0))
                            } else { format!("{} · {}", slot + 1, entry.label.trim()) }
                        } else {
                            format!("Target {}", slot + 1)
                        },
                    );
                }
            });
        let busy = self.input_task.is_some();
        if prior_slot != self.input_slot { self.input_report.clear(); self.recorder.cancel(); }
        let refresh = if cfg!(windows) { "Refresh monitors" } else { "Refresh Shortcuts" };
        if ui.add_enabled(!busy, egui::Button::new(refresh)).clicked() {
            self.discovery = Default::default();
            self.input_report.clear();
            self.input_job(ctx, inputs::list_displays);
            if self.input_task.is_some() {
                self.discovery.pending = Some(String::new());
            } else if cfg!(windows) {
                let error = std::mem::take(&mut self.input_report);
                self.discovery.finish_monitors(Err(if error.is_empty() { "Try again.".into() } else { error }));
            }
        }
        let path = self.input_draft[self.input_slot].monitor.clone();
        let available = self.discovery.has_monitor(&path);
        let target = &mut self.input_draft[self.input_slot];
        let previous_path = target.monitor.clone();
        if cfg!(windows) {
            ui.add(egui::Label::new(self.discovery.monitor_hint(&path)).wrap());
            ui.add_enabled_ui(!self.discovery.monitors.is_empty(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Monitor");
                    choose(ui, "input-monitor", &mut target.monitor, &self.discovery.monitors);
                });
            });
            if target.monitor != previous_path {
                target.destination.clear();
                target.shortcut.clear();
                self.input_report.clear();
            }
        }
        if cfg!(windows) { ui.strong("2. Discover inputs"); }
        let scan = cfg!(windows) && ui.add_enabled(!busy && available && target.monitor == path,
            egui::Button::new("Scan inputs (read only)")).clicked();
        let refreshing_monitors = cfg!(windows) && self.discovery.pending.as_deref() == Some("");
        if !refreshing_monitors {
            if busy || scan {
                muted(ui, "Checking monitor input control.");
            } else if !self.input_report.is_empty() {
                ui.add(egui::Label::new(&self.input_report).wrap());
            }
        }
        ui.strong(if cfg!(windows) { "3. Choose a destination" } else { "2. Choose a Shortcut" });
        let ready = !cfg!(windows) || (available && self.discovery.scanned == target.monitor && target.monitor == path);
        let can_choose = ready && !busy && !scan && !self.discovery.choices.is_empty();
        let previous = target.destination.clone();
        ui.add_enabled_ui(can_choose, |ui| {
            let rows = if ready { self.discovery.choices.as_slice() } else { &[] };
            choose(ui, "input-destination", &mut target.destination, rows);
        });
        if !can_choose {
            if !cfg!(windows) {
                muted(ui, "Refresh Shortcuts and choose a uniquely named action.");
            } else if available && !busy && !scan {
                muted(ui, "Use Scan inputs above. If no inputs appear, check DDC/CI on the monitor.");
            }
        } else if cfg!(windows) {
            muted(ui, "Port names are suggestions. Verify the physical source before switching.");
        }
        if previous != target.destination && target.label.trim().is_empty() {
            if let Some((name, _)) = self.discovery.choices.iter().find(|(_, key)| key == &target.destination) {
                target.label = name.chars().scan(0, |bytes, c| {
                    *bytes += c.len_utf8();
                    (*bytes <= 120).then_some(c)
                }).take(80).collect();
            }
        }
        ui.strong("Customize the label and shortcuts (optional)");
        ui.horizontal_wrapped(|ui| {
            ui.label("Menu label");
            ui.add(egui::TextEdit::singleline(&mut target.label).hint_text("Suggested from destination").char_limit(80));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Jump to this input (global shortcut)");
            self.recorder.capture(ui, inputs::BINDINGS[self.input_slot].0, &mut target.shortcut);
        });
        if cfg!(windows) {
            if !target.active() || !previous_path.trim().eq_ignore_ascii_case(target.monitor.trim()) {
                if !target.cycle_shortcut.is_empty() {
                    target.cycle_shortcut.clear();
                    self.input_report = "Cycle shortcut cleared. Check the monitor and order.".into();
                }
            }
            if target.active() && !target.monitor.trim().is_empty() {
                let members = inputs::group(&self.input_draft, self.input_slot);
                let owner = members.iter().copied()
                    .find(|&i| !self.input_draft[i].cycle_shortcut.trim().is_empty())
                    .unwrap_or(self.input_slot);
                let labels = members.iter().map(|&i| format!("{} ({})", self.input_draft[i].label.trim(),
                    self.input_draft[i].destination.trim())).collect::<Vec<_>>().join(" then ");
                ui.horizontal_wrapped(|ui| {
                    ui.label("Cycle inputs (global shortcut)");
                    self.recorder.capture(ui, inputs::BINDINGS[inputs::SLOTS + owner].0, &mut self.input_draft[owner].cycle_shortcut);
                });
                if members.len() < 2 {
                    muted(ui, "Cycling needs two inputs on this monitor. Clear its cycle shortcut before removing either input.");
                } else {
                    ui.label(format!("Cycle order by target number: {labels}, then repeat."));
                    muted(ui, "One shortcut for this monitor. Cycling requires a stable current input in this list.");
                }
            } else {
                muted(ui, "To cycle inputs, label two or more targets with the same monitor path.");
            }
        } else {
            muted(ui, "Cycling is unavailable because Shortcuts cannot verify the current input.");
        }
        if self.input_targets != self.input_draft {
            muted(ui, "Valid changes save automatically. Switching inputs is always manual.");
            let keys = inputs::bindings(&self.active_keys, &self.input_draft);
            if let Err(error) = inputs::validate_targets(&self.input_draft).and_then(|_| shortcuts::validate(&keys)) {
                ui.label(RichText::new(error).color(colors(ui).amber));
            } else if !self.autosave.input_error.is_empty() {
                ui.label(RichText::new(&self.autosave.input_error).color(colors(ui).amber));
            }
        }
        if scan { self.scan_input(ctx); }
        ui.horizontal_wrapped(|ui| {
            if self.input_targets != self.input_draft && self.autosave.due.is_none() {
                if ui.button("Retry input changes").clicked() { self.commit_inputs(ctx); }
                if ui.button("Restore saved inputs").clicked() {
                    self.input_draft.clone_from(&self.input_targets);
                    self.recorder.cancel();
                    self.clear_input_error();
                    self.input_report = "Saved inputs restored.".into();
                }
            }
            let slot = self.input_slot;
            let saved = &self.input_targets[slot];
            let blocked = self.discovery.blocks_switch(saved.monitor.trim());
            let ready = !busy && !blocked && saved.active() && saved == &self.input_draft[slot];
            let label = self.shortcut_label("Switch to saved input", inputs::BINDINGS[slot].0);
            if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
                self.switch_input(self.input_epoch, slot, ctx);
            }
            if cfg!(windows) {
                if let Some(owner) = inputs::cycle_owner(&self.input_targets, slot) {
                    if let Some(label) = inputs::cycle_label(&self.input_targets, owner) {
                        let label = self.shortcut_label(&label, inputs::BINDINGS[inputs::SLOTS + owner].0);
                        if ui.add_enabled(ready && self.input_targets == self.input_draft, egui::Button::new(label)).clicked() {
                            self.switch_input(self.input_epoch, inputs::SLOTS + owner, ctx);
                        }
                    }
                }
            }
            if blocked { muted(ui, "Switching unavailable until a successful read-only scan."); }
        });
    }

    fn away_media_settings(&mut self, ui: &mut egui::Ui, policy: &str) {
        use crate::profile_fields::{MEDIA_ENABLED, MEDIA_TOGGLE};
        let available = crate::profile_fields::media_session_eligible();
        let mut enabled = self.profile.value(MEDIA_ENABLED) == "true";
        let mut toggle = self.profile.value(MEDIA_TOGGLE) == "true";
        let label = self.shortcut_label("Pause media when away", MEDIA_ENABLED);
        if ui.add_enabled(available, egui::Checkbox::new(&mut enabled, label)).changed() {
            self.profile.set(MEDIA_ENABLED, enabled);
        }
        if !available {
            muted(ui, "Media control requires Windows or local KDE Plasma Wayland. Your saved choices are kept.");
            return;
        }
        #[cfg(target_os = "linux")]
        muted(ui, "Requires a local KDE Plasma Wayland session. Playback stays unchanged if PresSense can’t verify an active, unlocked session.");
        if !enabled && toggle {
            muted(ui, "Turning this back on will use Play/Pause, which can start paused media.");
        }
        if enabled {
            ui.indent("away_media", |ui| {
                if ui.checkbox(&mut toggle, "Toggle playback instead").changed() {
                    self.profile.set(MEDIA_TOGGLE, toggle);
                }
                if toggle {
                    muted(ui, "Play/Pause targets one player and can start paused media.");
                } else {
                    muted(ui, "Pause active playback in supported apps. Returning won’t resume it.");
                }
                if policy == "os_idle" {
                    muted(ui, "OS idle leaves display control to the system. Choose a PresSense display action to use this setting.");
                }
            });
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        header(
            ui,
            Page::Settings,
            "Configure radar, presence actions, camera checks and shortcuts. Valid changes save automatically.",
        );
        #[cfg(windows)]
        card(ui,|ui|{
            if self.display_scan.is_some(){ui.label("Checking screens…");}
            let before=self.oled.settings.armed();
            if self.oled.panel(ui,&self.paths,&self.display_choices,&self.display_names,self.displays_checked){
                if self.input_demo{
                    self.install_displays(vec![("Desk display · simulated".into(),"simulation".into())]);
                }else{self.request_displays(ctx,true)}
            }
            if before!=self.oled.settings.armed(){self.refresh_tray()}
        });
        card(ui, |ui| {
            ui.strong("Presence timing");
            muted(ui, "How long should PresSense wait before reporting you away?");
            muted(ui, "Absence delay range: 1000–3600000 ms. Values outside this range use the nearest limit.");
            let learned = self.profile_source.as_deref().is_some_and(crate::posture_holdout::has_saved_fields);
            if learned {
                muted(ui, "A learned model is saved. Remove it in Tune to change presence timing or thresholds. You can still save other settings.");
            }
            ui.add_enabled_ui(!learned, |ui| {
                self.profile
                    .slider(ui, "absence_ms", "Absence delay (ms)", 1000..=3_600_000);
                ui.collapsing("Fine-tune detection", |ui| {
                    muted(ui, "Report timeout stops using old readings. Return debounce confirms you’re back before changing state.");
                    self.profile
                        .slider(ui, "stale_ms", "Report timeout (ms)", 200..=10000);
                    let max_return = self.profile.number("stale_ms").saturating_sub(1).min(2000);
                    self.profile
                        .slider(ui, "return_ms", "Return debounce (ms)", 0..=max_return);
                    self.profile.slider(ui, "hysteresis", "Hold sensitivity", 0..=30);
                });
                egui::CollapsingHeader::new("Radar thresholds").show(ui, |ui| {
                    muted(
                        ui,
                        "Set independent motion and still thresholds. Zero disables a gate.",
                    );
                    for (key, label) in [("motion", "Motion"), ("still", "Still")] {
                        let raw = self
                            .profile
                            .value(key)
                            .split(',')
                            .filter_map(|value| value.trim().parse::<u8>().ok())
                            .collect::<Vec<_>>();
                        let mut bank: [u8; 9] = raw.try_into().unwrap_or([0; 9]);
                        let mut changed = false;
                        ui.horizontal_wrapped(|ui| {
                            ui.label(label);
                            for (index, value) in bank.iter_mut().enumerate() {
                                changed |= ui
                                    .add(egui::DragValue::new(value).range(0..=100))
                                    .on_hover_text(format!("Gate {index}"))
                                    .changed();
                            }
                        });
                        if changed {
                            self.profile
                                .set(key, bank.map(|value| value.to_string()).join(","));
                        }
                    }
                });
            });
        });
        card(ui, |ui| {
            ui.strong("Display");
            muted(ui, "Choose what happens when you step away.");
            let mut policy = self.profile.value("away_action").to_owned();
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut policy, "sleep".into(), self.shortcut_label("Sleep & wake", "away_action"));
                ui.selectable_value(&mut policy, "os_idle".into(), "OS idle");
                ui.add_enabled_ui(cfg!(windows), |ui| {
                    ui.selectable_value(&mut policy, "software_shade".into(), "Custom");
                });
            });
            let saver = SaverCapability::for_platform();
            let saver_status_id = egui::Id::new("system_screensaver_status");
            if saver.automatic() && !native::simulation_active() &&
                ui.button("Check Windows screensaver").clicked()
            {
                #[cfg(windows)]
                {
                    ui.data_mut(|data| data.remove::<String>(saver_status_id));
                    self.request_detail(ctx,display_scan::Read::Saver);
                }
            }
            let saver_status = ui.data(|data| data.get_temp::<String>(saver_status_id));
            let configured = saver_status.as_deref().is_some_and(saver_configured);
            ui.add_enabled_ui(saver.automatic() && configured, |ui| {
                ui.selectable_value(&mut policy, "system_screensaver".into(), "System Screensaver");
            });
            if saver.automatic() && !configured && !native::simulation_active() {
                muted(ui, "Set a screensaver in Windows, then choose Check Windows screensaver to enable this option.");
            }
            if let Some(status) = saver_status {
                muted(ui, status.trim());
            }
            if policy == "system_screensaver" {
                muted(ui, "Select all active displays. Automatic dismissal requires the supported Wallpaper Engine saver and an unlocked Windows session. For other savers, use ordinary Windows input. Windows handles sign-in.");
            }
            if policy != self.profile.value("away_action") { self.profile.set("away_action", &policy); }
            self.away_media_settings(ui, &policy);
            let away = policy == "sleep";
            if policy == "software_shade" {
                muted(ui, "Shades selected, supported SDR displays over ordinary desktop apps. Windows still handles its idle and lock policies.");
                muted(ui, "Return or escape clears the shade. If Windows turned displays off, a wake request requires all active displays selected. Sign-in stays with Windows.");
                let mut blank = self.profile.value("shade_blank") == "true";
                if ui.checkbox(&mut blank, "Blank instead of dimming").changed() { self.profile.set("shade_blank", blank); }
                let mut dismiss = self.profile.value("shade_dismiss_input") != "false";
                if ui.checkbox(&mut dismiss, "Dismiss on keyboard or mouse activity").changed() { self.profile.set("shade_dismiss_input", dismiss); }
                muted(ui, "Emergency restore · Ctrl+Alt+Shift+F12. Shading is disabled if Windows cannot reserve the shortcut.");
                muted(ui, "Dismissing waits for a fresh presence and absence cycle. Maximum continuous shade is five minutes.");
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Simulate software shade").clicked() { self.shade_demo = true; }
                    if self.shade_demo && ui.button("Dismiss simulation").clicked() { self.shade_demo = false; }
                });
                if self.shade_demo {
                    if ctx.input(|i| i.events.iter().any(|event| matches!(event, egui::Event::Key { pressed: true, .. }))) {
                        self.shade_demo = false;
                    } else {
                        let shade = if blank { 0 } else { 255 - (self.profile.number("opacity").min(95) * 255 / 100) as u8 };
                        draw_display_preview(ui, &vec![vec![shade / 28; 32]; 9]);
                        muted(ui, "Local simulation · press a key to dismiss.");
                    }
                }
            } else if away {
                muted(ui, "Select every active display for OS sleep and wake. An unselected or ambiguous output uses OS idle.");
            }
            let explicit_port = !self.prefs.port.is_empty() && self.prefs.port != "auto";
            if away && !explicit_port && !self.radar_port().is_empty() {
                muted(ui, "Choose a specific port in Devices before confirming USB wake.");
            }
            let mut verified =
                explicit_port && self.profile.value("wake_route_port") == self.prefs.port;
            if ui
                .add_enabled(
                    platform::live_supported() && away && explicit_port,
                    egui::Checkbox::new(
                        &mut verified,
                        "This USB port stays connected while the display sleeps",
                    ),
                )
                .changed()
            {
                self.profile.set(
                    "wake_route_port",
                    if verified {
                        self.prefs.port.as_str()
                    } else {
                        ""
                    },
                );
            }
            if cfg!(target_os = "linux") {
                let mut enabled = self.profile.value("linux_experimental_dpms") == "true";
                if ui
                    .add_enabled(
                        platform::live_supported() && away,
                        egui::Checkbox::new(&mut enabled, "Enable experimental KWin display power"),
                    )
                    .changed()
                {
                    self.profile.set("linux_experimental_dpms", enabled);
                }
                muted(ui, "Select the Wayland output names from List displays. Direct power is off by default. Plasma handles OS idle when the protocol, session, or selected outputs cannot be verified.");
            }
            muted(ui, "Use a direct host USB port for first setup. Recheck when moving to a hub or monitor KVM. An unverified route uses OS idle without shading.");
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(self.input_demo || platform::live_supported(), egui::Button::new("List displays")).clicked() {
                    if self.input_demo {
                        self.displays_checked = true;
                        self.display_choices = vec![("Desk display · simulated".into(), "simulation".into())];
                    } else {
                        #[cfg(windows)]
                        self.request_displays(ctx,true);
                        #[cfg(not(windows))]
                        {
                            let profile = self.profile.0.clone();
                            let result = self.scan_displays().and_then(|_| self.validate_group(&profile));
                            self.display_feedback(result);
                        }
                    }
                }
                if self.displays_checked {
                    let count = self.display_choices.len();
                    ui.strong(if count == 1 { "1 display found".into() } else { format!("{count} displays found") });
                }
            });
            if self.prefs.groups.is_empty() {
                if !self.displays_checked && !self.prefs.overlay.is_empty() {
                    muted(ui, "Display selection retained. Use List displays to check its name and availability.");
                } else {
                    ui.label("Single display");
                    choose(ui, "overlay-monitor", &mut self.prefs.overlay, &self.display_choices);
                }
                if !self.prefs.overlay.is_empty() && ui.button("Clear single display").clicked() {
                    self.prefs.overlay.clear();
                }
            } else {
                if self.group_ids.is_empty() {
                    ui.label("Display group · List displays to check coverage");
                } else {
                    let count = self.group_ids.len();
                    ui.label(format!("Display group · {count} {}", if count == 1 { "target" } else { "targets" }));
                }
                if ui.button("Clear group").clicked() {
                    self.prefs.groups.clear();
                    self.group_ids.clear();
                    self.displays.clear();
                }
            }
            if self.input_demo { return; }
            if cfg!(windows) && self.display_choices.len() > 1 {
                for (label, _) in &self.display_choices { ui.label(label); }
                if ui.button("Use all detected displays").clicked() {
                    self.notice = self.select_all_displays().err().unwrap_or_default();
                }
            }
            if cfg!(windows) && matches!(policy.as_str(), "sleep" | "system_screensaver") {
                let missing = self.selection_problem(self.selected_ids());
                let effective = if !self.displays_checked {
                    "Selection unchecked · List displays to check coverage"
                } else if !self.prefs.groups.is_empty() && self.group_ids.is_empty() {
                    "Group unchecked · validate the plan or clear the group"
                } else if let Some(reason) = missing.as_deref() {
                    reason
                } else if !self.all_displays_selected() {
                    "OS idle · select all active displays"
                } else if policy == "system_screensaver" && !configured {
                    "Check Windows screensaver to confirm availability"
                } else { self.profile.display_policy(&self.prefs, true) };
                ui.strong(format!("Display plan · {effective}"));
                if self.displays_checked { muted(ui, "Based on the last display check. Saving and starting check again."); }
            }
            ui.collapsing("Display identifiers", |ui| {
                for (label, id) in &self.display_choices { ui.label(label); ui.monospace(id); }
            });
            ui.label("Advanced display group");
            if let Some(file) = display_file(ui, &mut self.notice) {
                #[cfg(windows)]
                self.request_detail(ctx,display_scan::Read::Group(file));
                #[cfg(not(windows))]
                {
                let old = self.prefs.clone();
                let previous = self.group_ids.clone();
                self.prefs.groups = file;
                self.prefs.overlay.clear();
                let profile = self.profile.0.clone();
                if let Err(error) = self.validate_group(&profile) {
                    self.prefs = old;
                    self.group_ids = previous;
                    self.notice = error;
                } else { self.display_feedback(Ok(())); }
                }
            }
            if !self.prefs.groups.is_empty() {
                ui.label(Path::new(&self.prefs.groups).file_name().unwrap_or_default().to_string_lossy().as_ref());
                if ui.button("Validate group plan").clicked() {
                    #[cfg(windows)]
                    self.request_displays(ctx,true);
                    #[cfg(not(windows))]
                    {
                        let profile = self.profile.0.clone();
                        let result = self.scan_displays().and_then(|_| self.validate_group(&profile));
                        self.display_feedback(result);
                    }
                }
                if !self.displays.is_empty() { ui.monospace(&self.displays); }
            }
        });
        card(ui, |ui| {
            ui.strong("Presence actions");
            muted(
                ui,
                "These choices affect the whole computer, including displays outside your group.",
            );
            for (key, label) in [
                ("keep_awake_display", "Keep display awake while present"),
                ("keep_awake_system", "Keep system awake while present"),
            ] {
                let mut enabled = self.profile.value(key) == "true";
                if ui
                    .add_enabled(
                        platform::live_supported(),
                        egui::Checkbox::new(&mut enabled, self.shortcut_label(label, key)),
                    )
                    .changed()
                {
                    self.profile.set(key, enabled);
                }
            }
            if cfg!(target_os = "linux") {
                muted(ui, "KDE’s display-idle inhibition also inhibits Plasma’s automatic suspend. The system setting alone inhibits Plasma’s idle-suspend policy. Manual OS sleep remains under desktop control.");
            }
            let mut lock = self.profile.number("auto_lock_ms") > 0;
            if ui
                .add_enabled(
                    platform::SUPPORTED,
                    egui::Checkbox::new(&mut lock, self.shortcut_label("Lock after confirmed absence", "auto_lock_ms")),
                )
                .changed()
            {
                self.profile
                    .set("auto_lock_ms", if lock { 30000 } else { 0 });
            }
            if lock && platform::SUPPORTED {
                self.profile.slider(
                    ui,
                    "auto_lock_ms",
                    "Lock grace period (ms)",
                    1000..=3_600_000,
                );
            }
            if cfg!(target_os = "macos") {
                muted(ui, "Auto-lock uses macOS’s Lock Screen shortcut. Grant the native PresSense agent Accessibility access first. Touch ID, Apple Watch, and password sign-in are handled by macOS.");
            }
        });
        card(ui, |ui| {
            let label = self.shortcut_label(self.monitoring_menu().action(), "pause");
            if ui
                .add_enabled(platform::live_supported(), egui::Button::new(label))
                .clicked()
            {
                self.toggle_presence(ctx);
            }
        });
        card(ui, |ui| self.camera_settings(ui, ctx));
        card(ui, |ui| {
            self.alert_draft.settings(ui, self.profile.value("away_action"),
                self.profile.value("camera_master") == "true" &&
                    (self.profile.value("camera_pre_sleep") == "true" || self.profile.value("camera_pre_wake") == "true"),
                self.profile.value("away_action") != "software_shade" && self.profile.number("auto_lock_ms") > 0);
            self.notification_theme(ui, ctx);
            self.notification_preview(ui, ctx);
        });
        card(ui, |ui| {
            ui.strong("Keyboard Shortcuts");
            if platform::SUPPORTED {
                if ui.link("Configure monitor input shortcuts").clicked() {
                    self.navigate(Page::Monitors);
                }
                muted(ui, "Leave an entry empty to disable it. Use combinations such as Ctrl+Alt+F9. Valid shortcuts register automatically.");
                let before = (!self.notice.is_empty()).then(|| self.shortcut_draft.clone());
                for (index, (key, label)) in shortcuts::FEATURES.iter().enumerate() {
                    if !shortcuts::supported(index) {
                        continue;
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(*label);
                        self.recorder.capture(ui, key, self.shortcut_draft.entry((*key).into()).or_default());
                    });
                }
                if let Some(previous) = before.filter(|keys| keys != &self.shortcut_draft) {
                    // Only update an error produced by this draft. Registration and save errors stay visible.
                    let validate = |keys| shortcuts::validate(&inputs::bindings(keys, &self.input_targets));
                    if validate(&previous).err().as_deref() == Some(self.notice.as_str()) {
                        self.notice = validate(&self.shortcut_draft).err().unwrap_or_default();
                        ui.ctx().request_repaint();
                    }
                }
            } else {
                muted(ui, "Global shortcuts are available on Windows and macOS.");
            }
        });
        card(ui, |ui| {
            ui.strong("Background & login");
            if self.input_demo {
                muted(ui, "System tray, login and global shortcut registration are off in simulation.");
                return;
            }
            ui.add_enabled(
                    platform::SUPPORTED,
                    egui::Checkbox::new(
                        &mut self.prefs.tray,
                        "Keep monitoring in the tray when I close the window",
                    ),
                );
            if self.paths.portable {
                muted(
                    ui,
                    "Portable mode keeps saves in the chosen folder and disables OS login changes.",
                );
            } else if platform::SUPPORTED {
                ui.checkbox(
                    &mut self.prefs.start_at_login,
                    "Start monitoring on login launch",
                );
                let label = if self.login {
                    "Disable launch at login"
                } else {
                    "Enable launch at login"
                };
                if ui.button(label).clicked() {
                    match platform::login(!self.login, &self.executable) {
                        Ok(()) => {
                            self.login = !self.login;
                            self.notice = "Per-user login preference changed.".into();
                        }
                        Err(error) => self.notice = error,
                    }
                }
                muted(ui, "Login launch starts in your signed-in desktop session.");
            } else {
                muted(
                    ui,
                    "Tray and login support are available on Windows and macOS.",
                );
            }
        });
    }

    fn monitors(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        header(ui, Page::Monitors, "Save the inputs you switch between. Presence changes never switch inputs.");
        if self.input_demo {
            card(ui, |ui| {
                ui.strong("Desk display · simulated");
                for (index, name) in ["DisplayPort", "USB-C"].iter().enumerate() {
                    ui.selectable_value(&mut self.simulated_input, index, *name);
                }
                muted(ui, "Selection changes this preview only. No display commands are sent.");
            });
            return;
        }
        card(ui, |ui| self.input_settings(ui, ctx));
        ui.collapsing("Display timing", |ui| {
            muted(ui, "This is the refresh rate set by your system. The panel’s live rate may differ.");
            if cfg!(windows) {
                if ui.button("Read configured refresh").clicked() {
                    #[cfg(windows)]
                    self.request_detail(ctx,display_scan::Read::Timing);
                }
            } else {
                muted(ui, "Read configured refresh in your system display settings.");
            }
            if !self.monitor_timing.is_empty() { ui.label(&self.monitor_timing); }
            muted(ui, "The tray uses the radar mark while measured live refresh is unavailable.");
        });
        if ui.link("Configure presence-driven display sleep and display groups").clicked() {
            self.navigate(Page::Settings);
        }
    }

    fn display_feedback(&mut self, result: Result<(), String>) {
        if let Err(error) = result {
            self.notice = error;
        } else if shortcuts::validate(&inputs::bindings(&self.shortcut_draft, &self.input_targets))
            .err().as_deref() != Some(self.notice.as_str()) {
            self.notice.clear();
        }
    }

    fn reconcile_display_notice(&mut self) {
        let prefix = "Settings not saved. ";
        let rejected = self.notice.strip_prefix(prefix);
        if !rejected.unwrap_or(&self.notice).starts_with(MISSING_DISPLAY) || !self.displays_checked {
            return;
        }
        let problem = self.selection_problem(self.selected_ids());
        if !matches!(self.profile.value("away_action"), "sleep" | "system_screensaver") || problem.is_none() {
            self.notice.clear();
        } else if let Some(reason) = problem {
            self.notice = if rejected.is_some() { format!("{prefix}{reason}") } else { reason };
        }
    }

    fn save_feedback(&self) -> bool {
        matches!(self.notice.as_str(), "Radar settings saved." | "Profile saved on this computer."
            | "Saved in temporary simulation only. Shortcuts are not registered.")
    }

    fn navigate(&mut self, page: Page) {
        if self.page != page {
            if self.save_feedback() { self.notice.clear(); }
            self.show_verdict = false;
            self.shade_demo = false;
            self.sim_preview = None;
            self.tuning.stop();
            // Opening Tune before Settings can leave an untouched editor on the old wake route.
            if page == Page::Tune && !self.tuning.based_on(self.profile_source.as_deref())
                && !self.tuning.dirty() && !self.tuning.setup.candidate_in_draft
                && self.tuning.validation.frozen.is_none() && self.tuning.validation.review.is_none()
                && self.tuning.validation.learned_review.is_none()
                && (0..4).all(|i| self.tuning.setup.count(i) == 0) {
                self.tuning = Tuning::default();
            }
            self.preview.clear();
            self.recorder.cancel();
            self.playing = None;
            self.page = page;
        }
    }

    fn navigation(&mut self, ctx: &egui::Context, compact: bool) {
        if compact {
            egui::TopBottomPanel::top("compact-navigation")
                .frame(Frame::new().fill(visual_palette(&ctx.style().visuals).panel).inner_margin(10))
                .show(ctx, |ui| {
                    for row in Page::ALL.chunks(3) {
                        ui.columns(3, |columns| {
                            for (column, &page) in columns.iter_mut().zip(row) {
                                self.navigation_button(column, page, true);
                            }
                        });
                    }
                    ui.horizontal_wrapped(|ui| {
                        self.navigation_actions(ui, ctx);
                        muted(ui, &build_label());
                    });
                });
        } else {
            egui::SidePanel::left("navigation")
                .resizable(false)
                .exact_width(180.)
                .frame(Frame::new().fill(visual_palette(&ctx.style().visuals).panel).inner_margin(16))
                .show(ctx, |ui| {
                    ui.label(RichText::new("PresSense").size(27.).strong());
                    muted(ui, "Presence workspace");
                    ui.add_space(18.);
                    for page in Page::ALL { self.navigation_button(ui, page, false); }
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                        muted(ui, &build_label());
                        self.navigation_actions(ui, ctx);
                    });
                });
        }
    }

    fn navigation_button(&mut self, ui: &mut egui::Ui, page: Page, compact: bool) {
        let selected = self.page == page;
        let label = page.navigation_label();
        let response = ui.add(egui::Button::new("").selected(selected)
            .min_size(Vec2::new(ui.available_width(), if compact { 43. } else { 32. })));
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, page.label()));
        let color = if selected { colors(ui).mint } else { colors(ui).text };
        let origin = if compact { response.rect.center_top() + Vec2::new(0., 12.) }
            else { response.rect.left_center() + Vec2::new(15., 0.) };
        page.paint_glyph(ui, origin, color);
        let (point, align) = if compact {
            (response.rect.center_bottom() - Vec2::new(0., 5.), egui::Align2::CENTER_BOTTOM)
        } else {
            (response.rect.left_center() + Vec2::new(31., 0.), egui::Align2::LEFT_CENTER)
        };
        ui.painter().text(point, align, label, egui::FontId::proportional(13.), color);
        if response.on_hover_text(page.label()).clicked() { self.navigate(page); }
    }

    fn navigation_actions(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut selected = self.appearance;
        egui::ComboBox::from_id_salt("appearance-picker")
            .selected_text(format!("Theme · {}", selected.label()))
            .width(122.)
            .show_ui(ui, |ui| {
                for option in Appearance::ALL {
                    let response = ui.add(egui::Button::new(format!("     {}", option.label()))
                        .selected(selected == option).min_size(Vec2::new(104., 25.)));
                    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected == option, option.label()));
                    let swatches = option.resolve(ctx.system_theme()).palette();
                    let center = response.rect.left_center() + Vec2::new(12., 0.);
                    ui.painter().circle_filled(center, 6., swatches.back);
                    ui.painter().circle_stroke(center, 6., Stroke::new(1_f32, swatches.border));
                    ui.painter().circle_filled(center + Vec2::new(2., -1.), 2., swatches.mint);
                    if response.clicked() {
                        selected = option;
                        ui.close_menu();
                    }
                }
            });
        if selected != self.appearance {
            self.appearance = selected;
            self.applied_appearance = selected.resolve(ctx.system_theme());
            theme(ctx, self.applied_appearance);
            self.set_banner_style(ctx);
            if !self.input_demo {
                if let Err(error) = native::save_file(&self.paths.root.join("appearance"), selected.bytes()) {
                    self.notice = error;
                }
            }
        }
        #[cfg(windows)]
        let preparing=self.display_save.is_some();
        #[cfg(not(windows))]
        let preparing=false;
        if preparing || self.autosave.due.is_some() {
            ui.weak("Saving…");
        } else if !self.autosave.error.is_empty() {
            ui.colored_label(colors(ui).amber, "Changes not saved").on_hover_text(&self.autosave.error);
            if ui.button("Retry").clicked() {
                self.autosave.settings = true;
                self.flush_edits(ctx);
            }
        }
        if self.paths.portable {
            ui.label(RichText::new("Portable profile").color(colors(ui).mint));
        }
        let label = self.shortcut_label(self.monitoring_menu().action(), "pause");
        if self.page != Page::Live && self.live.is_some() && ui.button(label).clicked() {
            self.toggle_presence(ctx);
        }
    }
}

impl Desktop {
    fn tray_quit_blocked(&self) -> bool {
        #[cfg(all(windows, debug_assertions))]
        if let Some(probe) = &self.tray_probe { return probe.stage == 7; }
        self.wizard.busy()
    }
}

#[cfg(all(windows, debug_assertions))]
struct TrayProbe {
    stage: usize,
    entered: Option<usize>,
    native_entered: Option<usize>,
    published_stage: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    camera: bool,
    paused: bool,
    result: std::sync::Arc<std::sync::atomic::AtomicBool>,
    visible_quit: bool,
    renderer_sessions_closed: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(all(windows, debug_assertions))]
impl Desktop {
    pub fn tray_probe(visible_quit: bool, resident_lifecycle: bool) -> Result<(), String> {
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let result = done.clone();
        let renderer_sessions_closed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sessions = renderer_sessions_closed.clone();
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = temp.path().to_owned();
        let cleanup = root.clone();
        let stage = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let progress = stage.clone();
        let diagnostic_route = std::sync::Arc::new(std::sync::OnceLock::<WindowRoute>::new());
        let published_route = diagnostic_route.clone();
        let (cancel, watchdog) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            if matches!(watchdog.recv_timeout(Duration::from_secs(12)), Err(mpsc::RecvTimeoutError::Timeout)) {
                let _ = std::fs::remove_dir(&cleanup);
                eprintln!("Tray probe timed out at {}", tray_probe_stage(progress.load(Ordering::Acquire)));
                if let Some(route) = published_route.get() {
                    let (valid, visible, minimized) = route.probe_window();
                    eprintln!("Root valid={valid} visible={visible} minimized={minimized}");
                    for (milestone, action) in route.events() {
                        eprintln!("  {milestone} | {action}");
                    }
                } else {
                    eprintln!("Root route was never initialized");
                }
                std::process::exit(1);
            }
        });
        probe_trace("probe starting");
        let initialize = move |ctx: &egui::Context| -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
                let paths = Paths::new(root.join("unused"), root, true);
                let mut app = Self::new_inner(ctx, paths, PathBuf::new(), true, false, true);
                Tray::bind(ctx, app.action_tx.clone(), app.window_route.clone());
                let _ = diagnostic_route.set(app.window_route.clone());
                app.window_route.note("egui created scratch root", "startup");
                probe_trace("opening scratch tray");
                let tray = Tray::open().map_err(std::io::Error::other)?;
                tray.status(platform::MonitoringMenu::Running, true, false, "", &Default::default());
                app.tray = Some(tray);
                app.window_route.note("scratch tray ready", "startup");
                app.tray_probe = Some(TrayProbe {
                    stage: 0, entered: None, native_entered: None, published_stage: stage, camera: false, paused: false, result, visible_quit,
                    renderer_sessions_closed: sessions,
                });
                Ok(app)
        };
        let run = if resident_lifecycle {
            resident::run("PresSense resident tray probe", eframe::NativeOptions::default(), initialize)
        } else {
            run_window("PresSense tray probe", eframe::NativeOptions::default(), move |cc| {
                let app = initialize(&cc.egui_ctx)?;
                app.bind_root(cc);
                Ok(app)
            }).map_err(|e| e.to_string())
        };
        probe_trace("shutdown event loop returned");
        let _ = cancel.send(());
        run.map_err(|e| e.to_string())?;
        if resident_lifecycle && renderer_sessions_closed.load(Ordering::Acquire) != 4 {
            return Err("The resident probe did not complete four renderer lifetimes".into());
        }
        if done.load(Ordering::Acquire) { Ok(()) } else { Err("Tray probe closed before finishing".into()) }
    }

    fn probe_dispatch(&self, ctx: &egui::Context, action: Action) {
        let route = self.window_route.clone();
        let send = self.action_tx.clone();
        let resident = self.resident_context.is_some();
        let ctx = self.worker_context(ctx);
        std::thread::spawn(move || {
            let still_has_view = || if resident { route.probe_window().0 } else { route.visible() };
            let deadline = Instant::now() + Duration::from_secs(2);
            while still_has_view() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if still_has_view() {
                route.note("assertion failed: root failed to close", action.trace_label());
                return;
            }
            route.note(if resident { "root destroyed" } else { "hidden root observed" }, action.trace_label());
            route.dispatch(&ctx, &send, action);
        });
    }

    fn fail_probe(&mut self, ctx: &egui::Context, reason: &'static str) {
        probe_trace(reason);
        if let Some(probe) = &mut self.tray_probe {
            probe.stage = usize::MAX;
            probe.result.store(false, Ordering::Release);
        }
        self.window_route.note("probe failed", reason);
        self.closing = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        if self.hidden { self.window_route.prepare_hidden_exit(); }
    }

    fn probe_step(&mut self, ctx: &egui::Context) {
        let Some(probe) = &mut self.tray_probe else { return; };
        if self.closing && !matches!(probe.stage, 11 | 12) { return; }
        let previous = probe.stage;
        if self.resident_context.is_some() && !self.hidden &&
            matches!(probe.stage, 4 | 6 | 9) && !self.window_route.visible() {
            ctx.request_repaint_after(Duration::from_millis(10));
            return;
        }
        let events = self.window_route.events();
        match probe.stage {
            0 => {
                probe.stage = 1;
                if !self.window_route.probe_titlebar_close() {
                    self.fail_probe(ctx, "scratch titlebar close failed");
                    return;
                }
            }
            1 if self.hidden => { probe.stage = 2; self.probe_dispatch(ctx, Action::Restore); }
            2 if probe.paused => { probe.stage = 3; self.probe_dispatch(ctx, Action::Shortcut(1)); }
            3 if probe.camera => { probe.stage = 4; self.probe_dispatch(ctx, Action::Open); }
            4 if !self.hidden => { if !self.window_route.visible() {
                    self.fail_probe(ctx, "root still hidden after restore");
                    return;
                } probe.stage = 5; if !self.window_route.probe_titlebar_close() {
                    self.fail_probe(ctx, "scratch titlebar close failed");
                    return;
                } }
            5 if self.hidden => { probe.stage = 6; self.probe_dispatch(ctx, Action::CameraSettings); }
            6 if !self.hidden && self.page == Page::Settings => {
                if !self.window_route.visible() {
                    self.fail_probe(ctx, "root still hidden after restore");
                    return;
                }
                probe.stage = 8;
                if !self.window_route.probe_titlebar_close() {
                    self.fail_probe(ctx, "scratch titlebar close failed");
                    return;
                }
            }
            8 if self.hidden => { probe.stage = 7; self.probe_dispatch(ctx, Action::Quit); }
            7 if events.contains(&("maintenance guard", "quit")) => {
                if !self.hidden || self.window_route.visible() {
                    self.fail_probe(ctx, "guarded Quit changed root visibility");
                    return;
                }
                probe.stage = 9;
                self.probe_dispatch(ctx, Action::InputSettings);
            }
            9 if !self.hidden && self.page == Page::Monitors && probe.visible_quit => {
                probe.stage = 12;
                self.window_route.dispatch(ctx, &self.action_tx, Action::Quit);
            }
            12 if self.closing => { probe.result.store(true, Ordering::Release); }
            9 if !self.hidden && self.page == Page::Monitors => {
                if !self.window_route.visible() {
                    self.fail_probe(ctx, "root still hidden after restore");
                    return;
                }
                probe.stage = 10; if !self.window_route.probe_titlebar_close() {
                    self.fail_probe(ctx, "scratch titlebar close failed");
                    return;
                }
            }
            10 if self.hidden => { probe.stage = 11; self.probe_dispatch(ctx, Action::Quit); }
            11 if self.closing => { probe.result.store(true, Ordering::Release); }
            _ => {}
        }
        if let Some(probe) = &self.tray_probe {
            if probe.stage != previous {
                probe.published_stage.store(probe.stage, Ordering::Release);
                self.window_route.note("probe entered stage", tray_probe_stage(probe.stage));
                probe_trace(format_args!("advanced to {}", tray_probe_stage(probe.stage)));
            }
        }
    }
}

#[cfg(windows)]
fn probe_trace(message: impl std::fmt::Display) {
    use std::io::Write as _;
    let _ = writeln!(std::io::stderr().lock(), "PresSense native: {message}");
}

#[cfg(all(windows, debug_assertions))]
fn tray_probe_stage(stage: usize) -> &'static str {
    match stage {
        0 => "0 startup and first egui update",
        1 => "1 initial close-to-tray",
        2 => "2 hidden pause dispatch",
        3 => "3 hidden camera dispatch",
        4 => "4 Open restores root",
        5 => "5 re-hide before Camera Settings",
        6 => "6 Camera Settings destination",
        7 => "7 guarded hidden Quit",
        8 => "8 re-hide before guarded Quit",
        9 => "9 Monitor Tools destination",
        10 => "10 re-hide before final Quit",
        11 => "11 orderly hidden Quit",
        12 => "12 orderly visible Quit",
        _ => "unknown stage",
    }
}

impl Desktop {
    fn drain_tray(&mut self, ctx: &egui::Context, _outside_frame: bool) {
        if self.closing { return; }
        while let Ok(event) = self.tray_rx.try_recv() {
            self.window_route.note(if self.hidden { "dispatched while hidden" } else { "dispatched" }, event.trace_label());
            #[cfg(all(windows, debug_assertions))]
            if let Some(probe) = &mut self.tray_probe {
                if matches!(event, Action::Restore | Action::Shortcut(1)) {
                    if !self.hidden || self.window_route.visible() {
                        self.fail_probe(ctx, "synthetic toggle changed root visibility");
                        return;
                    }
                    if matches!(event, Action::Restore) { probe.paused = !probe.paused; }
                    else { probe.camera = !probe.camera; }
                    let expected = (!probe.paused, probe.camera);
                    let matched = self.tray.as_ref().is_some_and(|tray| {
                        tray.status(platform::MonitoringMenu::from_live(true, probe.paused), true,
                            probe.camera, "", &Default::default());
                        tray.probe_status() == expected
                    });
                    if !matched {
                        self.fail_probe(ctx, "scratch tray status mismatch");
                        return;
                    }
                    continue;
                }
            }
            match event {
                Action::Open | Action::CameraSettings | Action::InputSettings => {
                    if matches!(event, Action::CameraSettings) {
                        self.navigate(Page::Settings);
                        self.jump_to_camera = true;
                    } else if matches!(event, Action::InputSettings) {
                        self.navigate(Page::Monitors);
                    }
                    self.pending_tray_reopen = true;
                }
                Action::Restore => self.toggle_presence(ctx),
                Action::Shortcut(index) => self.toggle_feature(index, ctx),
                Action::Input(epoch, slot) => self.switch_input(epoch, slot, ctx),
                Action::Quit if self.tray_quit_blocked() => {
                    self.window_route.note("maintenance guard", "quit");
                    self.notice = "Wait for the setup operation to finish before quitting.".into();
                }
                Action::Quit => {
                    self.closing = true;
                    if !self.can_close_after_edits(ctx) {
                        self.pending_tray_reopen = true;
                        #[cfg(windows)]
                        if self.hidden { self.window_route.wake(Action::Open); }
                        ctx.request_repaint();
                        break;
                    }
                    self.window_route.note("orderly close", "quit");
                    self.restore();
                    #[cfg(windows)]
                    if self.hidden && _outside_frame { self.window_route.prepare_hidden_exit(); }
                    break;
                }
            }
        }
    }
}

#[cfg(windows)]
#[path = "resident.rs"]
pub(crate) mod resident;

#[cfg(any(not(windows), debug_assertions))]
pub(crate) fn run_window(
    title: &str,
    options: eframe::NativeOptions,
    make: impl FnOnce(&eframe::CreationContext<'_>) -> Result<Desktop, Box<dyn std::error::Error + Send + Sync>> + 'static,
) -> eframe::Result {
    #[cfg(not(windows))]
    return eframe::run_native(title, options, Box::new(move |cc| Ok(Box::new(make(cc)?))));

    #[cfg(windows)]
    {
        use std::{cell::{Cell, RefCell}, panic::{catch_unwind, AssertUnwindSafe}, rc::Rc};
        use windows_sys::Win32::UI::WindowsAndMessaging::MSG;
        use winit::platform::windows::EventLoopBuilderExtWindows;

        struct WindowState {
            desktop: RefCell<Option<Desktop>>,
            ctx: egui::Context,
            route: WindowRoute,
            deferred: Cell<bool>,
        }

        impl WindowState {
            fn run(&self, work: impl FnOnce(&mut Desktop)) {
                // Take ownership and release the borrow before any app or native
                // operation. Reentrant delivery records a wake for after this call.
                let app = self.desktop.try_borrow_mut().ok().and_then(|mut slot| slot.take());
                let Some(mut app) = app else {
                    self.deferred.set(true);
                    return;
                };
                if catch_unwind(AssertUnwindSafe(|| work(&mut app))).is_err() {
                    probe_trace("application callback panicked");
                    #[cfg(debug_assertions)]
                    if app.tray_probe.is_some() {
                        app.fail_probe(&self.ctx, "caught application callback panic");
                    }
                }
                if let Ok(mut slot) = self.desktop.try_borrow_mut() { *slot = Some(app); }
                if self.deferred.replace(false) { self.route.post_tray_wake("deferred queue"); }
            }
        }

        struct WindowApp(Rc<WindowState>);
        impl eframe::App for WindowApp {
            fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    self.0.run(|app| eframe::App::update(app, ctx, frame));
                }));
                if result.is_err() { probe_trace("egui callback failed"); }
            }
        }

        let slot = Rc::new(RefCell::new(std::rc::Weak::<WindowState>::new()));
        let hook_slot = slot.clone();
        let mut options = options;
        options.event_loop_builder = Some(Box::new(move |builder| {
            builder.with_any_thread(true);
            builder.with_msg_hook(move |message| {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    // Winit supplies a valid MSG pointer for this callback only.
                    let Some(message) = (unsafe { message.cast::<MSG>().as_ref() }) else { return false; };
                    if message.message == windows_sys::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE {
                        if let Some(state) = hook_slot.try_borrow().ok().and_then(|slot| slot.upgrade()) {
                            if state.route.owns_window(message.hwnd) {
                                state.run(|app| {
                                    app.invalidate_display_view();
                                    state.ctx.request_repaint_of(egui::ViewportId::ROOT);
                                });
                            }
                        }
                        return false;
                    }
                    if message.message != platform::TRAY_QUEUE_MESSAGE { return false; }
                    let Some(state) = hook_slot.try_borrow().ok().and_then(|slot| slot.upgrade()) else { return false; };
                    if !state.route.owns_window(message.hwnd) { return false; }
                    state.route.note("native tray wake consumed", "queue");
                    state.run(|app| {
                        #[cfg(debug_assertions)]
                        if let Some(probe) = &mut app.tray_probe {
                            if probe.native_entered != Some(probe.stage) {
                                probe.native_entered = Some(probe.stage);
                                probe_trace(format_args!("dispatch enters {}", tray_probe_stage(probe.stage)));
                            }
                        }
                        app.drain_tray(&state.ctx, true);
                        app.service_control(&state.ctx);
                        if !app.hidden { state.ctx.request_repaint_of(egui::ViewportId::ROOT); }
                        #[cfg(debug_assertions)]
                        if app.tray_probe.as_ref().is_some_and(|probe| matches!(probe.stage, 2 | 3 | 7 | 11 | 12)) {
                            app.probe_step(&state.ctx);
                        }
                    });
                    true
                }));
                match result {
                    Ok(handled) => handled,
                    Err(_) => {
                        probe_trace("native message callback failed");
                        false
                    }
                }
            });
        }));
        eframe::run_native(title, options, Box::new(move |cc| {
            let desktop = catch_unwind(AssertUnwindSafe(|| make(cc)))
                .map_err(|_| std::io::Error::other("PresSense startup callback failed"))??;
            let route = desktop.window_route.clone();
            let state = Rc::new(WindowState {
                desktop: RefCell::new(Some(desktop)), ctx: cc.egui_ctx.clone(),
                route, deferred: Cell::new(false),
            });
            let Ok(mut entry) = slot.try_borrow_mut() else {
                return Err(std::io::Error::other("PresSense window state unavailable").into());
            };
            *entry = Rc::downgrade(&state);
            Ok(Box::new(WindowApp(state)))
        }))
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.window_route.clear_root();
    }
}

impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.update_window(ctx, Some(frame));
    }
}

impl Desktop {
    fn update_window(&mut self, ctx: &egui::Context, frame: Option<&mut eframe::Frame>) {
        let rendered = frame.is_some();
        #[cfg(windows)]
        {
            self.poll_display_save(ctx);
            self.poll_checked_start(ctx);
            self.poll_monitor_drain(ctx);
            self.poll_display_detail(ctx);
        }
        #[cfg(windows)]
        self.service_control(ctx);
        #[cfg(windows)]
        self.finish_review(ctx);
        #[cfg(all(windows, debug_assertions))]
        if let Some(probe) = &mut self.tray_probe {
            if probe.entered != Some(probe.stage) {
                probe.entered = Some(probe.stage);
                probe_trace(format_args!("frame enters {}", tray_probe_stage(probe.stage)));
                self.window_route.note("egui update entered", tray_probe_stage(probe.stage));
            }
        }
        if let Some(deadline) = self.feedback_until {
            let wait = deadline.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                self.feedback_until = None;
                if let Some(tray) = &self.tray {
                    tray.feedback(false);
                }
            } else {
                ctx.request_repaint_after(wait);
            }
        }
        let appearance = self.appearance.resolve(ctx.system_theme());
        if appearance != self.applied_appearance {
            self.applied_appearance = appearance;
            theme(ctx, appearance);
            self.set_banner_style(ctx);
            #[cfg(windows)]
            if !rendered {
                if let Some(alerts) = self.preview_worker() { alerts.sync_style(ctx); }
            }
        }
        self.drain_tray(ctx, false);
        #[cfg(windows)]
        self.oled.suspend(&self.paths,ctx,self.input_task.is_some() || self.closing || self.wizard.open || self.prefs.paused || self.tuning.validation.active() || self.replay.is_some());
        if rendered && self.closing { self.request_validated_close(ctx); }
        #[cfg(windows)]
        if !rendered { self.advance_dormant_quit(ctx, Instant::now()); }
        let reopen = std::mem::take(&mut self.pending_tray_reopen);
        if let Some(result) = self.input_task.as_ref().and_then(|task| match task.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("Monitor input worker closed unexpectedly.".into())),
            Err(mpsc::TryRecvError::Empty) => None,
        }) {
            self.input_task = None;
            ctx.request_repaint();
            self.input_report = match self.discovery.pending.take() {
                Some(path) if path.is_empty() && cfg!(windows) => {
                    self.discovery.finish_monitors(result);
                    String::new()
                }
                Some(path) if path.is_empty() => match result {
                    Err(error) => error,
                    Ok(list) => {
                        self.discovery.choices = inputs::choices(&list, false);
                        "Only uniquely named Shortcuts are available. Verify the action in Shortcuts.".into()
                    }
                },
                Some(path) if self.input_draft[self.input_slot].monitor != path => "Selection changed. Scan this monitor to see its inputs.".into(),
                Some(path) => {
                    self.discovery.scanned = path;
                    self.discovery.switch_blocked = result.is_err();
                    let report = result.unwrap_or_else(|e| e);
                    self.discovery.choices = inputs::choices(&report, true);
                    report
                }
                None => result.unwrap_or_else(|error| error),
            };
            self.notice.clone_from(&self.input_report);
            self.refresh_tray_inputs();
            self.refresh_tray();
        }
        if let Some(task) = &self.camera_task {
            let result = match task.try_recv() {
                Ok(value) => Some(value),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(CameraSetupResult::Notice(
                    "Camera task stopped unexpectedly. Try again.".into())),
            };
            if let Some(result) = result {
                self.camera_task = None;
                self.notice = match result {
                    CameraSetupResult::Notice(message) => message,
                    CameraSetupResult::Tested(message, timing) => {
                        if cfg!(windows) { self.camera_timing = Some(timing); }
                        message
                    }
                    CameraSetupResult::Devices(devices) => {
                        self.cameras = devices;
                        if self.cameras.is_empty() {
                            if cfg!(target_os = "linux") {
                                "No eligible USB camera found. Reconnect it and check that KDE recognizes its video device.".into()
                            } else {
                                "No cameras found. Check the camera connection, shutter and system privacy settings.".into()
                            }
                        } else if !self.profile.value("camera_device").is_empty()
                            && !self.cameras.iter().any(|(id, _)| id == self.profile.value("camera_device"))
                        {
                            "The saved camera is missing. Reconnect it or explicitly select and test a camera.".into()
                        } else if self.profile.value("camera_device").is_empty() {
                            CAMERA_CHOICE.into()
                        } else {
                            "Camera selected. Choose Test camera to check it.".into()
                        }
                    }
                };
            }
        }
        self.wizard.advance();
        if !self.input_demo && self.tuning.validation.frozen.is_some() {
            self.tuning.validation.check_source(&self.wizard.source(self.radar_port()));
        }
        let close = ctx.input(|input| input.viewport().close_requested());
        #[cfg(all(windows, debug_assertions))]
        if close && self.tray_probe.is_some() { self.window_route.note("egui observed close", "close"); }
        if reopen && !self.closing {
            self.hidden = false;
            self.window_route.note("root restored", self.page.label());
            if close { ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose); }
            if let Some(frame) = frame {
                platform::reopen(frame);
                let root = egui::ViewportId::ROOT;
                for cmd in [egui::ViewportCommand::Visible(true), egui::ViewportCommand::Minimized(false), egui::ViewportCommand::Focus] {
                    ctx.send_viewport_cmd_to(root, cmd);
                }
                ctx.request_repaint_of(root);
            }
        } else if close {
            let already_quitting = self.closing;
            self.latch_quit_if_no_tray();
            if !already_quitting && !self.can_close_after_edits(ctx) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if self.tray_quit_blocked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.notice = "Wait for firmware maintenance to finish before closing.".into();
            } else if !self.closing && self.tray.is_some() {
                #[cfg(windows)]
                let retain_view = self.resident_context.is_none();
                #[cfg(not(windows))]
                let retain_view = true;
                if retain_view { ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose); }
                self.hide(ctx);
            } else {
                // A successful save can remove the tray during this frame.
                // At this point the action is Quit, not close-to-tray.
                self.closing = true;
                if self.wait_for_transport_close(ctx) { return; }
                #[cfg(windows)]
                {
                    self.oled.suspend(&self.paths,ctx,true);
                    if !self.display_ready_to_quit(ctx, Instant::now()) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                        return;
                    }
                }
                self.restore();
            }
        }
        #[cfg(all(windows, debug_assertions))]
        if rendered || self.hidden { self.probe_step(ctx); }
        if self
            .live
            .as_ref()
            .is_some_and(|live| live.finished.load(Ordering::Acquire))
        {
            self.stop_transport();
            self.refresh_tray();
            self.notice="Monitoring stopped unexpectedly. Check the selected display and radar port. Close any other app using the radar, then start monitoring again.".into();
        }
        if let Some(check) = &self.check {
            match check.try_recv() {
                Ok(Ok(candidate)) => {
                    if candidate.channel == self.channel {
                        self.candidate = Some(candidate);
                    }
                    self.check = None;
                }
                Ok(Err(error)) => {
                    self.notice = error;
                    self.check = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.check = None;
                    self.notice = "Update check ended early.".into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(share) = &self.sharing {
            if Instant::now() >= share.expires || self.hidden || self.closing {
                self.sharing = None;
            } else {
                ctx.request_repaint_after(share.expires.saturating_duration_since(Instant::now()));
                let mut stop = false;
                egui::TopBottomPanel::top("diagnostic-share").show(ctx, |ui| {
                    ui.label("Local diagnostic snapshot active for up to 60 seconds");
                    ui.label(share.path.display().to_string());
                    stop = ui.button("Stop sharing").clicked();
                });
                if stop { self.sharing = None; }
            }
        }
        if !matches!(self.page, Page::Settings | Page::Monitors) || !ctx.input(|i| i.focused) {
            self.recorder.cancel();
        }
        let view = self.sync_view(ctx);
        #[cfg(windows)]
        if !view.hidden && !view.minimized && !view.closing { self.review_panel(ctx,view.focused); }
        if let Some(worker) = &self.alert_preview {
            if !worker.previewing() || self.live.as_ref().is_some_and(|l| l.alerts.is_some()) {
                if worker.failed() { self.notice = "The notification preview could not be delivered.".into(); }
                self.alert_preview = None;
            }
        }
        if rendered {
            if let Some(alerts) = self.preview_worker() {
                alerts.render(ctx, !view.hidden && !view.minimized);
            }
        }
        #[cfg(windows)]
        self.refresh_display_view(view.focused && !view.hidden && !view.minimized && !view.closing, ctx);
        #[cfg(windows)]
        self.poll_displays();
        if self.page != Page::Tune || !view.focused || view.hidden || view.minimized || view.closing {
            if self.sim_preview.take().is_some() || self.tuning.has_live() || self.tuning.validation.active() {
                let verifying = self.tuning.validation.active();
                self.tuning.stop();
                if self.page == Page::Tune {
                    self.notice = if verifying {
                        "Tune lost focus. Verification stopped. Reconnect preview and start a new verification."
                    } else {
                        "Tune lost focus. Preview disconnected. Completed captures are retained. Reconnect to continue or repeat all four for learned tuning."
                    }.into();
                }
            }
        }
        if !rendered || view.hidden || view.minimized {
            self.tick_edits(ctx, Instant::now());
            return;
        }
        let now = Instant::now();
        if let Some(next) = self.sim_preview {
            if now >= next {
                if let Some(events) = self.recording.as_deref() {
                    self.sim_preview = self.tuning.recorded_practice(now, events, replay_timeout(true))
                        .map(|wait| now + wait);
                    if self.sim_preview.is_none() { self.notice = "Local practice ended. Replay to try again.".into(); }
                } else {
                    self.tuning.practice(now);
                    self.sim_preview = Some(now + Duration::from_millis(200));
                }
            }
            if let Some(due) = self.sim_preview { ctx.request_repaint_after(due.saturating_duration_since(now)); }
        }
        let source = self.wizard.source(self.radar_port());
        if let Err(error) = self.tuning.poll(ctx, now, &source) { self.notice = error.into(); }
        let observation = if view.active() {
            if let Some(replay) = &mut self.replay {
                ctx.request_repaint_after(replay.tick(now));
            }
            self.status(now)
        } else {
            Observation::default()
        };
        if let Some(expires) = observation.expires.filter(|deadline| *deadline > now) {
            ctx.request_repaint_after(expires - now);
        }

        self.draw_edits(ctx, now, view.active(), observation);
        self.sync_view(ctx);
    }
}

impl Desktop {
    fn draw_edits(&mut self, ctx: &egui::Context, now: Instant, active: bool, observation: Observation) {
        let page = self.page;
        let editing = matches!(page, Page::Settings | Page::Effects | Page::Devices);
        let before = editing.then(|| (self.profile.0.clone(), self.prefs.clone(), self.alert_draft, self.shortcut_draft.clone()));
        let targets = (page == Page::Monitors).then(|| self.input_draft.clone());
        self.draw_workspace(ctx, now, active, observation);
        let settings = before.is_some_and(|before| {
            before.0 != self.profile.0 || before.1 != self.prefs || before.2 != self.alert_draft ||
                self.shortcut_draft.iter().any(|(k,v)| before.3.get(k).map_or(!v.is_empty(), |old| v != old))
        });
        if !self.autosave.input_error.is_empty() && self.input_targets == self.input_draft { self.clear_input_error(); }
        self.autosave.schedule(now, settings, targets.is_some_and(|t| t != self.input_draft));
        if page != self.page && self.autosave.due.is_some() { self.flush_edits(ctx); }
        else { self.tick_edits(ctx, now); }
    }

    fn draw_workspace(&mut self, ctx: &egui::Context, now: Instant, active: bool, observation: Observation) {
        if self.input_demo {
            egui::TopBottomPanel::top("simulation").show(ctx, |ui| {
                ui.strong(if self.recording.is_some() { "SIMULATION · Local replay · Temporary profile" }
                    else { "SIMULATION · Synthetic data · Temporary profile" });
            });
        }
        let previous_page = self.page;
        self.navigation(ctx, ctx.input(|input| input.screen_rect().width() < 760.));
        if previous_page != self.page && self.autosave.due.is_some() { self.flush_edits(ctx); }
        // Resolve the recorder before choosing the scroll area that owns the verdict.
        if self.page == Page::Tune && self.tuning.validation.active() {
            if self.tuning.validation.pending() {
                let available = !self.closing && !self.wizard.open && self.live.is_none()
                    && self.camera_task.is_none() && !self.tuning.has_live()
                    && !ctx.input(|i| i.viewport().close_requested());
                let source = self.wizard.source(self.radar_port());
                self.tuning.poll_handoff(&self.paths, &source, available);
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            self.tuning.validation.poll(&self.paths.agent, self.tuning.baseline.as_ref());
            self.show_verdict = !self.tuning.validation.active();
        }
        if self.notice == RESUME_WAIT && observation.link == Link::Tracking && observation.frame.is_some() {
            self.notice.clear();
        }
        self.reconcile_display_notice();
        if self.save_feedback() && (self.settings_changed()
            || (self.notice == "Radar settings saved." && self.tuning.dirty())) {
            self.notice.clear();
        }
        if !self.notice.is_empty() {
            egui::TopBottomPanel::bottom("notice")
                .frame(Frame::new().fill(visual_palette(&ctx.style().visuals).panel).inner_margin(10))
                .show(ctx, |ui| {
                    ui.horizontal_top(|ui| {
                        if quick_icon(ui, QuickIcon::Dismiss, "Dismiss notice").clicked() {
                            self.notice.clear();
                        }
                        ui.vertical(|ui| {
                            ui.add(egui::Label::new(&self.notice).wrap());
                            if self.notice.starts_with("Some changes could not be saved.") && !self.tray_quit_blocked()
                                && ui.button("Quit without failed changes").clicked() {
                                self.closing = true;
                                self.restore();
                                self.request_validated_close(ctx);
                            }
                        });
                    });
                });
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(visual_palette(&ctx.style().visuals).back).inner_margin(22))
            .show(ctx, |ui| {
                if self.page == Page::Tune && self.tuning.validation.active() {
                    // A retry can collapse a long review. Keep recording independent of the editor's scroll offset.
                    egui::ScrollArea::vertical().id_salt("verification-session").show(ui, |ui| {
                        self.tuning_validation(ui, ctx);
                    });
                    return;
                }
                if self.page == Page::Tune {
                    let height = (ui.available_height() * 0.40).min(218.);
                    egui::ScrollArea::vertical().id_salt(("tuning-readout", self.tuning.validation.learned_review.is_some(), self.tuning.posture_preview.active())).max_height(height)
                        .auto_shrink([false, false]).show(ui, |ui| self.tuning_readout(ui, now));
                }
                egui::ScrollArea::vertical()
                    .id_salt(self.page.label())
                    .animated(!self.show_verdict)
                    .show(ui, |ui| match self.page {
                        Page::Live => self.overview(ui, ctx, active, observation),
                        Page::Tune => self.tune(ui, ctx),
                        Page::Effects => self.effects(ui, ctx),
                        Page::Devices => self.devices(ui, ctx),
                        Page::Monitors => self.monitors(ui, ctx),
                        Page::Settings => self.settings(ui, ctx),
                    });
            });
    }
}

fn draw_display_preview(ui: &mut egui::Ui, data: &[Vec<u8>]) {
    let width = ui.available_width().min(475.);
    let height = width * 0.36;
    let (shell, _) = ui.allocate_exact_size(Vec2::new(width, height + 12.), Sense::hover());
    let screen = egui::Rect::from_min_size(shell.min + Vec2::splat(6.), Vec2::new(width - 12., height - 12.));
    let case = egui::Rect::from_min_size(shell.min, Vec2::new(width, height));
    ui.painter().rect_filled(case, 7., colors(ui).border);
    ui.painter().line_segment([shell.center_bottom() - Vec2::new(24., 2.), shell.center_bottom() + Vec2::new(24., -2.)],
        Stroke::new(3_f32, colors(ui).border));
    let cell = Vec2::new(screen.width() / 32., screen.height() / 9.);
    for (y, row) in data.iter().enumerate() {
        for (x, shade) in row.iter().enumerate() {
            let origin = screen.min + Vec2::new(x as f32 * cell.x, y as f32 * cell.y);
            ui.painter().rect_filled(egui::Rect::from_min_size(origin, cell + Vec2::splat(0.2)), 0.,
                Color32::from_gray(shade * 28));
        }
    }
}

fn presence_title(value: Presence) -> &'static str {
    match value {
        Presence::Unknown => "Unknown",
        Presence::Present => "Present",
        Presence::Pending => "Checking absence",
        Presence::Away => "Away",
    }
}

fn radar_mark(ui: &mut egui::Ui, frame: Option<Reading>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 146.), Sense::hover());
    let center = rect.center();
    let col = colors(ui);
    for radius in [18., 36., 54., 68.] {
        ui.painter().circle_stroke(center, radius, Stroke::new(1_f32, col.border));
    }
    for vector in [Vec2::new(69., 0.), Vec2::new(0., 69.)] {
        ui.painter().line_segment([center - vector, center + vector], Stroke::new(1_f32, col.border));
    }
    if let Some(gate) = frame.and_then(|reading| reading.gate) {
        let distance = 10. + f32::from(gate) * 6.2;
        ui.painter().circle_filled(center + Vec2::new(distance * 0.58, -distance * 0.81), 6., col.mint);
    }
    ui.painter().circle_filled(center, 3., col.muted);
}

fn overview_metrics(ui: &mut egui::Ui, ownership: &str, gate: &str, policy: Option<&str>,
                    demo: bool, display_fault: bool) {
    let display = policy.unwrap_or(if demo { "Simulation" } else { "Inactive" });
    let metrics = [("Sensor owner", ownership), ("Strongest gate", gate), ("Display policy", display)];
    if ui.available_width() >= 550. {
        ui.columns(3, |cols| {
            for (col, (label, value)) in cols.iter_mut().zip(metrics) { metric(col, label, value); }
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            for (label, value) in metrics { ui.label(format!("{label} · {value}")); }
        });
    }
    if policy.is_some() && display_fault {
        muted(ui, "Display action unavailable · check output selection and session access.");
    }
}

fn metric(ui: &mut egui::Ui, label: &str, value: &str) {
    card(ui, |ui| {
        muted(ui, label);
        ui.label(RichText::new(value).size(16.).strong());
    });
}

fn graph(ui: &mut egui::Ui, reading: Option<Reading>) {
    graph_height(ui, reading, 157.);
}

fn graph_height(ui: &mut egui::Ui, reading: Option<Reading>, height: f32) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let bottom = rect.bottom() - 22.;
    let top = rect.top() + 8.;
    let width = rect.width() / 9.;
    let painter = ui.painter();
    for fraction in [0., 0.25, 0.5, 0.75, 1.] {
        let y = egui::lerp(bottom..=top, fraction);
        painter.line_segment(
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
            Stroke::new(1_f32, colors(ui).border),
        );
    }
    for gate in 0..9 {
        let center = rect.left() + (gate as f32 + 0.5) * width;
        let highlighted = reading.and_then(|reading| reading.gate) == Some(gate as u8);
        if highlighted {
            let column = egui::Rect::from_min_max(
                egui::pos2(center - width * 0.39, top),
                egui::pos2(center + width * 0.39, bottom),
            );
            painter.rect_filled(column, 4., Color32::from_rgb(30, 47, 53));
        }
        if let Some(reading) = reading {
            for (offset, energy, color) in [
                (-0.11, reading.motion[gate], colors(ui).mint),
                (0.11, reading.still[gate], colors(ui).amber),
            ] {
                let x = center + offset * width;
                let y = bottom - (bottom - top) * f32::from(energy) / 100.;
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(x - width * 0.08, y),
                        egui::pos2(x + width * 0.08, bottom),
                    ),
                    2.,
                    color,
                );
            }
        }
        painter.text(
            egui::pos2(center, bottom + 13.),
            egui::Align2::CENTER_CENTER,
            gate,
            egui::FontId::monospace(12.),
            if highlighted { colors(ui).mint } else { colors(ui).muted },
        );
    }
    if let Some(reading) = reading {
        response.on_hover_text(format!(
            "Motion {:?}\nStill {:?}",
            reading.motion, reading.still
        ));
    }
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    fn click_control(
        ctx: &egui::Context,
        label: &str,
        mut render: impl FnMut(&mut egui::Ui, &egui::Context),
    ) {
        use egui::{Event, Modifiers, PointerButton, Pos2};
        let mut draw = |pointer: Option<(Pos2, bool)>| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(840., 1200.))),
                ..Default::default()
            };
            if let Some((pos, pressed)) = pointer {
                input.events.push(Event::PointerMoved(pos));
                input.events.push(Event::PointerButton {
                    pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
                });
            }
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| render(ui, ctx));
            })
        };
        draw(None);
        let point = draw(None).shapes.iter().find_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) if text.galley.text() == label =>
                Some(text.pos + egui::vec2(4., 5.)),
            _ => None,
        }).unwrap_or_else(|| panic!("missing {label}"));
        draw(Some((point, true)));
        draw(Some((point, false)));
    }

    #[test]
    #[cfg(unix)]
    fn learned_profile_clicks_require_origin_support_and_renewed_consent() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("pressense");
        std::fs::write(&helper, concat!(
            "#!/bin/sh\n",
            "here=${0%/*}\n",
            "printf '%s\\n' \"$1\" >> \"$here/calls\"\n",
            "case \"$1\" in\n",
            "validate-learned) [ \"$3\" = COM9 ] && [ \"$4\" = --display ] && [ \"$5\" = mock-display ] || exit 2; cat \"$here/reply\";;\n",
            "validate) exit 0;;\n",
            "*) exit 2;;\n",
            "esac\n",
        )).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let paths = Paths::new(helper, dir.path().join("profile"), true);
        std::fs::create_dir_all(&paths.root).unwrap();
        let original = "# Keep this note.\naway_action=os_idle\ncamera_master=false\nfuture_native_setting=keep-verbatim\n";
        std::fs::write(&paths.profile, original).unwrap();
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths.clone(), dir.path().join("pressense-desktop"), false, false);
        app.tuning.load(&paths).unwrap();
        let install = |app: &mut Desktop, origin| {
            let (model, score, mut draft) = crate::posture_holdout::tests::learned_profile_fixture();
            draft.hysteresis = 19;
            draft.motion = [1; 9];
            app.prefs.port = "COM9".into();
            app.wizard.fixture_verified_source("COM9", "esp32s3", "0.2.0-alpha.13");
            let source = app.wizard.source(&app.prefs.port);
            app.tuning.draft = Some(draft.clone());
            app.tuning.validation = crate::validation::Validation::fixture_learned_review(model, score, draft, source, origin);
        };
        let click = |app: &mut Desktop, label| click_control(&ctx, label, |ui, _| app.learned_profile_actions(ui));
        let call_count = || std::fs::read_to_string(dir.path().join("calls")).unwrap_or_default().lines().count();
        let persisted = || std::fs::read_to_string(&paths.profile).unwrap();
        install(&mut app, false); // copied/imported score cannot invoke even a capability check
        click(&mut app, "Check learned mode support");
        click(&mut app, "Apply learned draft");
        assert_eq!(call_count(), 0);
        assert_eq!(persisted(), original);

        install(&mut app, true); // injected live-origin bit is only a fixture
        app.prefs.paused = true;
        app.live = Some(Live::control_fixture(&app.prefs, "OS idle", &dir.path().join("monitor-sink")));
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.learned_profile_actions(ui));
        });
        assert!(output.shapes.iter().any(|shape| match &shape.shape {
            egui::Shape::Text(text) => text.galley.text().contains("Tray Pause alone leaves the radar connection open."),
            _ => false,
        }));
        click(&mut app, "Check learned mode support");
        assert_eq!(call_count(), 0, "paused but open must never reach the capability helper");
        click_control(&ctx, "Stop monitoring", |ui, ctx| app.tune(ui, ctx));
        assert!(app.live.is_none());
        click(&mut app, "Check learned mode support");
        assert_eq!(call_count(), 0, "missing display selection stays blocked");
        app.prefs.overlay = "mock-display".into();
        let display = native::LearnedDisplayRoute::Display(app.prefs.overlay.clone());
        std::fs::write(dir.path().join("reply"), "generic native success, not an attestation\n").unwrap();
        click(&mut app, "Check learned mode support");
        assert_eq!(app.tuning.validation.learned_support(&display), Some(false));
        click(&mut app, "Apply learned draft");
        assert_eq!(call_count(), 1);
        assert_eq!(persisted(), original);

        std::fs::write(dir.path().join("reply"), "PS-CALIBRATION-V1 ready\n").unwrap();
        click(&mut app, "Check learned mode support");
        click(&mut app, "Apply learned draft");
        assert_eq!(call_count(), 2, "repaints and unconfirmed clicks do not call native again");
        assert_eq!(persisted(), original);
        app.prefs.overlay = "different-display".into();
        click(&mut app, "Apply learned draft");
        assert_eq!(call_count(), 2, "different selection does not inherit policy confirmation");
        app.prefs.overlay = "mock-display".into();
        click(&mut app, "I reviewed the holdout and want to use this learned draft.");
        assert!(app.tuning.validation.learned_confirmed());

        let concurrent = format!("{original}# changed on disk\n");
        std::fs::write(&paths.profile, &concurrent).unwrap();
        click(&mut app, "Apply learned draft");
        assert!(app.notice.contains("Another settings screen"), "{}", app.notice);
        assert_eq!(persisted(), concurrent);
        assert!(!app.tuning.validation.learned_confirmed());
        std::fs::write(&paths.profile, original).unwrap();
        click(&mut app, "Apply learned draft");
        assert_eq!(call_count(), 3);
        assert_eq!(persisted(), original);

        // The separate Settings editor has both a conflicting radar edit
        // and a legitimate pending camera/privacy preference.
        app.profile.set("motion", "0,99,40,45,0,0,0,0,0");
        app.profile.set("absence_ms", 1900);
        app.profile.set("camera_master", "true");
        click(&mut app, "I reviewed the holdout and want to use this learned draft.");
        click(&mut app, "Apply learned draft");
        let saved = persisted();
        assert_eq!(call_count(), 4);
        assert!(app.notice.contains("Unsaved timing and threshold") && app.notice.contains("other edits are still pending"));
        assert_eq!(app.profile.value("camera_master"), "true");
        assert_eq!(app.profile.value("absence_ms"), "1000");
        assert_eq!(app.profile.value("motion"), "0,45,40,45,0,0,0,0,0");
        assert!(saved.contains("camera_master=false"));
        assert!(saved.contains("calibration_v1_port=COM9\n"));
        assert!(saved.starts_with(original));
        assert!(!saved.contains("hysteresis=19") && !saved.contains("motion=1,1,1,1,1,1,1,1,1"));
        assert!(app.tuning.dirty(), "legacy-only changes are still a separate draft");
        assert!(app.tuning.apply(&paths, &app.wizard.source(&app.prefs.port)).unwrap_err().contains("Remove"));
        assert!(app.live.is_none() && !app.tuning.has_live());

        app.navigate(Page::Settings);
        app.save(&ctx);
        assert_eq!(call_count(), 5);
        let with_camera = persisted();
        assert!(with_camera.contains("camera_master=true"));
        assert!(with_camera.contains("calibration_v1_port=COM9\n"));
        assert_eq!(with_camera.lines().filter(|line| line.starts_with("calibration_v1_")).collect::<Vec<_>>(),
                   saved.lines().filter(|line| line.starts_with("calibration_v1_")).collect::<Vec<_>>());
        // Reopen Tune so its writer compares against the latest saved profile.
        app.tuning.load(&paths).unwrap();
        click(&mut app, "Remove saved learned model");
        assert_eq!(call_count(), 6);
        assert!(!app.tuning.saved_learned());
        let removed = persisted();
        assert!(!crate::posture_holdout::has_saved_fields(&removed));
        assert!(removed.starts_with(&original.replace("camera_master=false", "camera_master=true")));
        assert!(removed.contains("absence_ms=1000"), "successfully saved ordinary radar timings are retained");
        assert!(app.live.is_none() && !app.tuning.has_live());
    }

    #[test]
    #[cfg(unix)]
    fn settings_save_protects_actual_learned_pins_until_ui_removal() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("pressense");
        std::fs::write(&helper, "#!/bin/sh\n[ \"$1\" = validate ] || exit 2\nprintf '%s\\n' validate >> \"${0%/*}/calls\"\n").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let paths = Paths::new(helper, dir.path().join("profile"), true);
        std::fs::create_dir_all(&paths.root).unwrap();
        let (frozen, _, draft) = crate::posture_holdout::tests::learned_profile_fixture();
        let source = crate::validation::Source { port: "COM9".into(), verified: Some(("esp32s3".into(), "0.2.0-alpha.13".into())) };
        let original = "# unrelated comment\naway_action=os_idle\nfuture_native_setting=keep-verbatim\n";
        let saved = frozen.write_profile(original, &draft, None, &source).unwrap();
        std::fs::write(&paths.profile, &saved).unwrap();
        let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(1060., 1200.), time: 0. };
        let mut app = Desktop::new(&ui.ctx, paths.clone(), dir.path().join("pressense-desktop"), false, false);
        let call_count = || std::fs::read_to_string(dir.path().join("calls")).unwrap_or_default().lines().count();
        let persisted = || std::fs::read_to_string(&paths.profile).unwrap();
        ui.click(&mut app, "Settings");
        assert!(ui.visible(&mut app, "Remove it in Tune to change presence timing or thresholds."));

        // Drive the normal Settings Save mouse target, not just the generated
        // disabled widgets. Inject the value changes to exercise the backstop.
        app.profile.set("absence_ms", 1800);
        app.profile.set("return_ms", 130);
        app.profile.set("stale_ms", 500);
        app.profile.set("hysteresis", 12);
        app.profile.set("motion", "0,99,40,45,0,0,0,0,0");
        app.profile.set("still", "0,0,37,40,0,0,0,0,0");
        app.profile.set("camera_master", "true");
        app.save(&ui.ctx);
        for field in ["Remove it in Tune", "Absence delay", "Return debounce", "Report timeout",
                      "Hold sensitivity", "Motion gate thresholds", "Still gate thresholds"] {
            assert!(app.notice.contains(field), "missing {field}: {}", app.notice);
        }
        assert_eq!(persisted(), saved);
        assert_eq!(call_count(), 0);
        assert!(!paths.prefs.exists());

        let changed_disk = format!("{saved}# newer write\n");
        std::fs::write(&paths.profile, &changed_disk).unwrap();
        app.save(&ui.ctx);
        assert!(app.notice.contains("saved radar profile changed"), "{}", app.notice);
        assert_eq!(persisted(), changed_disk);
        assert_eq!(call_count(), 0);
        std::fs::write(&paths.profile, &saved).unwrap();

        // An ordinary non-model toggle may save with the exact pins retained.
        app.profile.0.clone_from(&saved);
        app.profile.set("camera_master", "true");
        app.save(&ui.ctx);
        assert_eq!(call_count(), 1);
        assert!(app.notice.contains("Profile saved"), "{}", app.notice);
        let camera_saved = persisted();
        assert!(camera_saved.contains("camera_master=true") && camera_saved.contains("calibration_v1_timing="));
        assert!(camera_saved.contains("future_native_setting=keep-verbatim") && camera_saved.contains("# unrelated comment"));

        ui.click(&mut app, "Tune");
        click_control(&ui.ctx, "Remove saved learned model", |ui, _| app.learned_profile_actions(ui));
        assert_eq!(call_count(), 2);
        assert!(!crate::posture_holdout::has_saved_fields(&persisted()));
        ui.click(&mut app, "Settings");
        assert!(!ui.visible(&mut app, "Remove it in Tune to change presence timing or thresholds."));
        app.profile.set("absence_ms", 1800);
        app.profile.set("still", "0,0,37,40,0,0,0,0,0");
        app.save(&ui.ctx);
        let final_profile = persisted();
        assert_eq!(call_count(), 3);
        assert!(final_profile.contains("absence_ms=1800"));
        assert!(final_profile.contains("still=0,0,37,40,0,0,0,0,0"));
        assert!(final_profile.contains("camera_master=true") && final_profile.contains("future_native_setting=keep-verbatim"));
        assert!(!crate::posture_holdout::has_saved_fields(&final_profile));
    }

    #[test]
    fn tune_does_not_call_a_disagreeing_legacy_reference_the_saved_learned_verdict() {
        use crate::calibrated_model::{CalibratedModel, ModelRow, Pose};
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("unused"), temp.path().join("profile"), true);
        std::fs::create_dir(&paths.root).unwrap();
        let (frozen, _, draft) = crate::posture_holdout::tests::learned_profile_fixture();
        let source = crate::validation::Source { port: "COM9".into(), verified: Some(("esp32s3".into(), "0.2.0-alpha.13".into())) };
        let baseline = "motion=100,100,100,100,100,100,100,100,100\nstill=100,100,100,100,100,100,100,100,100\n";
        let saved = frozen.write_profile(baseline, &draft, None, &source).unwrap();
        std::fs::write(&paths.profile, saved).unwrap();
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), true, false);
        app.tuning.load(&app.paths).unwrap();
        let legacy = app.tuning.baseline.as_ref().unwrap().clone();
        let samples: [Vec<ModelRow>; 4] = std::array::from_fn(|pose| (0..16).map(|n| {
            let mut energies = [0; 18];
            energies[1] = [31, 13, 3, 83][pose] + (n % 3) as u8;
            energies[12] = [69, 38, 3, 31][pose] + (n % 3) as u8;
            ModelRow { timestamp: 8000 * pose as u64 + 400 * n, sequence: 16 * pose as u64 + n, epoch: 2, energies }
        }).collect());
        let fit = CalibratedModel::fit(samples.each_ref().map(Vec::as_slice));
        let now = Instant::now();
        let start = now - Duration::from_millis(1450);
        let energy = samples[0][0].energies;
        let frame = crate::telemetry::Frame { presence: Presence::Unknown, gate: None, display_ok: false,
            motion: energy[..9].try_into().unwrap(), still: energy[9..].try_into().unwrap() };
        app.tuning.posture_preview.push(start, energy, &legacy);
        app.tuning.posture_preview.activate(fit, &legacy);
        for i in 0..=7 {
            let at = start + Duration::from_millis(200 * i);
            if i != 0 { app.tuning.posture_preview.push(at, energy, &legacy); }
            app.tuning.comparison.saved.update(&legacy, Some((at, frame)), at);
        }
        assert_eq!(app.tuning.comparison.saved.state, Presence::Away);
        assert_eq!(app.tuning.posture_preview.view(now, &legacy).unwrap().stable, Some(Pose::Sit));
        let out = ctx.run(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO, egui::vec2(1000., 1800.))), ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.tuning_readout(ui, now);
                app.posture_preview_card(ui);
            });
        });
        let labels: Vec<_> = out.shapes.iter().filter_map(|entry| match &entry.shape {
            egui::Shape::Text(text) => Some(text.galley.text()), _ => None,
        }).collect();
        for expected in ["Saved learned verdict unavailable", "Legacy reference · Away", "Learned draft · Sit"] {
            assert!(labels.contains(&expected), "{expected}: {labels:?}");
        }
        assert!(!labels.contains(&"Saved · Away"));
    }

    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    fn review_input_error_survives_slot_change() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("no-agent"), temp.path().join("profile"), true);
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), false, false);
        let mut saved = Targets::default();
        saved[0].label = "Desk".into();
        saved[0].destination = if cfg!(windows) { "0F" } else { "Office" }.into();
        if cfg!(windows) { saved[0].monitor = r"\\?\DISPLAY#FIXTURE".into(); }
        app.input_targets = saved.clone();
        app.input_draft = saved.clone();
        app.input_draft[0].label = "Pending".into();
        let mut external = saved.clone();
        external[0].label = "External".into();
        inputs::save(&app.input_path, &external).unwrap();
        let bytes = std::fs::read(&app.input_path).unwrap();
        let epoch = app.input_epoch;
        let keys = app.active_keys.clone();
        app.autosave.inputs = true;
        app.flush_edits(&ctx);
        let error = "Input targets changed or could not be read. Reopen PresSense to check them.";
        let visible = |app: &mut Desktop| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO, egui::vec2(840., 1200.))), ..Default::default() };
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.input_settings(ui, ctx));
            }).shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text().contains(error)))
        };
        visible(&mut app);
        assert!(visible(&mut app));
        for label in ["Target 1", "Target 2"] {
            click_control(&ctx, label, |ui, ctx| app.input_settings(ui, ctx));
        }
        assert_eq!(app.input_slot, 1);
        assert!(visible(&mut app), "slot change hid the save failure");
        assert!(!app.can_close_after_edits(&ctx));
        assert!(app.notice.contains(error));
        assert_eq!(app.input_draft[0].label, "Pending");
        assert!(app.input_targets == saved);
        assert_eq!(app.active_keys, keys);
        assert_eq!(app.input_epoch, epoch);
        assert_eq!(std::fs::read(&app.input_path).unwrap(), bytes);
        click_control(&ctx, "Restore saved inputs", |ui, ctx| app.input_settings(ui, ctx));
        assert!(!visible(&mut app));
        assert!(!app.notice.contains(error));
        assert!(app.can_close_after_edits(&ctx));
    }

    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    fn discard_input_changes_restores_saved_and_empty_slots_without_saving() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("no-agent"), temp.path().join("profile"), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), false, false);
        let mut saved = Targets::default();
        saved[0].label = "Saved desk".into();
        saved[0].shortcut = "Ctrl+Alt+F8".into();
        if cfg!(windows) {
            saved[0].monitor = r"\\?\DISPLAY#FIXTURE".into();
            saved[0].destination = "0F".into();
        } else {
            saved[0].destination = "Office DisplayPort".into();
        }
        inputs::save(&app.input_path, &saved).unwrap();
        let before = std::fs::read(&app.input_path).unwrap();
        app.input_targets.clone_from(&saved);
        app.input_draft.clone_from(&saved);
        app.input_draft[0].label = "Edited draft".into();
        app.input_draft[0].shortcut.clear();
        app.input_slot = 1;
        app.input_draft[1] = saved[0].clone();
        app.input_draft[1].label = "New unsaved target".into();
        let keys = app.active_keys.clone();
        let epoch = app.input_epoch;

        click_control(&ctx, "Restore saved inputs", |ui, ctx| app.input_settings(ui, ctx));

        assert!(app.input_draft == saved && app.input_targets == saved);
        assert_eq!(app.input_slot, 1);
        assert_eq!(app.input_epoch, epoch);
        assert_eq!(app.active_keys, keys);
        assert_eq!(std::fs::read(&app.input_path).unwrap(), before);
        assert!(app.input_task.is_none() && app.registered_keys.is_none());
    }

    #[test]
    fn empty_signed_feed_button_reports_missing_inputs_before_starting_worker() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("no-agent"), temp.path().join("profile"), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), false, false);
        ctx.style_mut(|style| style.animation_time = 0.);
        click_control(&ctx, "Local update feed", |ui, ctx| app.devices(ui, ctx));
        let key = "a5".repeat(32);
        for (channel, feed, supplied_key, expected) in [
            (Channel::App, "", "", "Choose a feed manifest.json and a trusted public key file."),
            (Channel::Firmware, "", key.as_str(), "Choose manifest.json from the signed feed."),
            (Channel::App, "missing-feed-fixture", "", "Choose the trusted public key file for this feed."),
        ] {
            app.channel = channel;
            app.feed = feed.into();
            app.key = supplied_key.into();
            click_control(&ctx, "Check signed feed", |ui, ctx| app.devices(ui, ctx));
            assert_eq!(app.notice, expected);
            assert!(app.check.is_none() && app.candidate.is_none());
        }
        assert_eq!(update_feed_blocker("fixture-feed", &key), None);
        assert!(!app.paths.root.exists());
    }

    #[test]
    fn effects_options_round_trip_through_portable_settings() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("no-agent"), temp.path().join("profile"), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths.clone(), PathBuf::new(), false, false);
        for effect in ["instant", "linear", "ease", "crt", "spiral", "wave", "flicker", "dissolve"] {
            app.profile.set("animation", effect);
            for (key, value) in [
                ("target", "distance"), ("effect_curve", "0,150,550,800,1000"),
                ("distance_near_gate", "2"), ("distance_far_gate", "7"),
                ("distance_opacity", "78"), ("distance_debounce_ms", "185"),
                ("opacity", "48"), ("fade_ms", "725"), ("effect_intensity", "68"),
                ("effect_black_point", "27"),
            ] {
                app.profile.set(key, value);
            }
            save_settings(&paths, Some(ProfileEdit { draft: &app.profile.0, expected: app.profile_source.as_deref() }), &app.prefs, |file, groups| {
                assert!(groups.is_empty());
                assert_eq!(std::fs::read_to_string(file).unwrap(), app.profile.0);
                Ok(())
            }, |_| Ok(())).unwrap();

            app.profile_source = Some(app.profile.0.clone());
            let reopened = Desktop::new(&ctx, paths.clone(), PathBuf::new(), false, false);
            assert_eq!(reopened.profile.0, app.profile.0);
            assert_eq!(reopened.profile.value("animation"), effect);
            assert_eq!(reopened.profile.value("target"), "distance");
            assert_eq!(reopened.profile.value("effect_curve"), "0,150,550,800,1000");
            assert_eq!(reopened.profile.number("effect_black_point"), 27);
            assert!(reopened.live.is_none());
        }
    }

    #[test]
    #[cfg(windows)]
    fn guided_route_pointer_and_persistence() {
        use egui::{Event, Modifiers, PointerButton, Pos2};
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("no-agent"), temp.path().join("empty"), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), false, false);
        let path = r"\\?\DISPLAY#FIXTURE";
        let draw = |app: &mut Desktop, event: Option<(Pos2, bool)>| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(700., 1200.))),
                ..Default::default()
            };
            if let Some((pos, pressed)) = event {
                input.events.push(Event::PointerMoved(pos));
                input.events.push(Event::PointerButton { pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE });
            }
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.input_settings(ui, ctx));
            })
        };
        let click = |app: &mut Desktop, label: &str| {
            draw(app, None);
            let output = draw(app, None);
            let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(t) if t.galley.text() == label => Some(t.pos + egui::vec2(4., 5.)),
                _ => None,
            }).unwrap_or_else(|| panic!("missing {label}"));
            draw(app, Some((pos, true)));
            draw(app, Some((pos, false)));
        };
        let displays = r"Office  \\.\DISPLAY1  SDR  \\?\DISPLAY#FIXTURE";
        app.discovery.finish_monitors(Ok(displays.into()));
        draw(&mut app, None);
        let output = draw(&mut app, None);
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::epaint::Shape::Text(text) if
                text.galley.text() == "Found 1 monitor. Choose one below to enable Scan inputs.")
        }));
        assert!(app.input_draft[0].monitor.is_empty());
        click(&mut app, "Choose...");
        click(&mut app, "Office  Display 1  SDR");
        assert_eq!(app.input_draft[0].monitor, path);
        app.discovery.scanned = path.into();
        app.discovery.choices = inputs::choices("Advertised VCP 0x60 values: 0f 11", true);
        click(&mut app, "Choose...");
        click(&mut app, "DisplayPort 1 (0F)");
        assert_eq!(app.input_draft[0].label, "DisplayPort 1 (0F)");
        app.input_draft[0].label = "My desk".into();
        click(&mut app, "DisplayPort 1 (0F)");
        click(&mut app, "HDMI 1 (11)");
        assert_eq!(app.input_draft[0].label, "My desk");
        assert!(!app.input_path.exists());
        app.autosave.schedule(Instant::now(), false, true);
        app.flush_edits(&ctx);
        let saved = inputs::load(&app.input_path).unwrap();
        assert_eq!(saved[0].monitor, path);
        assert_eq!(saved[0].destination, "11");
        assert!(app.registered_keys.is_none() && app.input_task.is_none());
    }

    #[test]
    fn posture_preview_button_uses_captures_without_writing_a_draft_or_starting_workers() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("absent"), temp.path().join("empty"), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), true, false);
        app.tuning.load(&app.paths).unwrap();
        let draft = app.tuning.draft.clone().unwrap();
        let anchor = Instant::now();
        for pose in 0..4 {
            let start = anchor + Duration::from_millis(11_000 * pose as u64);
            app.tuning.start_capture(pose, start);
            for frame in 0..16 {
                let at = start + crate::calibration::PREPARE + Duration::from_millis(350 * frame);
                let mut energy = [0; 18];
                energy[1] = [31, 13, 3, 83][pose];
                energy[12] = [69, 38, 3, 31][pose];
                let row = app.tuning.posture_preview.push(at, energy, &draft).unwrap();
                app.tuning.setup.receive(at, crate::calibration::Energy(energy), Some(row));
            }
            app.tuning.setup.finish_continuous(start + crate::calibration::PREPARE + crate::calibration::CAPTURE);
        }
        click_control(&ctx, "Fit and compare posture bands", |ui, _| app.posture_preview_card(ui));
        assert!(app.tuning.posture_preview.active());
        assert_eq!(app.tuning.posture_preview.separated_pairs, 63);
        let mut view=Workspace {ctx:ctx.clone(),size:egui::vec2(480.,450.),time:0.};
        app.page=Page::Tune;
        assert!(view.visible(&mut app,"Posture fit ready"));
        assert!(!app.tuning.dirty() && !app.tuning.setup.candidate_in_draft);
        assert!(app.tuning.validation.frozen.is_none() && !app.tuning.validation.accepted);
        assert!(app.live.is_none() && app.camera_task.is_none() && !app.paths.profile.exists());
        app.tuning.posture_preview.interrupt();
        app.tuning.posture_preview.push(anchor + Duration::from_secs(60), [0; 18], &draft).unwrap();
        click_control(&ctx, "Fit and compare posture bands", |ui, _| app.posture_preview_card(ui));
        assert!(!app.tuning.posture_preview.active());
        assert!(app.tuning.posture_preview.note.is_none(), "Fit ran on old captures");
        let mut ui = Workspace { ctx: ctx.clone(), size: egui::vec2(1060.,4900.), time: 0. };
        app.page = Page::Tune;
        assert!(ui.visible(&mut app, "Recapture all four"));
        assert!(ui.visible(&mut app, "Cancel draft discards all posture samples"));
        for label in ["Sit normally", "Lean back", "Step away", "Return to your seat"] {
            assert!(ui.visible(&mut app, &format!("{label} · 16 reports · previous session")), "{label}");
        }
        let start = anchor + Duration::from_secs(70);
        app.tuning.start_capture(0, start);
        app.tuning.setup.cancel();
        assert!(ui.visible(&mut app, "Sit normally · 16 reports · previous session"));
        app.tuning.start_capture(0, start);
        for frame in 0..16 {
            let at = start + crate::calibration::PREPARE + Duration::from_millis(350 * frame);
            let row = app.tuning.posture_preview.push(at, [30;18], &draft).unwrap();
            app.tuning.setup.receive(at, crate::calibration::Energy([30;18]), Some(row));
        }
        app.tuning.setup.finish_continuous(start + crate::calibration::PREPARE + crate::calibration::CAPTURE);
        assert!(!ui.visible(&mut app, "Sit normally · 16 reports · previous session"));
        assert!(ui.visible(&mut app, "Lean back · 16 reports · previous session"));
        assert!(ui.visible(&mut app, "Recapture all four"));
        assert!(!app.tuning.validation.accepted);
        assert!(!app.tuning.dirty() && !app.paths.profile.exists());
    }

    #[test]
    fn r4c_camera_selection_feedback() {
        for notice in ["Choose a camera, check camera permissions, and test it.", "Settings not saved. Write failed."] {
            let tmp = tempfile::tempdir().unwrap();
            let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
            let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(1060.,4200.), time: 0. };
            let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
            app.page = Page::Settings;
            app.cameras = vec![("0".repeat(64), "USB Webcam HD".into())];
            app.notice = notice.into();
            ui.click(&mut app, "Select a camera");
            ui.click(&mut app, "USB Webcam HD");
            assert_eq!(app.profile.value("camera_device"), "0".repeat(64));
            assert_eq!(app.notice, if notice == "Choose a camera, check camera permissions, and test it." { "" } else { notice });
            assert!(!ui.visible(&mut app,"Select a camera from the list."));

            assert!(app.camera_task.is_none());
        }
    }

    #[test]
    fn simulation_controls_use_no_device_or_os_workers() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("absent"), temp.path().join("empty"), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), true, false);
        assert!(app.wizard.simulated);
        click_control(&ctx, "Set up & validate radar", |ui, ctx| app.devices(ui, ctx));
        assert!(app.wizard.open && app.wizard.simulated);
        assert_eq!(app.wizard.port, "simulation");
        click_control(&ctx, "Close setup", |ui, ctx| app.devices(ui, ctx));
        click_control(&ctx, "Set up & validate radar", |ui, ctx| app.devices(ui, ctx));
        assert!(app.wizard.open && !app.wizard.busy());
        click_control(&ctx, "Validate bridge & radar", |ui, ctx| app.devices(ui, ctx));
        app.wizard.advance();
        assert!(app.wizard.last_check().contains("passed"));
        click_control(&ctx, "Close setup", |ui, ctx| app.devices(ui, ctx));
        click_control(&ctx, "Find cameras", |ui, ctx| app.camera_settings(ui, ctx));
        assert_eq!(app.cameras.len(), 1);
        let mut ui = Workspace { ctx: ctx.clone(), size: egui::vec2(1060.,4200.), time: 0. };
        app.page = Page::Settings;
        assert!(ui.visible(&mut app, "Select a camera from the list."));
        assert!(!ui.visible(&mut app, "Choose Find cameras"));
        app.profile.set("camera_device", app.cameras[0].0.clone());
        click_control(&ctx, "Test camera", |ui, ctx| app.camera_settings(ui, ctx));
        assert!(app.notice.contains("Simulation"));
        app.begin_camera_task(&ctx, CameraSetup::Permission);
        assert!(app.notice.contains("no camera permission"));
        click_control(&ctx, "USB-C", |ui, ctx| app.monitors(ui, ctx));
        assert_eq!(app.simulated_input, 1);
        app.prefs.tray = true;
        app.apply_tray();
        assert!(app.input_task.is_none() && app.camera_task.is_none() && app.live.is_none());
        assert!(app.tray.is_none() && app.registered_keys.is_none() && app.sharing.is_none());
        assert!(!app.paths.root.exists());
    }

    #[test]
    fn replay_expires_on_the_native_profile_boundary() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("absent"), temp.path().join("empty"), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), true, false);
        let start = Instant::now();
        let sample = Event::Sample(Reading { presence: Presence::Present, gate: Some(2),
            display_ok: false, motion: [33; 9], still: [10; 9] });
        let timeline = vec![(0, Event::Attached), (0, sample), (1000, Event::Lost)];
        let mut sensor = Sensor::default();
        sensor.accept(start, Event::Attached);
        sensor.accept(start, sample);
        app.replay = Some(Replay { timeline: timeline.clone(), start, cursor: 2, sensor, stale: replay_timeout(false) });
        for (local, profile) in [(false, include_str!("../../tests/fixtures/fast.conf")), (true, DEFAULT_PROFILE)] {
            app.recording = local.then(|| timeline.clone());
            app.replay.as_mut().unwrap().stale = replay_timeout(local);
            let limit = Duration::from_millis(Draft::load(profile).stale);
            assert_eq!(app.status(start + limit - Duration::from_millis(1)).link, Link::Tracking);
            let stale = app.status(start + limit);
            assert_eq!(stale.link, Link::Stale);
            assert_eq!(stale.age, Some(limit));
            assert!(stale.frame.is_none() && stale.detail.is_none());
        }
    }

    #[test]
    fn offscreen_workspace_uses_real_navigation_and_expiring_engineering_evidence() {
        use egui::{Event as Input, Modifiers, PointerButton, Pos2};
        let temp = tempfile::tempdir().unwrap();
        for width in [482., 1060.] {
            let ctx = egui::Context::default();
            let paths = Paths::new(temp.path().join("absent"), temp.path().join("empty"), true);
            let mut app = Desktop::new(&ctx, paths, PathBuf::new(), true, false);
            let start = Instant::now();
            let mut sensor = Sensor::default();
            for line in ["PS2 1 0 attached", "PS2 1 0 frame present 2 1 0 4 90 0 0 0 0 0 0 0 0 70 0 0 0 0 0 0",
                "PS2 1 0 detail motion none 0 none"] {
                sensor.accept(start, crate::telemetry::parse(line.as_bytes()).unwrap().2);
            }
            app.replay = Some(Replay { timeline: vec![], start, cursor: 0, sensor, stale: replay_timeout(false) });
            let draw = |app: &mut Desktop, ms, pointer: Option<(Pos2, bool)>| {
                let now = start + Duration::from_millis(ms);
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 720.))),
                    ..Default::default()
                };
                if let Some((pos, pressed)) = pointer {
                    input.events.push(Input::PointerMoved(pos));
                    input.events.push(Input::PointerButton { pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE });
                }
                let observation = app.status(now);
                let output = ctx.run(input, |ctx| app.draw_workspace(ctx, now, true, observation));
                let mut visible = Vec::new();
                for shape in &output.shapes {
                    if let egui::Shape::Text(text) = &shape.shape {
                        let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                        if shape.clip_rect.contains(rect.center()) {
                            visible.push((text.galley.text().to_owned(), rect.center()));
                        }
                    }
                }
                assert!(!ctx.tessellate(output.shapes, output.pixels_per_point).is_empty());
                visible
            };
            draw(&mut app, 0, None);
            app.notice = "Presence monitoring resumed. Waiting for fresh radar data.".into();
            let fresh = draw(&mut app, 100, None);
            assert!(app.notice.is_empty(), "fresh frame left waiting footer");
            assert!(fresh.iter().any(|(s, _)| s.contains("fresh · 100 ms ago")), "{fresh:?}");
            assert!(fresh.iter().any(|(s, _)| s.contains("Evidence: motion gate")));
            app.notice = RESUME_WAIT.into();
            let stale = draw(&mut app, 400, None);
            assert_eq!(app.notice, RESUME_WAIT);
            app.notice.clear();
            assert!(stale.iter().any(|(s, _)| s == "Signal lost"));
            assert!(!stale.iter().any(|(s, _)| s.contains("Evidence: motion gate")));
            let (_, pos) = stale.iter().find(|(label, _)| label == "Tune").unwrap();
            draw(&mut app, 410, Some((*pos, true)));
            draw(&mut app, 420, Some((*pos, false)));
            assert!(app.page == Page::Tune);
            let tune = draw(&mut app, 430, None);
            for name in ["Saved ·", "Draft ·", "SIMULATION"] {
                assert!(tune.iter().any(|(s, _)| s.starts_with(name)), "{tune:?}");
            }
            assert!(app.live.is_none() && app.camera_task.is_none() && app.input_task.is_none());
            assert!(!app.paths.root.exists());
        }
    }

    #[test]
    fn tune_shows_original_fit_warning_without_approving_or_relabeling() {
        use crate::calibration::{Energy, PREPARE, CAPTURE};
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("absent"), temp.path().join("empty"), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), true, false);
        app.open_tuning();
        app.tuning.load(&app.paths).unwrap();
        let start = Instant::now();
        for stage in 0..4 {
            let begin = start + Duration::from_secs(12 * stage as u64);
            app.tuning.setup.start(stage, begin);
            for index in 0..30 {
                let mut values = [0; 18];
                values[2] = if stage == 2 && index >= 2 { 10 } else { 30 };
                app.tuning.setup.sample(begin + PREPARE + Duration::from_millis(index * 200), Energy(values));
            }
            app.tuning.setup.finish(begin + PREPARE + CAPTURE);
        }
        app.tuning.fit_in_draft();
        app.tuning.adjust_fit(0, 12);
        for width in [482., 1060.] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 2400.))),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| app.draw_workspace(ctx, start, false, Observation::default()));
            let labels: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()), _ => None,
            }).collect();
            for expected in ["Capture quality · original fit", "Away · 2 of 30 reports matched presence",
                "First 3 seconds · 2/15", "Retry Away."] {
                assert!(labels.iter().any(|s| s.starts_with(expected)), "{expected}");
            }
        }
        assert!(!app.tuning.validation.accepted && !app.paths.root.exists());
    }

    // Exercise the normal workspace, including navigation and clipping. Position
    // pointer events from the visible text rather than fixed pixel coordinates.
    struct Workspace {
        ctx: egui::Context,
        size: Vec2,
        time: f64,
    }

    impl Workspace {
        fn draw(&mut self, app: &mut Desktop, events: Vec<egui::Event>) -> Vec<(String, egui::Pos2)> {
            // Other harnesses may already have advanced this shared egui context.
            self.time = self.time.max(self.ctx.input(|input| input.time)) + 0.1;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let out = self.ctx.run(input, |ctx| {
                app.draw_workspace(ctx, Instant::now(), false, Observation::default());
            });
            out.shapes.iter().filter_map(|shape| {
                let egui::Shape::Text(text) = &shape.shape else { return None };
                let point = text.pos + egui::vec2(5., text.galley.size().y.min(16.) / 2.);
                if text.galley.text().len() == 1 && text.galley.text().as_bytes()[0].is_ascii_digit()
                    && !shape.clip_rect.contains_rect(text.visual_bounding_rect()) { return None; }
                shape.clip_rect.contains(point).then(|| (text.galley.text().to_owned(), point))
            }).collect()
        }

        fn visible(&mut self, app: &mut Desktop, label: &str) -> bool {
            self.draw(app, vec![]).iter().any(|(text, _)| text.contains(label))
        }

        fn click(&mut self, app: &mut Desktop, label: &str) {
            use egui::{Event, Modifiers, PointerButton};
            self.draw(app, vec![]);
            let labels = self.draw(app, vec![]);
            let pos = labels.iter().find(|(s, _)| s == label)
                .unwrap_or_else(|| panic!("missing {label} in {labels:?}")).1;
            self.draw(app, vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.draw(app, vec![Event::PointerMoved(pos), Event::PointerButton {
                    pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
                }]);
            }
        }

        fn scroll(&mut self, app: &mut Desktop, distance: f32) {
            let pos = egui::pos2(self.size.x / 2., self.size.y - 80.);
            self.draw(app, vec![egui::Event::PointerMoved(pos), egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0., distance),
                modifiers: egui::Modifiers::NONE,
            }]);
            for _ in 0..8 { self.draw(app, vec![]); }
        }
    }

    #[test]
    fn setup_reentry_without_devices() {
        for width in [482., 1060.] {
            let temp = tempfile::tempdir().unwrap();
            let paths = Paths::new(temp.path().join("absent"), temp.path().join("empty"), true);
            let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(width, 720.), time: 0. };
            let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
            ui.click(&mut app, "Devices");
            for _ in 0..2 {
                assert!(ui.visible(&mut app, "Setup stops monitoring"));
                ui.click(&mut app, "Set up & validate radar");
                assert!(app.wizard.open && app.wizard.simulated);
                ui.click(&mut app, "Close setup");
                assert!(!app.wizard.open);
            }
            assert!(!app.paths.root.exists() && app.live.is_none());
        }
    }

    #[test]
    fn workspace_bridge_reentry_and_recovery_consent() {
        for width in [482., 1060.] {
            let temp = tempfile::tempdir().unwrap();
            let paths = Paths::new(temp.path().join("absent"), temp.path().join("empty"), true);
            let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(width, 720.), time: 0. };
            let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
            app.prefs.port = "simulation".into();
            ui.click(&mut app, "Devices");
            ui.click(&mut app, "Set up & validate radar");
            assert_eq!(app.wizard.port, "simulation");
            ui.click(&mut app, "Close setup");
            ui.click(&mut app, "Overview");
            assert!(app.page == Page::Live && !app.wizard.open);
            ui.click(&mut app, "Devices");
            ui.scroll(&mut app, -1200.);
            if ui.visible(&mut app, "Back to radar setup") {
                ui.click(&mut app, "Back to radar setup");
                for _ in 0..12 { ui.draw(&mut app, vec![]); }
            } else {
                ui.scroll(&mut app, 1200.);
            }
            ui.click(&mut app, "Set up & validate radar");
            assert!(app.wizard.open && !app.wizard.busy());
            ui.click(&mut app, "Validate bridge & radar");
            app.wizard.replace_simulated_health_with_heartbeat_only();
            app.wizard.advance();
            assert!(ui.visible(&mut app, "Observed 0 fresh radar reports"));
            assert!(!ui.visible(&mut app, "Use this bridge"));
            ui.scroll(&mut app, -1200.);
            assert!(ui.visible(&mut app, "heartbeat received, zero fresh"));
            ui.scroll(&mut app, 1200.);
            // The packaged build label can wrap in compact navigation.
            if !ui.draw(&mut app, vec![]).iter().any(|(s, _)| s == "Identify and check board") {
                ui.scroll(&mut app, -180.);
            }
            ui.click(&mut app, "Identify and check board");
            app.wizard.advance();
            ui.scroll(&mut app, -1200.);
            ui.click(&mut app, "Advanced firmware recovery");
            ui.scroll(&mut app, -1200.);
            ui.click(&mut app, "Reflash current firmware");
            assert!(!app.wizard.busy());
            let consent = "I confirm a same-version recovery write to this board. The radar is disconnected and USB is secure.";
            // The macOS accessory guidance can push the checkbox above the viewport.
            if !ui.visible(&mut app, consent) { ui.scroll(&mut app, 160.); }
            ui.click(&mut app, consent);
            app.wizard.assert_recovery_armed();
            // Reset is hidden in demo. Exercise only the local reset in an empty
            // temporary profile, with no runtime, native agent or setup job.
            app.ports.clear(); // No selectable job target while exercising the real local reset.
            app.wizard.simulated = false;
            ui.scroll(&mut app, -1200.);
            ui.click(&mut app, "Reset setup tools");
            ui.scroll(&mut app, 1200.);
            assert!(ui.visible(&mut app, "app-managed environment was reset"), "width {width}");
            app.wizard.simulated = true;
            ui.scroll(&mut app, -1200.);
            assert!(!ui.draw(&mut app, vec![]).iter().any(|(text, _)|
                text == "Advanced firmware recovery" || text == "Reflash current firmware"));
            app.wizard.assert_recovery_cleared();
            assert!(!app.wizard.busy() && app.live.is_none() && !app.paths.root.exists());
        }
    }


    #[cfg(windows)]
    #[test]
    fn closure3_duplicate_shortcut_clears_only_when_resolved() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
        let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(1060., 4200.), time: 0. };
        let mut app = Desktop::new(&ui.ctx, paths.clone(), PathBuf::new(), true, false);
        app.page = Page::Settings;
        app.input_demo = false;
        app.prefs.overlay = "Studio".into();
        app.saved_prefs = app.prefs.clone();
        app.profile_source = Some(app.profile.0.clone());
        app.display_choices = vec![("Studio 39".into(), "Studio".into())];
        app.displays_checked = true;
        for key in ["pause", "keep_awake_display"] {
            app.shortcut_draft.insert(key.into(), "Ctrl+Alt+K".into());
        }
        let mut prefs = app.prefs.clone();
        prefs.shortcuts = app.shortcut_draft.clone();
        let keys = inputs::bindings(&prefs.shortcuts, &app.input_targets);
        let duplicate = "Toggle keep display awake conflicts with Pause / resume presence monitoring.";
        assert_eq!(shortcuts::validate(&keys).unwrap_err(), duplicate);
        let error = save_settings(&paths, Some(ProfileEdit { draft: &app.profile.0.clone(), expected: None }), &prefs, |_, _| Ok(()), |restore| {
            assert!(!restore);
            assert!(!app.replace_shortcuts(keys.clone(), app.input_epoch, &ui.ctx));
            Err(app.notice.clone())
        }).unwrap_err();
        assert_eq!(error, duplicate);
        assert!(ui.visible(&mut app, duplicate));
        ui.click(&mut app, "Clear single display");
        assert!(app.prefs.overlay.is_empty());
        assert!(ui.visible(&mut app, duplicate));
        app.prefs.overlay = "Studio".into();
        assert!(ui.visible(&mut app, duplicate));
        ui.click(&mut app, "Clear");
        assert_eq!(app.shortcut_draft["pause"], "");
        assert_eq!(app.shortcut_draft["keep_awake_display"], "Ctrl+Alt+K");
        assert!(app.settings_changed());
        assert!(!ui.visible(&mut app, duplicate), "resolved duplicate survived clearing Pause");
        ui.click(&mut app, "Clear");
        assert!(!app.settings_changed());
        assert!(app.notice.is_empty());
        for warning in ["Settings not saved. Write failed.", "Toggle keep display awake: shortcut is already occupied."] {
            app.shortcut_draft.insert("pause".into(), "Ctrl+Alt+K".into());
            app.notice = warning.into();
            ui.click(&mut app, "Clear");
            assert_eq!(app.notice, warning);
        }
        assert!(app.active_keys.is_empty() && app.registered_keys.is_none());
        assert!(!paths.prefs.exists() && !paths.profile.exists());
    }

    #[test]
    fn closure2_missing_save_context() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
        let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(1060., 2900.), time: 0. };
        let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
        app.input_demo = false;
        app.page = Page::Settings;
        app.profile.set("away_action", "system_screensaver");
        app.prefs.groups = "Dual.groups".into();
        app.group_ids = vec!["A".into(), "B".into()];
        app.display_choices = vec![("Studio 39".into(), "A".into())];
        app.display_names.insert("b".into(), "Office 27".into());
        app.displays_checked = true;
        let reason = app.selection_problem(app.selected_ids()).unwrap();
        app.notice = format!("Settings not saved. {reason}");
        app.navigate(Page::Live);
        app.navigate(Page::Settings);
        ui.draw(&mut app, vec![]);
        assert!(app.notice.contains("Office 27"));
        ui.click(&mut app, "Clear group");
        app.prefs.overlay = "A".into();
        ui.draw(&mut app, vec![]);
        assert!(app.all_displays_selected());
        assert!(app.notice.is_empty(), "{}", app.notice);
        assert!(!reason.contains('→'));
        assert!(reason.contains("OS idle"), "{reason}");
        app.prefs.overlay.clear();
        app.prefs.groups = "Dual.groups".into();
        app.group_ids = vec!["A".into(), "B".into()];
        app.notice = format!("Settings not saved. {reason}");
        app.display_choices.push(("Office 27".into(), "B".into()));
        ui.draw(&mut app, vec![]);
        assert!(app.notice.is_empty(), "reconnected screen");
        for error in ["Settings not saved. The screensaver is unavailable.", "Settings not saved. Write failed."] {
            app.notice = error.into();
            ui.draw(&mut app, vec![]);
            assert_eq!(app.notice, error);
        }
    }

    #[test]
    fn r5c2_overview_focus() {
        for width in [420., 960.] {
            let tmp = tempfile::tempdir().unwrap();
            let ctx = egui::Context::default();
            let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
            let mut app = Desktop::new(&ctx, paths, PathBuf::new(), true, false);
            let draw = |app: &mut Desktop, view, link| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 960.))),
                    ..Default::default()
                };
                let output = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        app.overview(ui, ctx, view, Observation { link, ..Default::default() });
                    });
                });
                output.shapes.iter().filter_map(|s| match &s.shape {
                    egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                    _ => None,
                }).collect::<Vec<_>>().join("\n")
            };
            let cold = draw(&mut app, false, Link::default());
            assert!(cold.contains("None") && cold.contains("Inactive"), "{cold}");
            app.replay = Some(Replay { timeline: vec![], start: Instant::now(), cursor: 0,
                sensor: Sensor::default(), stale: replay_timeout(false) });
            let hidden = draw(&mut app, false, Link::default());
            assert!(hidden.contains("Telemetry hidden") && hidden.matches("Hidden while unfocused").count() == 3, "{hidden}");
            assert!(!hidden.contains("None") && !hidden.contains("List displays") && !hidden.contains("Simulation"));
            let active = draw(&mut app, true, Link::Tracking);
            assert!(active.contains("Synthetic replay") && active.contains("Simulation"), "{active}");
            assert!(!active.contains("Hidden while unfocused"));
        }
    }

    #[test]
    fn r5c_tune_before_settings() {
        let tmp=tempfile::tempdir().unwrap();
        let mut ui=Workspace {ctx:Default::default(),size:egui::vec2(1060.,760.),time:0.};
        let paths=Paths::new(tmp.path().join("absent"),tmp.path().join("profile"),true);
        let mut app=Desktop::new(&ui.ctx,paths,PathBuf::new(),true,false);
        app.navigate(Page::Tune);
        ui.draw(&mut app,vec![]);
        assert!(app.tuning.based_on(None) && app.tuning.draft.is_some());
        if cfg!(windows) {assert!(app.learned_route_issue("COM42").unwrap().contains("Saved route: none"));}
        app.navigate(Page::Settings);
        app.prefs.port="COM42".into();
        app.profile.set("wake_route_port","COM42");
        app.profile.set("away_action","sleep");
        let saved=app.profile.0.clone();
        save_settings(&app.paths, Some(ProfileEdit { draft: &saved, expected: None }),&app.prefs,|_,_|Ok(()),|_|Ok(())).unwrap();
        app.profile_source=Some(saved.clone());
        app.saved_prefs=app.prefs.clone();
        app.navigate(Page::Tune);
        ui.draw(&mut app,vec![]);
        assert!(app.tuning.based_on(Some(&saved)), "Tune still uses the pre-save profile without COM42");
        assert!(app.learned_route_issue("COM42").is_none());
        assert!(!app.tuning.validation.accepted && !app.tuning.validation.learned_confirmed());
        let edited=app.tuning.draft.as_mut().unwrap();
        edited.absence=12345;
        app.navigate(Page::Settings);
        app.profile.set("wake_route_port","COM43");
        let changed=app.profile.0.clone();
        save_settings(&app.paths, Some(ProfileEdit { draft: &changed, expected: Some(&saved) }),&app.prefs,|_,_|Ok(()),|_|Ok(())).unwrap();
        app.profile_source=Some(changed.clone());
        app.navigate(Page::Tune);
        ui.draw(&mut app,vec![]);
        assert_eq!(app.tuning.draft.as_ref().unwrap().absence,12345);
        assert!(!app.tuning.based_on(Some(&changed)));
        assert!(app.learned_route_issue("COM42").unwrap().contains("Cancel draft"));
        assert!(!app.tuning.validation.learned_confirmed());
        app.tuning.load(&app.paths).unwrap();
        assert!(app.learned_route_issue("COM43").is_none());
        if cfg!(windows) {
            let mismatch = app.learned_route_issue("COM42").unwrap();
            assert!(mismatch.contains("COM42") && mismatch.contains("COM43"));
        }
        app.profile.set("wake_route_port","COM42");
        assert!(app.learned_route_issue("COM42").unwrap().contains("unsaved"));
        app.tuning.start_capture(0,Instant::now());
        app.tuning.setup.cancel();
        let start=Instant::now();
        app.tuning.start_capture(0,start);
        for i in 0..30 {
            app.tuning.setup.sample(start+crate::calibration::PREPARE+Duration::from_millis(200*i),crate::calibration::Energy([30;18]));
        }
        app.tuning.setup.finish_continuous(start+Duration::from_secs(10));
        app.navigate(Page::Settings);
        save_settings(&app.paths, Some(ProfileEdit { draft: &saved, expected: Some(&changed) }),&app.prefs,|_,_|Ok(()),|_|Ok(())).unwrap();
        app.profile_source=Some(saved.clone());
        app.navigate(Page::Tune);
        ui.draw(&mut app,vec![]);
        assert_eq!(app.tuning.setup.count(0),30);
        assert!(app.learned_route_issue("COM42").unwrap().contains("Settings changed"));
        assert!(!app.tuning.validation.learned_confirmed());
    }

    #[test]
    fn r5_holdout_summary() {
        for (width,height) in [(1060.,760.),(813.,641.),(480.,450.)] {
            for passed in [true,false] {
                let tmp = tempfile::tempdir().unwrap();
                let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
                let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(width,height), time: 0. };
                let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
                app.input_demo = false;
                app.page = Page::Tune;
                app.tuning.load(&app.paths).unwrap();
                let (model,mut score,draft) = crate::posture_holdout::tests::learned_profile_fixture();
                if !passed {score.returned.matching_ms=0;score.return_delay_ms=None;}
                app.prefs.port="COM42".into();
                app.wizard.fixture_verified_source("COM42","esp32s3","0.2.0-alpha.13");
                let source=app.wizard.source("COM42");
                app.tuning.draft=Some(draft.clone());
                app.tuning.validation=crate::validation::Validation::fixture_learned_review(model,score,draft.clone(),source.clone(),false);
                let title=if passed {"Learned holdout passed"} else {"Learned holdout did not pass"};
                ui.draw(&mut app,vec![]);
                assert!(ui.visible(&mut app,title),"{width}");
                assert!(ui.visible(&mut app,"Preview stopped after verification"));
                assert!(!ui.visible(&mut app,"Saved · Unknown"));
                assert!(!app.tuning.validation.can_confirm_learned(&draft,&source));
                ui.scroll(&mut app,-900.);
                assert!(ui.visible(&mut app,title));
                app.tuning.draft.as_mut().unwrap().hysteresis+=1;
                assert!(!ui.visible(&mut app,title));
                assert!(!app.tuning.validation.accepted);
            }
        }
    }

    #[test]
    fn r5_display_count() {
        for width in [480.,813.,1060.] {
            let tmp = tempfile::tempdir().unwrap();
            let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
            let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(width,4200.), time: 0. };
            let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
            app.page=Page::Settings;
            ui.click(&mut app,"List displays");
            let items=ui.draw(&mut app,vec![]);
            let y=|label:&str| items.iter().find(|(s,_)|s==label).unwrap_or_else(||panic!("missing {label}")).1.y;
            assert!((y("1 display found")-y("List displays")).abs()<10.);
            app.display_choices.push(("Office".into(),"office".into()));
            assert!(ui.visible(&mut app,"2 displays found"));
            app.displays_checked=false;
            assert!(!ui.visible(&mut app,"2 displays found"));
        }
    }

    #[test]
    fn r4c_discard_row_layout() {
        for (width,height) in [(1060.,760.),(813.,641.),(480.,450.)] {
            for locked in [false,true] {
                let tmp = tempfile::tempdir().unwrap();
                let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
                let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(width,height), time: 0. };
                let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
                app.input_demo = false;
                app.page = Page::Tune;
                app.tuning.load(&app.paths).unwrap();
                let start = Instant::now();
                app.tuning.start_capture(0,start);
                for i in 0..30 {
                    app.tuning.setup.sample(start+crate::calibration::PREPARE+Duration::from_millis(200*i),crate::calibration::Energy([30;18]));
                }
                app.tuning.setup.finish_continuous(start+Duration::from_secs(10));
                assert_eq!(app.tuning.setup.count(0),30);
                app.tuning.setup.candidate_in_draft = locked;
                let mut found = false;
                for _ in 0..220 {
                    ui.scroll(&mut app, if width < 760. { -15. } else { -90. });
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO,ui.size)),
                        time: Some(ui.time+0.01), ..Default::default()
                    };
                    let out = ui.ctx.run(input, |ctx| app.draw_workspace(ctx, Instant::now(), false, Observation::default()));
                    let bounds = |label: &str| out.shapes.iter().find_map(|shape| {
                        let egui::Shape::Text(t) = &shape.shape else {return None;};
                        let rect = t.visual_bounding_rect();
                        (t.galley.text()==label && shape.clip_rect.contains_rect(rect)).then_some(rect)
                    });
                    if let (Some(reset),Some(warning),Some(cancel)) = (
                        bounds("Reset draft to defaults"),
                        bounds("Cancel draft discards all posture samples and verification results."),
                        bounds("Cancel draft")) {
                        println!("{width}x{height} locked={locked} reset={reset:?} warning={warning:?} cancel={cancel:?}");
                        assert!(reset.bottom()<warning.top() && warning.bottom()<cancel.top());
                        assert!((warning.left()-cancel.left()).abs()<14.);
                        found = true;
                        break;
                    }
                }
                assert!(found, "discard section not fully visible at {width}x{height}");
                assert!(!app.tuning.validation.accepted);
                ui.click(&mut app,"Cancel draft");
                assert_eq!(app.tuning.setup.count(0),0);
                assert!(!app.tuning.validation.accepted);
                assert!(!app.paths.profile.exists());
            }
        }
    }

    #[test]
    fn closure2_chart_and_capture() {
        for h in [641., 610.] {
            let tmp = tempfile::tempdir().unwrap();
            let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
            let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(813.,h), time: 0. };
            let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
            app.input_demo = false;
            app.page = Page::Tune;
            app.prefs.port = "COM42".into();
            app.sim_preview = Some(Instant::now());
            app.tuning.fixture_view = true;
            let mut draft = Draft::load(DEFAULT_PROFILE);
            draft.motion = [20;9]; draft.still = [0;9]; draft.absence = 1000;
            app.tuning.baseline = Some(draft.clone());
            app.tuning.draft = Some(draft.clone());
            ui.draw(&mut app, vec![]);
            let start = |labels: &[(String,egui::Pos2)]| labels.iter().find(|(s,_)| s=="Start capture").expect("capture visible").1;
            let target = start(&ui.draw(&mut app, vec![]));
            let now = Instant::now();
            for (ms, energy) in [(0,40),(100,0),(400,0)] {
                let frame = crate::telemetry::Frame { presence:Presence::Unknown, gate:None, display_ok:true,
                    motion:[energy;9], still:[0;9] };
                app.tuning.frame = Some(frame);
                let stamp = now - Duration::from_millis(400-ms);
                app.tuning.comparison.saved.update(&draft, Some((stamp,frame)), stamp);
                app.tuning.comparison.draft.update(&draft, Some((stamp,frame)), stamp);
                let labels = ui.draw(&mut app,vec![]);
                assert_eq!(target, start(&labels));
                if ms != 0 { assert!(labels.iter().any(|(s,_)|s.contains("Absence delay ·"))); }
                for i in 0..9 { assert!(labels.iter().any(|(s,p)|s==&i.to_string() && p.y < target.y),"axis {i} missing at {h} ms {ms}"); }
                println!("813x{h} ms {ms} capture {target:?} axis {:?}",labels.iter().find(|(s,_)|s=="8").unwrap().1);
            }
        }
    }

    #[test]
    fn closure2_verdict_before_review() {
        for passed in [false,true] {
            let tmp = tempfile::tempdir().unwrap();
            let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
            let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(813.,3300.), time: 0. };
            let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
            app.page = Page::Tune;
            app.input_demo = false;
            app.tuning.load(&app.paths).unwrap();
            app.tuning.setup.candidate_in_draft = true;
            ui.click(&mut app, "Advanced timing and gate thresholds");
            ui.size.y = 641.;
            ui.scroll(&mut app, -2200.);
            app.tuning.validation.queue_test_review(passed);
            let labels = ui.draw(&mut app,vec![]);
            let verdict = if passed { "Verification passed" } else { "Verification did not pass" };
            let point = labels.iter().find(|(s,_)|s.starts_with(verdict)).unwrap_or_else(||panic!("missing {verdict}"));
            println!("{verdict} {:?}",point.1);
            assert!(ui.visible(&mut app, verdict));
            assert_eq!(ui.visible(&mut app,"Away did not pass."), !passed);
            assert!(!labels.iter().any(|(s,_)|s.contains("I reviewed the fresh evidence")));
            assert_eq!(app.tuning.validation.review.as_ref().unwrap().draft[2].matching,3500);
            assert!(!app.tuning.validation.accepted);
            let mut offered = false;
            for _ in 0..12 {
                ui.scroll(&mut app,-105.);
                if ui.visible(&mut app,"I reviewed the fresh evidence") { offered = true; break; }
            }
            assert_eq!(offered,passed);
            assert!(!app.tuning.validation.accepted);
            assert!(!app.tuning.validation.approves(app.tuning.draft.as_ref().unwrap(), &app.wizard.source(&app.prefs.port)));
        }
    }

    #[test]
    fn closure_missing_target_guidance_and_singular() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
        let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(980., 2500.), time: 0. };
        let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
        app.page = Page::Settings;
        app.input_demo = false;
        app.prefs.groups = "Dual.groups".into();
        app.group_ids = vec!["A".into(), "B".into()];
        app.display_choices = vec![("Studio 39".into(), "A".into())];
        app.display_names.insert("b".into(), "Office 27".into());
        app.displays_checked = true;
        app.profile.set("away_action", "system_screensaver");
        assert_eq!(ui.visible(&mut app, "Missing display · Office 27"), cfg!(windows));
        let reason = app.selection_problem(app.selected_ids()).unwrap();
        assert!(reason.contains("Office 27") && reason.contains("Clear group") && reason.contains("Studio 39"));
        app.group_ids.pop();
        assert!(ui.visible(&mut app, "Display group · 1 target"));
        assert!(!ui.visible(&mut app, "1 targets"));
        assert!(app.all_displays_selected());
    }

    #[test]
    fn closure_save_feedback_follows_its_page() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
        let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(860., 640.), time: 0. };
        let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
        app.page = Page::Settings;
        app.notice = "Profile saved on this computer.".into();
        app.navigate(Page::Tune);
        assert!(app.notice.is_empty());
        app.notice = "Radar settings saved.".into();
        app.tuning.baseline = Some(Draft::load(DEFAULT_PROFILE));
        app.tuning.draft = app.tuning.baseline.clone();
        app.profile_source = Some(app.profile.0.clone());
        app.saved_prefs = app.prefs.clone();
        assert!(!app.settings_changed());
        assert!(ui.visible(&mut app, "Radar settings saved."));
        let mut changed = Draft::load(DEFAULT_PROFILE);
        changed.absence += 100;
        app.tuning.draft = Some(changed);
        assert!(!ui.visible(&mut app, "Radar settings saved."));
        assert!(app.notice.is_empty());
        app.notice = "Radar settings saved.".into();
        app.navigate(Page::Live);
        assert!(app.notice.is_empty());
        app.notice = "Could not save profile.".into();
        app.navigate(Page::Settings);
        assert_eq!(app.notice, "Could not save profile.");
    }

    #[test]
    fn incomplete_saver_and_outdated_feedback() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
        let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(1060., 3800.), time: 0. };
        let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
        app.page = Page::Settings;
        app.input_demo = false;
        app.profile.set("away_action", "system_screensaver");
        app.display_choices = vec![("Studio".into(), "A".into()), ("Office".into(), "B".into())];
        app.displays_checked = true;
        app.prefs.overlay = "A".into();
        app.notice = "Radar settings saved.".into();
        assert_eq!(ui.visible(&mut app, "OS idle · select all active displays"), cfg!(windows));
        assert!(app.notice.is_empty());
        if !cfg!(windows) {
            assert!(!ui.visible(&mut app, "Use all detected displays"));
            assert!(!ui.visible(&mut app, "System Screensaver configured"));
            assert_eq!(app.prefs.overlay, "A");
            return;
        }
        ui.click(&mut app, "Use all detected displays");
        assert!(app.prefs.overlay.is_empty());
        let bytes = std::fs::read_to_string(&app.prefs.groups).unwrap();
        assert_eq!(bytes, "display \"A\" \"-\" \"-\"\ndisplay \"B\" \"-\" \"-\"\n");
        ui.ctx.data_mut(|data| data.insert_temp(egui::Id::new("system_screensaver_status"),
            String::from("Screen saving enabled: yes\nConfigured saver path: yes")));
        assert!(ui.visible(&mut app, "System Screensaver configured"));
    }
    #[test]
    fn workspace_restart_and_unsaved_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
        let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(1060., 3000.), time: 0. };
        let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
        app.restore();
        app.ports = vec!["COM42".into()];
        app.prefs.port = "COM42".into();
        assert!(ui.visible(&mut app, "Selected radar port · COM42"));
        assert!(ui.visible(&mut app, "Unchecked this session"));
        app.wizard.simulated = false;
        app.wizard.fixture_verified_source("COM42", "esp32s3", "0.2.0-alpha.13");
        assert!(ui.visible(&mut app, "Last setup check passed this session"));
        app.wizard.simulated = true;
        app.prefs.overlay = "simulation".into();
        app.saved_prefs = app.prefs.clone();
        app.page = Page::Settings;
        assert!(ui.visible(&mut app, "Display selection retained"));
        assert!(ui.visible(&mut app, "1000–3600000"));
        assert!(!app.settings_changed());
        app.displays_checked = true;
        assert!(ui.visible(&mut app, "missing from last scan"));
        ui.click(&mut app, "List displays");
        assert!(ui.visible(&mut app, "Desk display · simulated"));
        assert_eq!(app.prefs.overlay, "simulation");
        app.notice = "Profile saved on this computer.".into();
        app.profile.set("absence_ms", 2000);
        app.autosave.schedule(Instant::now(), true, false);
        assert!(ui.visible(&mut app, "Saving…"));
        assert!(app.notice.is_empty());
    }

    #[test]
    fn workspace_saver_selection_requires_status_and_preserves_legacy_fields() {
        for migrated in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let paths = Paths::new(temp.path().join("absent"), temp.path().join("profile"), true);
            let legacy = "animation=crt\nkeep_awake_display=true\n";
            if migrated {
                std::fs::create_dir_all(&paths.root).unwrap();
                std::fs::write(&paths.profile, legacy).unwrap();
            }
            let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(1060., 1000.), time: 0. };
            let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
            let initial = if migrated { "os_idle" } else { "sleep" };
            assert_eq!(app.profile.value("away_action"), initial);
            ui.click(&mut app, "Settings");
            ui.click(&mut app, "System Screensaver");
            assert_eq!(app.profile.value("away_action"), initial);
            let id = egui::Id::new("system_screensaver_status");
            ui.ctx.data_mut(|data| data.insert_temp(id,
                String::from("Screen saving enabled: yes\nConfigured saver path: no")));
            ui.click(&mut app, "System Screensaver");
            assert_eq!(app.profile.value("away_action"), initial);
            ui.ctx.data_mut(|data| data.insert_temp(id,
                String::from("Screen saving enabled: yes\nConfigured saver path: yes")));
            ui.click(&mut app, "System Screensaver");
            if cfg!(windows) {
                assert_eq!(app.profile.value("away_action"), "system_screensaver");
            } else {
                assert_eq!(app.profile.value("away_action"), initial);
                // A saved Windows profile can be opened on an unsupported host.
                app.profile.set("away_action", "system_screensaver");
            }
            assert!(ui.visible(&mut app, "use ordinary Windows input"));
            ui.click(&mut app, "OS idle");
            assert_eq!(app.profile.value("away_action"), "os_idle");
            if migrated {
                assert_eq!(app.profile.value("animation"), "crt");
                assert_eq!(app.profile.value("keep_awake_display"), "true");
                assert_eq!(std::fs::read_to_string(&app.paths.profile).unwrap(), legacy);
            } else {
                assert!(!app.paths.profile.exists());
            }
        }
    }

    #[test]
    fn workspace_confirmed_recovery_dispatches_once() {
        for board in [crate::firmware::Board::S3, crate::firmware::Board::C3] {
            let temp = tempfile::tempdir().unwrap();
            let paths = Paths::new(temp.path().join("absent"), temp.path().join("empty"), true);
            let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(1060., 1100.), time: 0. };
            let mut app = Desktop::new(&ui.ctx, paths, PathBuf::new(), true, false);
            ui.click(&mut app, "Devices");
            ui.click(&mut app, "Set up & validate radar");
            app.wizard.mock_rom(board);
            ui.click(&mut app, "Identify and check board");
            app.wizard.advance();
            ui.click(&mut app, "Advanced firmware recovery");
            ui.click(&mut app, "Reflash current firmware");
            assert!(!app.wizard.busy());
            app.wizard.assert_recoveries(0);
            ui.click(&mut app, "I confirm a same-version recovery write to this board. The radar is disconnected and USB is secure.");
            app.wizard.assert_recovery_armed();
            ui.click(&mut app, "Reflash current firmware");
            assert!(app.wizard.busy());
            app.wizard.assert_recoveries(1);
            // Replay the pointer at the old button while pending and after completion.
            let pos = ui.ctx.pointer_latest_pos().unwrap();
            for pending in [true, false] {
                if !pending { app.wizard.advance(); }
                for pressed in [true, false] {
                    ui.draw(&mut app, vec![egui::Event::PointerButton {
                        pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
                    }]);
                }
                assert_eq!(app.wizard.busy(), pending);
                assert!(!ui.visible(&mut app, "Reflash current firmware"));
                app.wizard.assert_recoveries(1);
            }
            assert!(ui.visible(&mut app, "passed flash readback"));
            assert!(!app.paths.root.exists());
        }
    }

    #[test]
    #[ignore = "requires PRESSENSE_TEST_AGENT pointing to the matching native executable"]
    fn workspace_save_reloads_exact_policy_or_preserves_rejected_profile() {
        let agent = PathBuf::from(std::env::var_os("PRESSENSE_TEST_AGENT").unwrap());
        for migrated in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let paths = Paths::new(agent.clone(), temp.path().join("profile"), true);
            let legacy = "# local note=preserve\npreset_schema=1\nanimation=crt\nkeep_awake_display=true\nabsence_ms=42000\n";
            if migrated {
                std::fs::create_dir_all(&paths.root).unwrap();
                std::fs::write(&paths.profile, legacy).unwrap();
            }
            let mut expected = if migrated { legacy.to_string() } else { DEFAULT_PROFILE.to_string() };
            for mode in ["system_screensaver", "os_idle"] {
                let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(1060., 1000.), time: 0. };
                let mut app = Desktop::new(&ui.ctx, paths.clone(), PathBuf::new(), true, false);
                assert_eq!(app.profile.0, expected);
                ui.click(&mut app, "Settings");
                if mode == "system_screensaver" {
                    if cfg!(windows) {
                        ui.ctx.data_mut(|data| data.insert_temp(egui::Id::new("system_screensaver_status"),
                            String::from("Screen saving enabled: yes\nConfigured saver path: yes")));
                        ui.click(&mut app, "System Screensaver");
                    } else {
                        // Only exercise persistence here. Selection is Windows-only.
                        app.profile.set("away_action", mode);
                    }
                    assert!(ui.visible(&mut app, "use ordinary Windows input"));
                    if migrated {
                        expected.push_str("away_action=system_screensaver\n");
                    } else {
                        expected = expected.replace("away_action=sleep", "away_action=system_screensaver");
                    }
                } else {
                    ui.click(&mut app, "OS idle");
                    expected = expected.replace("away_action=system_screensaver", "away_action=os_idle");
                }
                app.save(&ui.ctx);
                assert!(app.notice.contains("Saved in temporary simulation"), "{}", app.notice);
                drop(app);
                assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), expected);
                let fresh = Desktop::new(&Default::default(), paths.clone(), PathBuf::new(), true, false);
                assert_eq!(fresh.profile.0, expected);
                assert_eq!(fresh.profile.value("away_action"), mode);
            }

            // Unknown active settings are rejected by native validate. Never silently strip them.
            expected.push_str("future_policy=unknown\n");
            std::fs::write(&paths.profile, &expected).unwrap();
            let prefs = std::fs::read(&paths.prefs).unwrap();
            let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(1060., 1000.), time: 0. };
            let mut app = Desktop::new(&ui.ctx, paths.clone(), PathBuf::new(), true, false);
            ui.click(&mut app, "Settings");
            ui.click(&mut app, "Sleep & wake");
            assert_eq!(app.profile.value("away_action"), "sleep");
            app.save(&ui.ctx);
            assert!(app.notice.contains("Native agent exited"), "{}", app.notice);
            drop(app);
            let fresh = Desktop::new(&Default::default(), paths.clone(), PathBuf::new(), true, false);
            assert_eq!(fresh.profile.0, expected);
            assert_eq!(std::fs::read(&paths.prefs).unwrap(), prefs);
        }
    }

    #[test]
    fn notification_theme_preserves_legacy_preferences() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(tmp.path().join("absent"), tmp.path().join("profile"), true);
        std::fs::create_dir_all(&paths.root).unwrap();
        std::fs::write(&paths.prefs, b"{}").unwrap();
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths.clone(), PathBuf::new(), false, false);
        assert!(app.match_theme && !paths.root.join("notification-theme").exists());
        click_control(&ctx,"Match PresSense theme", |ui,ctx| app.notification_theme(ui,ctx));
        assert!(!app.match_theme);
        let reopened = Desktop::new(&ctx, paths.clone(), PathBuf::new(), false, false);
        assert!(!reopened.match_theme);
        assert_eq!(std::fs::read(&paths.prefs).unwrap(),b"{}");
        assert!(!paths.profile.exists() && !app.alert_draft.enabled());
    }

    #[cfg(windows)]
    #[test]
    fn quit_waits_for_real_recorder_exit_and_cancels_pending_handoff() {
        use std::os::windows::io::AsRawHandle;
        extern "system" { fn WaitForSingleObject(handle: *mut std::ffi::c_void, ms: u32) -> u32; }
        let exe = std::env::current_exe().unwrap();
        if std::env::var_os("PRESSENSE_TEST_QUIT_OWNER").is_none() {
            let output = std::process::Command::new(&exe)
                .env("PRESSENSE_TEST_QUIT_OWNER", "1")
                .args(["--exact", "app::profile_tests::quit_waits_for_real_recorder_exit_and_cancels_pending_handoff"])
                .output().unwrap();
            let log = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success() && log.contains("1 passed"), "{log}");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(exe.clone(), tmp.path().to_owned(), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new_inner(&ctx, paths, PathBuf::new(), false, false, true);
        app.closing = true;
        let source = crate::validation::Source { port: "fixture".into(), verified: None };
        app.tuning.validation.start(&exe, source, crate::tuning_model::Draft::load("")).unwrap();
        assert!(app.tuning.validation.pending());
        assert!(!app.wait_for_transport_close(&ctx));
        assert!(!app.tuning.validation.active());
        let child = app.tuning.validation.slow_test_capture();
        assert_eq!(unsafe { WaitForSingleObject(child.as_raw_handle(), 0) }, 258);
        assert!(app.wait_for_transport_close(&ctx));
        assert!(native::retiring());
        let limit = Instant::now() + Duration::from_secs(4);
        while app.wait_for_transport_close(&ctx) {
            assert!(app.closing && Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(unsafe { WaitForSingleObject(child.as_raw_handle(), 0) }, 0);
        assert!(native::serial_ready().is_ok());
    }

    // A blocked display read occupies the process-wide queue. Give each
    // contention test its own real owner so parallel tests cannot fill it.
    #[cfg(windows)]
    fn in_isolated_owner(name: &str) -> bool {
        if std::env::var("PRESSENSE_TEST_ISOLATED_QUEUE").as_deref() == Ok(name) {
            return true;
        }
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .env("PRESSENSE_TEST_ISOLATED_QUEUE", name)
            .arg("--exact").arg(format!("app::profile_tests::{name}"))
            .output().unwrap();
        let log = String::from_utf8_lossy(&result.stdout);
        assert!(result.status.success() && log.contains("1 passed"), "{log} {}", String::from_utf8_lossy(&result.stderr));
        false
    }

    #[cfg(windows)]
    #[test]
    fn oled_wedged_child_does_not_block_start_autosave_or_quit_intent(){
        if !in_isolated_owner("oled_wedged_child_does_not_block_start_autosave_or_quit_intent") { return; }
        use std::sync::{Arc,atomic::{AtomicBool,Ordering}};
        let tmp=tempfile::tempdir().unwrap();
        let paths=Paths::new("unused".into(),tmp.path().to_owned(),true);
        let mut ui=Workspace{ctx:Default::default(),size:egui::vec2(780.,1100.),time:0.};
        let mut app=Desktop::new_inner(&ui.ctx,paths.clone(),PathBuf::new(),false,false,true);
        let (tx,rx)=std::sync::mpsc::channel();
        let (done,finished)=std::sync::mpsc::channel();
        let stopped=Arc::new(AtomicBool::new(false));
        let flag=stopped.clone();
        crate::owner::enqueue(move||{
            let mut cmd=std::process::Command::new(std::env::current_exe().unwrap());
            cmd.env("PRESSENSE_TEST_CONTROL_DELAY","1").args(["--exact","owner::read_deadline_and_cancel_stop_a_pending_child"]);
            tx.send(()).unwrap();
            let result=crate::owner::run_bounded(&mut cmd,Instant::now()+Duration::from_secs(4),&flag);
            done.send(result.unwrap_err()).unwrap();
        }).unwrap();
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let (retire_tx, retire_rx) = std::sync::mpsc::channel::<()>();
        let (reaped, finished_reaping) = std::sync::mpsc::channel();
        native::retire_then(move || { let _ = retire_rx.recv_timeout(Duration::from_secs(3)); },
            move || { let _ = reaped.send(()); });
        assert!(native::retiring());
        assert!(Live::start(&paths, &app.prefs, Duration::from_secs(1), "Preview", &ui.ctx)
            .err().unwrap().contains("still stopping"));
        assert!(!ui.draw(&mut app,vec![]).is_empty());
        drop(retire_tx);
        finished_reaping.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!native::retiring());
        app.prefs.port="fixture".into();
        app.saved_prefs = app.prefs.clone();
        app.prefs.paused = true;
        app.saved_prefs.paused = true;
        app.toggle_presence(&ui.ctx);
        assert!(app.prefs.paused && app.saved_prefs.paused);
        assert!(app.display_start.is_some() && app.live.is_none());
        app.monitor_drain=Some(display_scan::Drain::finished(app.radar_port().into()));
        app.autosave.settings=true;
        app.poll_monitor_drain(&ui.ctx);
        assert!(app.monitor_drain.is_some());
        app.autosave.settings=false;
        app.prefs.port="changed".into();
        app.poll_checked_start(&ui.ctx);
        assert!(app.display_start.is_none() && app.live.is_none());
        app.poll_monitor_drain(&ui.ctx);
        assert!(app.monitor_drain.is_none() && app.prefs.paused);
        for page in [Page::Settings,Page::Live,Page::Devices]{
            app.page=page;
            assert!(!ui.draw(&mut app,vec![]).is_empty());
        }
        assert!(finished.try_recv().is_err());
        stopped.store(true,Ordering::Release);
        assert_eq!(finished.recv_timeout(Duration::from_secs(2)).unwrap(),"timeout");
        let (release_tx,wait)=std::sync::mpsc::channel::<()>();
        let (busy,blocked)=std::sync::mpsc::channel();
        let limit=Instant::now()+Duration::from_secs(2);
        let flush=Arc::new(std::sync::Mutex::new(Some((busy,wait))));
        loop{
            let token=flush.clone();
            if crate::owner::enqueue(move||{
                let (ready,release)=token.lock().unwrap().take().unwrap();
                ready.send(()).unwrap();
                let _=release.recv_timeout(Duration::from_secs(3));
            }).is_ok(){break}
            assert!(Instant::now()<limit);
            std::thread::yield_now();
        }
        blocked.recv_timeout(Duration::from_secs(2)).unwrap();
        app.profile.set("absence_ms",3210);
        app.autosave.settings=true;
        app.closing=true;
        assert!(!app.can_close_after_edits(&ui.ctx));
        assert!(app.display_save.is_some() && !paths.profile.exists());
        app.profile.set("absence_ms",3211);
        app.poll_display_save(&ui.ctx);
        assert!(app.display_save.is_none() && app.autosave.settings);
        assert_eq!(app.display_close,display_scan::AfterSave::Quit);
        app.page=Page::Settings;
        assert!(!ui.draw(&mut app,vec![]).is_empty());
        assert!(!paths.profile.exists());
        drop(release_tx);
    }

    #[cfg(windows)]
    #[test]
    fn oled_failed_scan_is_not_a_disconnected_screen() {
        if !in_isolated_owner("oled_failed_scan_is_not_a_disconnected_screen") { return; }
        let temp=tempfile::tempdir().unwrap();
        let paths=Paths::new("unused".into(),temp.path().to_owned(),true);
        let mut ui=Workspace{ctx:Default::default(),size:egui::vec2(900.,2400.),time:0.};
        let mut app=Desktop::new(&ui.ctx,paths.clone(),PathBuf::new(),true,false);
        app.page=Page::Settings;
        let a=("Studio  SDR".to_owned(),"A".to_owned());
        let b=("Office  SDR".to_owned(),"B".to_owned());
        app.oled.settings.screens=vec![crate::oled::Screen::new(a.1.clone()),crate::oled::Screen::new(b.1.clone())];
        app.oled.settings.screens[1].seconds=17;
        let saved=app.oled.settings.clone();
        let file=paths.root.join("oled.json");
        let original=serde_json::to_vec(&saved).unwrap();
        std::fs::write(&file,&original).unwrap();

        for (result,count,offline) in [
            (Ok(vec![a.clone(),b.clone()]),2,false),
            (Err("Display discovery denied.".to_owned()),0,false),
            (Ok(vec![a.clone(),b]),2,false),
            (Ok(vec![a]),1,true),
        ] {
            let checked=result.is_ok();
            app.invalidate_display_view();
            app.queue_scan(&ui.ctx,true,Duration::from_secs(3),move |_,_,_,_| {
                result.map(|screens|(screens,None))
            });
            assert!(app.display_scan.is_some(), "{}", app.notice);
            let deadline=Instant::now()+Duration::from_secs(4);
            while app.display_scan.is_some() && Instant::now()<deadline {
                app.poll_displays();
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(app.display_scan.is_none());
            assert_eq!(app.displays_checked,checked);
            assert_eq!(app.display_retry_required,!checked);
            let labels=ui.draw(&mut app,vec![]);
            let has=|fragment:&str|labels.iter().any(|(text,_)|text.contains(fragment));
            assert!(has("Studio") && has("Office"));
            assert_eq!(has("Screen list out of date"),!checked);
            assert_eq!(has("Disconnected or inactive"),offline);
            for control in ["Dim","Blackout","Also lower monitor brightness to minimum (DDC/CI)"] {
                assert_eq!(labels.iter().filter(|(text,_)|text==control).count(),count,"{control}");
            }
            if !checked {
                assert!(!app.all_displays_selected());
                assert!(app.select_all_displays().is_err());
            }
            assert_eq!(app.oled.settings,saved);
            assert_eq!(std::fs::read(&file).unwrap(),original);
        }
        assert_eq!(app.display_choices.len(),1);
        assert_eq!(app.display_choices[0].1,"A");
    }

    #[cfg(windows)]
    #[test]
    fn oled_navigation_keeps_verified_rows_until_focus_or_topology_changes() {
        if !in_isolated_owner("oled_navigation_keeps_verified_rows_until_focus_or_topology_changes") { return; }
        let tmp=tempfile::tempdir().unwrap();
        let paths=Paths::new("unused".into(),tmp.path().to_owned(),true);
        let ctx=egui::Context::default();
        let mut app=Desktop::new(&ctx,paths,PathBuf::new(),true,false);
        app.input_demo=false;
        app.page=Page::Settings;
        app.display_view=Some(Page::Settings);
        app.install_displays(vec![("Desk  SDR".into(),"desk".into())]);
        for page in [Page::Live,Page::Devices,Page::Tune,Page::Settings] {
            app.page=page;
            app.refresh_display_view(true,&ctx);
            assert!(app.displays_checked,"navigation invalidated a checked screen");
            assert_eq!(app.display_choices[0].1,"desk");
            assert!(app.display_scan.is_none());
        }
        app.refresh_display_view(false,&ctx);
        assert!(!app.displays_checked);
        assert!(app.display_refresh_due(true));
        assert!(!app.display_refresh_due(true));
        app.install_displays(vec![("Desk  SDR".into(),"desk".into())]);
        assert!(app.displays_checked);

        // A WM_DISPLAYCHANGE must discard an old reply, even if already queued.
        app.queue_scan(&ctx,false,Duration::from_secs(2),|_,_,_,_|{
            Ok((vec![("Desk  SDR".into(),"desk".into())],None))
        });
        assert!(app.display_scan.is_some(), "{}", app.notice);
        app.invalidate_display_view();
        app.poll_displays();
        assert!(app.display_scan.is_none() && !app.displays_checked);
        assert!(app.display_refresh_due(true));
        app.install_displays(vec![("Office  SDR".into(),"office".into())]);
        assert!(!app.display_choices.iter().any(|(_,id)| id=="desk"));
        app.invalidate_display_view();
        app.display_retry_required=true;
        assert!(!app.display_refresh_due(true));
        app.display_retry_required=false;
        app.invalidate_display_view();
        app.display_names.clear();
        app.oled.settings.screens.push(crate::oled::Screen::new("desk".into()));
        assert!(app.display_refresh_due(true),"a saved OLED-only profile needs an initial check");
        app.input_demo=true;
    }

    #[cfg(windows)]
    #[test]
    fn oled_slow_display_read_never_blocks_frames_or_retries_in_background() {
        if !in_isolated_owner("oled_slow_display_read_never_blocks_frames_or_retries_in_background") { return; }
        let tmp=tempfile::tempdir().unwrap();
        let paths=Paths::new("unused".into(),tmp.path().to_owned(),true);
        let mut ui=Workspace{ctx:Default::default(),size:egui::vec2(780.,1100.),time:0.};
        let mut app=Desktop::new(&ui.ctx,paths,PathBuf::new(),true,false);
        let (tx,rx)=std::sync::mpsc::channel();
        let (release,wait)=std::sync::mpsc::channel();
        app.queue_scan(&ui.ctx,true,Duration::from_secs(2),move |_,_,_,_|{
            let _held=crate::owner::DISPLAY_READ.lock().unwrap();
            tx.send(()).unwrap();
            let _=wait.recv_timeout(Duration::from_secs(8));
            Ok((vec![("stale".into(),"stale".into())],None))
        });
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let mut probe=std::process::Command::new("nonexistent-test-agent");
        probe.arg("monitors");
        assert_eq!(crate::owner::run_bounded(&mut probe,Instant::now()+Duration::from_secs(1),&Default::default()).unwrap_err(),"display busy");
        for page in [Page::Live,Page::Settings,Page::Devices,Page::Settings] {
            app.page=page;
            app.poll_displays();
            assert!(!ui.draw(&mut app,vec![]).is_empty());
        }
        assert!(ui.visible(&mut app,"Checking screens"));
        ui.click(&mut app,"App rules");
        assert!(ui.visible(&mut app,"Choose running app"));
        ui.click(&mut app,"App rules");
        assert!(app.display_scan.is_some());
        app.display_scan.as_mut().unwrap().expire_for_test();
        app.poll_displays();
        assert!(app.display_retry_required && !app.displays_checked);
        assert!(app.notice.contains("timed out"));
        release.send(()).unwrap();
        app.queue_scan(&ui.ctx,true,Duration::from_secs(3),|_,_,_,_|{
            Ok((vec![("fresh".into(),"fresh".into())],None))
        });
        let until=Instant::now()+Duration::from_secs(3);
        while app.display_scan.is_some() && Instant::now()<until {
            app.poll_displays();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!app.display_retry_required && app.displays_checked, "{}", app.notice);
        assert_eq!(app.display_choices[0].1,"fresh");
    }

    #[cfg(windows)]
    #[test]
    fn media_shortcut_never_blocks_navigation_or_saves_a_settings_draft() {
        if !in_isolated_owner("media_shortcut_never_blocks_navigation_or_saves_a_settings_draft") { return; }
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new("unused".into(), temp.path().to_owned(), true);
        let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(780., 1100.), time: 0. };
        let mut app = Desktop::new_inner(&ui.ctx, paths.clone(), PathBuf::new(), false, false, true);
        let (signal, started) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        crate::owner::enqueue(move || {
            signal.send(()).unwrap();
            let _ = wait.recv_timeout(Duration::from_secs(5));
        }).unwrap();
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        app.toggle_feature(shortcuts::MEDIA, &ui.ctx);
        assert!(app.display_save.is_some(), "{}", app.notice);
        app.page = Page::Settings;
        assert!(!ui.draw(&mut app, vec![]).is_empty());
        assert!(app.display_save.is_some());
        app.toggle_feature(shortcuts::MEDIA, &ui.ctx);
        assert!(app.notice.contains("already"));
        app.profile.set("absence_ms", 4321);
        app.autosave.settings = true;
        app.flush_edits(&ui.ctx);
        assert!(app.display_save.is_none());
        assert!(app.autosave.error.contains("Another check"), "{}", app.notice);
        assert_eq!(app.profile.value("absence_ms"), "4321");
        assert_eq!(app.profile.value("pause_media_on_idle"), "false");
        assert!(!paths.profile.exists());
        drop(release);
    }

    #[cfg(windows)]
    #[test]
    fn media_controls_preserve_the_secondary_choice_when_disabled() {
        use crate::profile_fields::{MEDIA_ENABLED, MEDIA_TOGGLE};
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new("unused".into(), temp.path().to_owned(), true);
        let mut ui = Workspace { ctx: Default::default(), size: egui::vec2(620., 2400.), time: 0. };
        let mut app = Desktop::new(&ui.ctx, paths.clone(), PathBuf::new(), true, false);
        app.page = Page::Settings;
        assert!(ui.visible(&mut app, "Protect by default"));
        assert!(!ui.visible(&mut app, "Toggle playback instead"));
        ui.click(&mut app, "Pause media when away");
        ui.click(&mut app, "Toggle playback instead");
        assert!(ui.visible(&mut app, "can start paused media"));
        ui.click(&mut app, "Pause media when away");
        assert_eq!(app.profile.value(MEDIA_ENABLED), "false");
        assert_eq!(app.profile.value(MEDIA_TOGGLE), "true");
        assert!(!ui.visible(&mut app, "Toggle playback instead"));
        assert!(ui.visible(&mut app, "Turning this back on"));
        assert!(app.live.is_none() && !paths.profile.exists());
    }

    #[cfg(windows)]
    #[test]
    fn oled_setup_from_scratch_saves_only_screen_preferences() {
        let temp=tempfile::tempdir().unwrap();
        let paths=Paths::new("unused".into(),temp.path().to_owned(),true);
        let mut ui=Workspace{ctx:Default::default(),size:egui::vec2(600.,800.),time:0.};
        let mut app=Desktop::new(&ui.ctx,paths.clone(),PathBuf::new(),true,false);
        app.page=Page::Settings;
        assert!(ui.visible(&mut app,"Protect by default"));
        ui.click(&mut app,"Find screens");
        ui.click(&mut app,"Add Desk display · simulated");
        ui.click(&mut app,"Protect by default");
        assert!(app.oled.settings.enabled && app.oled.settings.screens.len()==1);
        ui.click(&mut app,"Force off");
        assert!(!app.oled.settings.armed() && app.oled.settings.enabled);
        ui.click(&mut app,"Force on");
        assert!(app.oled.settings.armed());
        ui.click(&mut app,"Follow app rules");
        assert!(app.oled.settings.enabled && app.oled.settings.mode==crate::oled::Mode::Follow);
        let file=paths.root.join("oled.json");
        let stored=std::fs::read(&file).unwrap();
        let id=app.oled.settings.screens[0].id.clone();
        ui.size=egui::vec2(650.,1600.);
        for (label,brightness) in [
            ("Display 1  SDR",true),
            ("Display 1  Advanced color (blackout only)",false),
            ("Display 1  Advanced color (needs extended layout)",false),
            ("Display 1  advanced color or unknown",false),
            ("Display 1  SDR",true),
        ] {
            app.install_displays(vec![(label.into(),id.clone())]);
            let labels=ui.draw(&mut app,vec![]);
            for control in ["Dim","Also lower monitor brightness to minimum (DDC/CI)"] {
                assert_eq!(labels.iter().any(|(text,_)| text==control),brightness,"{label} {control}");
            }
            assert_eq!(std::fs::read(&file).unwrap(),stored);
        }
        assert!(!paths.prefs.exists() && !paths.profile.exists());
    }

    #[test]
    fn autosave_coalesces_and_flushes_only_edited_preferences() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("absent"), temp.path().join("profile"), true);
        std::fs::create_dir_all(&paths.root).unwrap();
        let legacy = b"{\"tray\":false,\"start_monitoring\":true}";
        std::fs::write(&paths.prefs, legacy).unwrap();
        let profile = b"# retained\nabsence_ms=42000\n";
        std::fs::write(&paths.profile, profile).unwrap();
        let ctx = egui::Context::default();
        let now = Instant::now();
        let mut app = Desktop::new(&ctx, paths.clone(), PathBuf::new(), false, false);
        app.page = Page::Settings;
        let draw = |app: &mut Desktop, time: Instant, events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1050., 5500.))),
                events, ..Default::default()
            };
            ctx.run(input, |ctx| app.draw_edits(ctx, time, true, Observation::default()))
        };
        draw(&mut app, now, vec![]);
        let output = draw(&mut app, now, vec![]);
        let button = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == "Display changes" => Some(t.pos + egui::vec2(5.,5.)),
            _ => None
        }).unwrap();
        assert!(app.autosave.due.is_none());
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), legacy);
        for pressed in [true, false] {
            draw(&mut app, now, vec![egui::Event::PointerMoved(button), egui::Event::PointerButton {
                pos:button, button:egui::PointerButton::Primary, pressed, modifiers:Default::default(),
            }]);
        }
        assert!(app.alert_draft.enabled() && app.autosave.settings);
        app.autosave.schedule(now + Duration::from_millis(200), true, false);
        app.tick_edits(&ctx, now + Duration::from_millis(400));
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), legacy);
        app.tick_edits(&ctx, now + Duration::from_millis(550));
        assert!(app.autosave.error.is_empty() && !app.settings_changed(), "{}", app.notice);
        let saved = local_preferences(&paths.prefs).unwrap();
        assert!(saved.start_at_login && saved.notifications == app.alert_draft && saved.shortcuts.is_empty());
        let mut reopened = Desktop::new(&ctx, paths.clone(), PathBuf::new(), false, false);
        assert!(reopened.alert_draft == saved.notifications);
        reopened.prefs.start_at_login = false;
        reopened.autosave.schedule(now, true, false);
        reopened.flush_edits(&ctx);
        assert!(!local_preferences(&paths.prefs).unwrap().start_at_login);
        assert_eq!(std::fs::read(&paths.profile).unwrap(), profile);
        assert!(app.live.is_none() && app.alert_preview.is_none() && app.registered_keys.is_none());
        app.alert_draft = Default::default();
        app.autosave.schedule(now, true, false);
        app.flush_edits(&ctx);
        assert!(app.autosave.error.contains("changed elsewhere"));
        app.closing = true;
        assert!(!app.can_close_after_edits(&ctx));
        assert!(!app.closing && app.notice.contains("could not be saved"));
        app.alert_draft = saved.notifications;
        app.autosave.schedule(now, true, false);
        assert!(app.can_close_after_edits(&ctx));
        assert!(app.notice.is_empty());
        assert!(local_preferences(&paths.prefs).unwrap().notifications.enabled());
    }

    #[test]
    fn first_run_page_matrix() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("no-agent"), temp.path().join("empty"), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), false, false);
        for width in [480., 740., 1100.] {
            for page in Page::ALL {
                app.navigate(page);
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 4200.))),
                    ..Default::default()
                };
                let output = ctx.run(input, |ctx| {
                    app.navigation(ctx, width < 760.);
                    egui::CentralPanel::default().show(ctx, |ui| match page {
                        Page::Live => app.overview(ui, ctx, true, Observation::default()),
                        Page::Settings => app.settings(ui, ctx),
                        Page::Devices => app.devices(ui, ctx),
                        Page::Monitors => app.monitors(ui, ctx),
                        Page::Tune => app.tune(ui, ctx),
                        Page::Effects => app.effects(ui, ctx),
                    });
                });
                assert!(!output.shapes.is_empty());
                let count = |label: &str| output.shapes.iter().filter(|item| matches!(
                    &item.shape, egui::Shape::Text(text) if text.galley.text() == label
                )).count();
                match page {
                    Page::Devices => {
                        assert_eq!(count("Set up & validate radar"), 1);
                        assert_eq!(count("Check signed feed"), 0);
                    }
                    Page::Settings => {
                        assert_eq!(count("Fine-tune detection"), 1);
                        assert_eq!(count("Notify me about"), 1);
                        if platform::live_supported() {
                            assert_eq!(count("Check when I step away"), 1);
                            assert_eq!(count("Check when I return"), 1);
                        }
                        assert_eq!(count("Show as"), 0);
                    }
                    Page::Monitors => {
                        assert_eq!(count("Monitor inputs"), 1);
                        assert_eq!(count("Read configured refresh"), 0);
                    }
                    _ => {}
                }
            }
        }
        assert!(app.input_task.is_none() && app.camera_task.is_none() && app.live.is_none());
        assert!(app.sharing.is_none() && app.registered_keys.is_none() && !app.paths.root.exists());
    }

    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    fn isolated_input_and_camera_controls_keep_legacy_targets() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("no-agent"), temp.path().join("empty"), true);
        let ctx = egui::Context::default();
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), false, false);
        let path = r"\\?\DISPLAY#FIXTURE";
        let destination = if cfg!(windows) { "0F" } else { "Office DisplayPort" };
        let legacy = serde_json::json!({
            "label":"Desk", "monitor":if cfg!(windows) { path } else { "" },
            "destination":destination, "shortcut":"Ctrl+Alt+F8"
        });
        app.input_targets[0] = serde_json::from_value(legacy.clone()).unwrap();
        inputs::validate_targets(&app.input_targets).unwrap();
        app.input_draft = app.input_targets.clone();
        app.discovery.monitors = inputs::monitors(r"Office  \\.\DISPLAY1  SDR  \\?\DISPLAY#FIXTURE");
        app.discovery.scanned = path.into();
        app.discovery.choices = if cfg!(windows) {
            inputs::choices("Advertised VCP 0x60 values: 0f 11 12 1b", true)
        } else {
            inputs::choices("Office DisplayPort\nOffice USB-C", false)
        };
        app.cameras.push(("fixture".into(), "Desk camera".into()));
        for width in [700., 980.] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 1600.))),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.input_settings(ui, ctx);
                    app.camera_settings(ui, ctx);
                    assert!(ui.min_rect().width() <= width);
                });
            });
            assert!(!output.shapes.is_empty());
        }
        assert_eq!(serde_json::to_value(&app.input_draft[0]).unwrap(), legacy);
        assert!(app.input_task.is_none() && app.camera_task.is_none() && app.live.is_none());
        assert!(!app.paths.root.exists());
    }



    #[test]
    fn settings_compares_after_validation_before_registration() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new("unused".into(), dir.path().into(), true);
        std::fs::write(&paths.profile, "hysteresis=7\n").unwrap();
        std::fs::write(&paths.prefs, "{}").unwrap();
        let err = save_settings(&paths, Some(ProfileEdit { draft: "hysteresis=7\nopacity=41\n", expected: Some("hysteresis=7\n") }),
            &Preferences::default(), |_, _| {
                let _competing = native::profile_writer(&paths)?;
                native::save_file(&paths.profile, b"hysteresis=9\n")
            }, |_| panic!("conflict must precede registration")).unwrap_err();
        assert!(err.contains("Reopen PresSense"));
        assert_eq!(local_profile(&paths.profile).unwrap(), "hysteresis=9\n");
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), b"{}");
        // A snapshot taken while absent must not overwrite a newly created file either.
        assert!(save_settings(&paths, Some(ProfileEdit { draft: "new", expected: None }), &Preferences::default(),
            |_, _| Ok(()), |_| panic!("no registration")).is_err());
    }

    #[test]
    #[ignore = "requires PRESSENSE_TEST_AGENT pointing to the matching native executable"]
    #[cfg(unix)]
    fn feature_reload_keeps_the_launched_display_route() {
        let dir = tempfile::tempdir().unwrap();
        let agent = std::env::var_os("PRESSENSE_TEST_AGENT").unwrap();
        let paths = Paths::new(agent.into(), dir.path().into(), true);
        let log = dir.path().join("control.log");
        let ctx = egui::Context::default();
        let mut initial = Profile(DEFAULT_PROFILE.into());
        initial.set("camera_device", "0".repeat(64));
        initial.set("wake_route_port", "COM7");
        initial.set("linux_experimental_dpms", true);
        native::save_profile(&paths, &initial.0).unwrap();
        let mut app = Desktop::new(&ctx, paths, PathBuf::new(), false, false);
        for (port, overlay, groups, expected) in [
            ("COM7", "", "", "OS idle · select all displays"),
            ("COM7", "desk", "", "Sleep & wake configured"),
            ("COM7", "", "displays.groups", "Sleep & wake configured"),
            ("COM8", "desk", "", "OS idle · verify USB wake route"),
        ] {
            app.prefs = Preferences { port: port.into(), overlay: overlay.into(), groups: groups.into(), ..Default::default() };
            let policy = initial.display_policy(&app.prefs, cfg!(windows));
            assert_eq!(policy, expected);
            app.live = Some(Live::control_fixture(&app.prefs, policy, &log));
            app.prefs = Preferences { port: "COM7".into(), overlay: "other".into(), ..Default::default() };
            if overlay == "desk" && port == "COM7" { app.prefs.overlay.clear(); }
            if !groups.is_empty() { app.prefs.port = "COM8".into(); }
            let draft = initial.display_policy(&app.prefs, cfg!(windows));
            assert_ne!(draft, policy);
            app.persist_feature("camera_master").unwrap();
            assert_eq!(app.live.as_ref().unwrap().display_policy, expected);
            assert!(!app.persist_feature("away_action").unwrap());
            assert_eq!(app.live.as_ref().unwrap().display_policy, "OS idle");
            assert!(app.persist_feature("away_action").unwrap());
            assert_eq!(app.live.as_ref().unwrap().display_policy, expected);
            assert_eq!(app.doctor_display(), ("Display · agent configuration", expected));
            let route = app.live.as_ref().unwrap().launch_route();
            assert_eq!((route.port.as_str(), route.overlay.as_str(), route.groups.as_str()), (port, overlay, groups));
            drop(app.live.take());
            assert_eq!(app.doctor_display(), ("Display · editor draft", draft));
            assert_eq!(std::fs::read(&log).unwrap(), b"C\nC\nC\n");
        }
    }

    #[test]
    #[ignore = "requires PRESSENSE_TEST_AGENT pointing to the matching native executable"]
    fn delayed_feature_and_settings_after_tuning_apply() {
        let dir = tempfile::tempdir().unwrap();
        let agent = std::env::var_os("PRESSENSE_TEST_AGENT").unwrap();
        let paths = Paths::new(agent.into(), dir.path().into(), true);
        let ctx = egui::Context::default();
        let mut initial = Profile(DEFAULT_PROFILE.into());
        initial.set("camera_device", "0".repeat(64));
        initial.set("opacity", 53);
        native::save_profile(&paths, &initial.0).unwrap();
        let editor = || Desktop::new(&ctx, paths.clone(), PathBuf::new(), false, false);
        let mut stale = editor();
        let mut clean = editor();
        stale.profile.set("opacity", 39);
        let mut tuning = Tuning::default();
        tuning.load(&paths).unwrap();
        tuning.draft.as_mut().unwrap().hysteresis = 9;
        let committed = tuning.apply(&paths, &crate::validation::Source::default()).unwrap();
        assert!(committed.contains("hysteresis=9"));
        let busy = native::profile_writer(&paths).unwrap();
        assert!(stale.persist_feature("camera_master").unwrap_err().contains("busy"));
        drop(busy);
        assert_eq!(local_profile(&paths.profile).unwrap(), committed);
        assert!(stale.persist_feature("camera_master").unwrap());
        let saved = Profile(local_profile(&paths.profile).unwrap());
        assert_eq!(saved.number("hysteresis"), 9);
        assert_eq!(saved.number("opacity"), 53);
        assert_eq!(saved.value("camera_master"), "true");
        assert_eq!(stale.profile.number("opacity"), 39);
        stale.save(&ctx);
        #[cfg(windows)]
        {
            let deadline=Instant::now()+Duration::from_secs(5);
            while stale.display_save.is_some() && Instant::now()<deadline {
                stale.poll_display_save(&ctx);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(stale.display_save.is_none());
        }
        assert!(stale.notice.contains("Reopen PresSense"), "{}", stale.notice);
        assert_eq!(local_profile(&paths.profile).unwrap(), saved.0);
        // Second delayed toggle must use the committed true value, not its stale false.
        assert!(!clean.persist_feature("camera_master").unwrap());
        assert_eq!(clean.profile.number("hysteresis"), 9);
        let reopened = editor();
        assert_eq!(reopened.profile.number("hysteresis"), 9);
        assert_eq!(reopened.profile.value("camera_master"), "false");
        assert_eq!(reopened.profile.number("opacity"), 53);
        assert!(!paths.prefs.exists());
        assert!(native::save_profile(&paths, DEFAULT_PROFILE).is_err());
    }
    #[test]
    fn invalid_autosave_preserves_active_and_saved_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new("unused".into(), dir.path().into(), true);
        let ctx = egui::Context::default();
        let legacy: &[u8] = if platform::SUPPORTED {
            br#"{"tray":false,"start_monitoring":true}"#
        } else {
            br#"{"tray":false,"start_monitoring":true,"shortcuts":{"pause":"Ctrl+Alt+K"}}"#
        };
        std::fs::write(&paths.prefs, legacy).unwrap();
        let mut app = Desktop::new(&ctx, paths.clone(), PathBuf::new(), false, false);
        app.input_demo = true;
        let previous = app.saved_prefs.clone();
        let active = app.active_keys.clone();
        if platform::SUPPORTED {
            app.shortcut_draft.insert("pause".into(), "not a shortcut".into());
        } else {
            // No shortcut editor here. Reject an oversized preference with inherited bindings intact.
            app.prefs.port = "x".repeat(4097);
        }
        app.autosave.settings = true;
        app.flush_edits(&ctx);
        let reason = if platform::SUPPORTED { "Pause / resume" } else { "profile size limit" };
        assert!(app.autosave.error.contains(reason), "{}", app.autosave.error);
        assert!(app.saved_prefs == previous);
        assert_eq!(app.active_keys, active);
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), legacy);
        assert!(!paths.profile.exists());
    }

    #[test]
    fn preferences_only_rollback_never_opens_or_rewrites_the_radar_profile() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new("unused".into(), dir.path().into(), true);
        std::fs::create_dir(&paths.profile).unwrap(); // even reading this as a profile fails
        std::fs::create_dir(&paths.prefs).unwrap();
        let mut calls = Vec::new();
        let err = save_settings(&paths, None, &Preferences::default(),
            |_, _| panic!("no profile validation"), |undo| {
                assert!(native::profile_writer(&paths).is_err());
                calls.push(undo);
                Ok(())
            }).unwrap_err();
        assert!(err.contains("not saved"));
        assert_eq!(calls, [false, true]);
        assert!(paths.profile.is_dir());
        assert!(native::profile_writer(&paths).is_ok());
    }

    #[test]
    fn rejected_settings_keep_shortcuts_and_profile() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new("unused".into(), dir.path().into(), true);
        let prefs = Preferences { groups: "invalid.groups".into(), ..Default::default() };
        std::fs::write(&paths.profile, "old").unwrap();
        let mut calls = vec![];
        let error = save_settings(&paths, Some(ProfileEdit { draft: "new", expected: Some("old") }), &prefs,
            |_, groups| { assert_eq!(groups, "invalid.groups"); Err("bad groups".into()) },
            |undo| { calls.push(undo); Ok(()) }).unwrap_err();
        assert_eq!(error, "bad groups");
        assert!(calls.is_empty());
        let prefs = Preferences::default();
        assert!(save_settings(&paths, Some(ProfileEdit { draft: "new", expected: Some("old") }), &prefs, |_, _| Ok(()),
            |_| Err("already registered".into())).is_err());
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), "old");
        // A directory at the preference path forces a real second-file save failure.
        std::fs::create_dir(&paths.prefs).unwrap();
        assert!(save_settings(&paths, Some(ProfileEdit { draft: "new", expected: Some("old") }), &prefs, |_, _| Ok(()),
            |undo| { calls.push(undo); Ok(()) }).is_err());
        assert_eq!(calls, [false, true]);
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), "old");

        std::fs::remove_file(&paths.profile).unwrap();
        calls.clear();
        assert!(save_settings(&paths, Some(ProfileEdit { draft: "new", expected: None }), &prefs,
            |_, _| Ok(()), |undo| { calls.push(undo); Ok(()) }).is_err());
        assert_eq!(calls, [false, true]);
        assert!(!paths.profile.exists());
    }

    #[test]
    fn screensaver_capabilities_keep_custom_serialized_key() {
        for capability in [SaverCapability::Unavailable, SaverCapability::StartAndWakeOnly] {
            assert!(!capability.automatic());
            assert_eq!(capability.fallback("software_shade"), "software_shade");
            assert_ne!(capability.fallback("system_screensaver"), "system_screensaver");
        }
        assert!(SaverCapability::StartAndOwnedStop.automatic());
        assert_eq!(SaverCapability::StartAndOwnedStop.fallback("system_screensaver"), "system_screensaver");
    }

    #[test]
    fn old_profiles_use_os_idle_and_keep_their_settings() {
        let mut old =
            Profile("animation=crt\nauto_lock_ms=16000\nkeep_awake_display=true\n".into());
        assert_eq!(old.value("away_action"), "os_idle");
        old.set("away_action", "sleep");
        assert_eq!(old.value("animation"), "crt");
        assert_eq!(old.number("auto_lock_ms"), 16000);
        assert_eq!(old.value("keep_awake_display"), "true");
    }

    #[test]
    fn overview_policy_row_distinguishes_configuration_from_observation() {
        let mut profile = Profile(DEFAULT_PROFILE.into());
        profile.set("wake_route_port", "COM7");
        profile.set("linux_experimental_dpms", true);
        let prefs = Preferences { port: "COM7".into(), overlay: "desk".into(), ..Default::default() };
        for (mode, windows, selected, expected) in [
            ("system_screensaver", true, true, "System Screensaver configured"),
            ("system_screensaver", false, true, "OS idle · saver requires Windows"),
            ("system_screensaver", true, false, "OS idle · select all displays for saver"),
            ("sleep", true, true, "Sleep & wake configured"),
            ("software_shade", true, true, "Custom configured"),
            ("os_idle", true, true, "OS idle"),
        ] {
            profile.set("away_action", mode);
            let empty = Preferences::default();
            let label = profile.display_policy(if selected { &prefs } else { &empty }, windows);
            for width in [420., 960.] {
                let ctx = egui::Context::default();
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 500.))),
                    ..Default::default()
                };
                let output = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        overview_metrics(ui, "Local bridge", "Gate 2", Some(label), false, true);
                    });
                });
                let text: Vec<_> = output.shapes.iter().filter_map(|s| match &s.shape {
                    egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                    _ => None,
                }).collect();
                assert!(text.iter().any(|s| s.contains("Display policy")));
                assert!(text.iter().any(|s| s.ends_with(expected)), "{text:?}");
                assert!(text.iter().any(|s| s.contains("Display action unavailable")));
            }
        }
    }

    #[test]
    fn new_power_policy_requires_a_matching_explicit_route_and_display() {
        let mut profile = Profile(DEFAULT_PROFILE.into());
        let mut prefs = Preferences {
            port: "COM7".into(),
            ..Preferences::default()
        };
        assert_eq!(profile.value("away_action"), "sleep");
        assert_eq!(profile.value("animation"), "instant");
        profile.set("wake_route_port", "COM7");
        profile.set("linux_experimental_dpms", true);
        assert!(!profile.screen_sleep(&prefs));
        prefs.overlay = "selected".into();
        assert!(profile.screen_sleep(&prefs));
        prefs.port = "COM8".into();
        assert!(!profile.screen_sleep(&prefs));
    }
}

#[cfg(test)]
#[test]
fn appearance_round_trips_and_keeps_legacy_dark_default() {
    for appearance in Appearance::ALL {
        assert_eq!(Appearance::from_bytes(appearance.bytes()), appearance);
    }
    assert_eq!(Appearance::from_bytes(b"unknown"), Appearance::Dark);
    assert_eq!(Appearance::System.resolve(Some(egui::Theme::Light)), Appearance::Light);
    let ctx = egui::Context::default();
    for mode in [Appearance::Light, Appearance::Dark, Appearance::Oled] {
        banner_style(&ctx, mode, true, false);
        let banner = crate::alerts::Banner::current(&ctx);
        assert_eq!(banner.bg, mode.palette().back);
        assert_eq!(banner.accent, mode.palette().mint);
        banner_style(&ctx, mode, false, false);
        assert!(crate::alerts::Banner::current(&ctx) == Default::default());
    }
    theme(&ctx, Appearance::Oled);
    let visuals = &ctx.style().visuals;
    assert_eq!(visuals.panel_fill, Color32::BLACK);
    assert_eq!(visuals.window_fill, Appearance::Oled.palette().panel);
    assert_eq!(visuals.extreme_bg_color, Color32::BLACK);
}
