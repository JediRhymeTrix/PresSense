//! Settings cards produce bounded typed changes. They do not save profiles,
//! call native helpers, or authorize actions.
use super::{card, muted};
use eframe::egui;
use std::ops::RangeInclusive;

pub(crate) fn counted_label(title: &str, configured: usize) -> String {
    format!("{title} ({configured})")
}

// egui normally derives the disclosure ID from its text. Keep the original
// title as the ID and wrap the full accessible caption on narrow screens.
pub(crate) fn counted_header(ui: &egui::Ui, title: &'static str, configured: usize) -> egui::CollapsingHeader {
    let width = ui.available_width() - ui.spacing().indent - ui.spacing().button_padding.x;
    let label = egui::WidgetText::from(counted_label(title, configured))
        .into_galley(ui, Some(egui::TextWrapMode::Wrap), width.max(1.), egui::TextStyle::Button);
    egui::CollapsingHeader::new(label).id_salt(title)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PresenceTiming {
    pub absence: u64,
    pub stale: u64,
    pub return_ms: u64,
    pub hysteresis: u64,
    pub motion: [u8; 9],
    pub still: [u8; 9],
    pub learned: bool,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TimingPatch {
    pub absence: Option<u64>,
    pub stale: Option<u64>,
    pub return_ms: Option<u64>,
    pub hysteresis: Option<u64>,
    pub motion: Option<[u8; 9]>,
    pub still: Option<[u8; 9]>,
}

const ABSENCE: RangeInclusive<u64> = 1000..=3_600_000;
const STALE: RangeInclusive<u64> = 200..=10_000;
const HYSTERESIS: RangeInclusive<u64> = 0..=30;

fn max_return(stale: u64) -> u64 { stale.saturating_sub(1).min(2000) }

impl TimingPatch {
    pub fn valid_for(self, draft: PresenceTiming) -> bool {
        !draft.learned &&
            self.absence.is_none_or(|value| ABSENCE.contains(&value)) &&
            self.stale.is_none_or(|value| STALE.contains(&value)) &&
            (self.return_ms.is_none() && self.stale.is_none() ||
                self.return_ms.unwrap_or(draft.return_ms) <= max_return(self.stale.unwrap_or(draft.stale))) &&
            self.hysteresis.is_none_or(|value| HYSTERESIS.contains(&value)) &&
            [self.motion, self.still].into_iter().flatten().flatten().all(|value| value <= 100)
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl PresenceTiming {
    pub fn with_patch(mut self, patch: TimingPatch) -> Self {
        if let Some(value) = patch.absence { self.absence = value; }
        if let Some(value) = patch.stale { self.stale = value; }
        if let Some(value) = patch.return_ms { self.return_ms = value; }
        if let Some(value) = patch.hysteresis { self.hysteresis = value; }
        if let Some(value) = patch.motion { self.motion = value; }
        if let Some(value) = patch.still { self.still = value; }
        self
    }

    pub fn diff(self, base: Self) -> TimingPatch {
        TimingPatch {
            absence: (self.absence != base.absence).then_some(self.absence),
            stale: (self.stale != base.stale).then_some(self.stale),
            return_ms: (self.return_ms != base.return_ms).then_some(self.return_ms),
            hysteresis: (self.hysteresis != base.hysteresis).then_some(self.hysteresis),
            motion: (self.motion != base.motion).then_some(self.motion),
            still: (self.still != base.still).then_some(self.still),
        }
    }
}

fn slider(ui: &mut egui::Ui, value: u64, label: &str, range: RangeInclusive<u64>) -> Option<u64> {
    let mut next = value.clamp(*range.start(), *range.end());
    ui.add(egui::Slider::new(&mut next, range).text(label)).changed().then_some(next)
}

fn gate_value(ui: &mut egui::Ui, bank: &str, gate: usize, value: &mut u8) {
    let response = ui.add(egui::DragValue::new(value).range(0..=100));
    let name = format!("{bank} gate {gate}");
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_label(name.as_str()));
    response.on_hover_text(name);
}

pub(crate) fn presence_timing(ui: &mut egui::Ui, draft: PresenceTiming) -> TimingPatch {
    let mut patch = TimingPatch::default();
    card(ui, |ui| {
        ui.strong("Presence timing");
        muted(ui, "How long should PresSense wait before reporting you away?");
        muted(ui, "Absence delay range: 1000-3600000 ms. Values outside this range use the nearest limit.");
        if draft.learned {
            muted(ui, "A learned model is saved. Remove it in Tune to change presence timing or thresholds. You can still save other settings.");
        }
        ui.add_enabled_ui(!draft.learned, |ui| {
            patch.absence = slider(ui, draft.absence, "Absence delay (ms)", ABSENCE);
            ui.collapsing("Fine-tune detection", |ui| {
                muted(ui, "Report timeout stops using old readings. Return debounce confirms you're back before changing state.");
                patch.stale = slider(ui, draft.stale, "Report timeout (ms)", STALE);
                patch.return_ms = slider(ui, draft.return_ms, "Return debounce (ms)",
                    0..=max_return(patch.stale.unwrap_or(draft.stale)));
                if let Some(stale) = patch.stale {
                    let maximum = max_return(stale);
                    if patch.return_ms.is_none() && draft.return_ms > maximum {
                        patch.return_ms = Some(maximum);
                    }
                }
                patch.hysteresis = slider(ui, draft.hysteresis, "Hold sensitivity", HYSTERESIS);
            });
            egui::CollapsingHeader::new("Radar thresholds").show(ui, |ui| {
                muted(ui, "Set independent motion and still thresholds. Zero disables a gate.");
                let (mut motion, mut still) = (draft.motion, draft.still);
                egui::Grid::new("radar-thresholds").num_columns(3).show(ui, |ui| {
                    ui.strong("Gate");
                    ui.strong("Motion");
                    ui.strong("Still");
                    ui.end_row();
                    for gate in 0..motion.len() {
                        ui.label(gate.to_string());
                        gate_value(ui, "Motion", gate, &mut motion[gate]);
                        gate_value(ui, "Still", gate, &mut still[gate]);
                        ui.end_row();
                    }
                });
                if ui.is_enabled() {
                    patch.motion = (motion != draft.motion).then_some(motion);
                    patch.still = (still != draft.still).then_some(still);
                }
            });
        });
    });
    patch
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MediaSettings {
    pub available: bool,
    pub enabled: bool,
    pub toggle: bool,
    pub system_idle: bool,
    #[serde(default)]
    pub resume_available: bool,
    #[serde(default)]
    pub resume: bool,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MediaPatch {
    pub enabled: Option<bool>,
    pub toggle: Option<bool>,
    #[serde(default)]
    pub resume: Option<bool>,
}

impl MediaPatch {
    pub fn valid_for(self, current: MediaSettings) -> bool {
        // Disable is safe even if session availability changed during editing.
        (!self.enabled.unwrap_or(false) || current.available) &&
            (self.toggle.is_none() || current.available && self.enabled.unwrap_or(current.enabled)) &&
            (!self.resume.unwrap_or(false) || current.available && current.resume_available &&
                self.enabled.unwrap_or(current.enabled) && !self.toggle.unwrap_or(current.toggle))
    }
}

pub(crate) fn away_media(ui: &mut egui::Ui, draft: MediaSettings, label: &str) -> MediaPatch {
    let mut patch = MediaPatch::default();
    let (mut enabled, mut toggle) = (draft.enabled, draft.toggle);
    if ui.add_enabled(draft.available, egui::Checkbox::new(&mut enabled, label)).changed() {
        patch.enabled = Some(enabled);
    }
    if !draft.available {
        muted(ui, "Media control requires Windows or local KDE Plasma Wayland. Your saved choices are kept.");
        return patch;
    }
    #[cfg(target_os = "linux")]
    muted(ui, "Requires a local KDE Plasma Wayland session. Playback stays unchanged if PresSense can't verify an active, unlocked session.");
    if !enabled && toggle {
        muted(ui, "Turning this back on will use Play/Pause, which can start paused media.");
    }
    if enabled {
        ui.indent("away_media", |ui| {
            if ui.checkbox(&mut toggle, "Toggle playback instead").changed() {
                patch.toggle = Some(toggle);
            }
            if toggle {
                muted(ui, "Play/Pause targets one player and can start paused media.");
            } else {
                muted(ui, "Pause active playback in supported apps.");
                if draft.resume_available {
                    let mut resume = draft.resume;
                    if ui.checkbox(&mut resume, "Resume media on return").changed() {
                        patch.resume = Some(resume);
                    }
                    muted(ui, "Resumes the same eligible player after an observed successful Pause. Skips if a playback change is detected or the session can't be verified.");
                }
            }
            if draft.system_idle {
                muted(ui, "The system still manages display idle. Media uses confirmed Away independently.");
            }
        });
    }
    patch
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DebugOverview {
    pub window_events: Vec<String>,
    pub rows: Vec<String>,
    pub trace_active: bool,
    pub transport: Option<String>,
}

impl DebugOverview {
    pub(crate) fn show(&self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Local diagnostics").show(ui, |ui| {
            muted(ui, "Read-only here. Trace and sharing tools are available in Classic Overview.");
            egui::CollapsingHeader::new("Tray and window events").show(ui, |ui| {
                for event in &self.window_events { ui.label(event); }
            });
            if self.trace_active { muted(ui, "An existing trace is running."); }
            if let Some(report) = &self.transport { ui.monospace(report); }
            for row in &self.rows { ui.monospace(row); }
        });
    }
}

pub(crate) fn overview_debug_choice(ui: &mut egui::Ui, mut enabled: bool, available: bool) -> Option<bool> {
    let choice = ui.add_enabled(available, egui::Checkbox::new(&mut enabled, "Show debugging tools on Overview"))
        .changed().then_some(enabled);
    muted(ui, "Shows controls only. It does not start a trace, diagnostics sharing, or Developer Events.");
    choice
}

pub(crate) fn notification_theme_choice(ui: &mut egui::Ui, mut matches: bool) -> Option<bool> {
    let choice = ui.checkbox(&mut matches, "Match PresSense theme").changed().then_some(matches);
    muted(ui, "Turn off for neutral colors. System alerts use your system theme.");
    choice
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct General {
    pub timing: PresenceTiming,
    pub media: MediaSettings,
    pub notification_matches_theme: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_overview_debug: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overview_debug_editable: bool,
    pub display_policy: Option<DisplayPolicy>,
    pub camera: super::camera_settings_view::Policy,
    pub power: PowerPolicy,
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    #[serde(default)]
    pub wake_route: crate::view_wake_route::SavedStatus,
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    #[serde(default)]
    pub wake_prepare: crate::view_wake_route::PrepareStatus,
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    #[serde(default)]
    pub sleep_policy: crate::view_wake_route::sleep_policy::Status,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NotificationView {
    pub rules: crate::alerts::Settings,
    pub context: crate::alerts::RuleContext,
    pub scope: crate::view_settings::Projection,
    pub preview_ready: bool,
    pub preview_running: bool,
    pub preview_reply: Option<crate::view_settings::Reply>,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl NotificationView {
    pub fn edit(self, ui: &mut egui::Ui, draft: &mut crate::alerts::Settings, enabled: bool) {
        if !self.preview_ready { ui.weak("Live preview needs an active notification worker in this Settings mode."); }
        ui.add_enabled_ui(enabled, |ui| draft.settings(ui, self.context));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShadePreview { pub blank: bool, pub opacity: u8 }

impl ShadePreview {
    fn tone(self) -> u8 {
        if self.blank { 0 } else { (255 - u16::from(self.opacity.min(95)) * 255 / 100) as u8 / 28 }
    }

    pub(crate) fn render(self, ui: &mut egui::Ui, open: &mut bool) {
        let was_open = *open;
        ui.horizontal_wrapped(|ui| {
            if !was_open && ui.button("Simulate software shade").clicked() { *open = true; }
            if was_open && ui.button("Dismiss simulation").clicked() { *open = false; }
        });
        if was_open && ui.input(|input| input.events.iter().any(|event|
            matches!(event, egui::Event::Key { pressed: true, .. }))) {
            *open = false;
        }
        if *open {
            super::draw_display_preview(ui, &[[self.tone(); 32]; 9]);
            muted(ui, "Local simulation only. Press a key to dismiss.");
        }
    }
}

#[cfg(test)]
#[test]
fn shade_preview_is_bounded_and_blanks_without_native_action() {
    assert_eq!(ShadePreview { blank: true, opacity: 10 }.tone(), 0);
    assert_eq!(ShadePreview { blank: false, opacity: 0 }.tone(), 9);
    assert_eq!(ShadePreview { blank: false, opacity: u8::MAX }.tone(),
        ShadePreview { blank: false, opacity: 95 }.tone());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DisplayPolicy { SleepWake, SystemIdle, SoftwareShade, SystemScreensaver }

impl DisplayPolicy {
    pub fn parse(key: &str) -> Option<Self> {
        match key {
            "sleep" => Some(Self::SleepWake), "os_idle" => Some(Self::SystemIdle),
            "software_shade" => Some(Self::SoftwareShade), "system_screensaver" => Some(Self::SystemScreensaver),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::SleepWake => "sleep", Self::SystemIdle => "os_idle",
            Self::SoftwareShade => "software_shade", Self::SystemScreensaver => "system_screensaver",
        }
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DisplaySummary {
    pub configured_outputs_checked: bool,
    pub known_outputs: u8,
    pub saver_supported: bool,
    pub saver_checked: Option<bool>,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl DisplaySummary {
    pub fn render(self, ui: &mut egui::Ui) {
        if self.configured_outputs_checked {
            ui.label(format!("Active displays at last check: {}", self.known_outputs));
        } else {
            ui.weak("Active displays haven’t been checked.");
        }
        let summary = match (self.saver_supported, self.saver_checked) {
            (false, _) => "System screensaver integration isn’t available here.",
            (true, None) => "Windows screensaver hasn’t been checked.",
            (true, Some(true)) => "A Windows screensaver was configured at the last check.",
            (true, Some(false)) => "A usable Windows screensaver wasn’t confirmed at the last check.",
        };
        ui.weak(summary);
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DisplayReading {
    pub outputs: Option<u8>,
    pub saver: Option<SaverReading>,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum SaverReading { NotConfigured, SecureResume, ManualDismissal, CompatibleProfile, Unconfirmed }

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl SaverReading {
    pub fn configured(self) -> bool { self != Self::NotConfigured }

    pub fn guidance(self) -> &'static str {
        match self {
            Self::NotConfigured => "Enable and choose a screensaver in Windows, then check again.",
            Self::SecureResume => "Windows requires sign-in to return. PresSense never signs in for you.",
            Self::ManualDismissal => "Use normal Windows input to dismiss this screensaver.",
            Self::CompatibleProfile => "Compatible profile. Automatic dismissal still requires a verified fullscreen nonsecure screensaver, an unlocked local session, and authorization for every active display.",
            Self::Unconfirmed => "Automatic dismissal could not be confirmed. Use normal Windows input to return.",
        }
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DisplayReadReply {
    pub request: u64,
    pub epoch: u64,
    pub reading: Option<DisplayReading>,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) fn remember_display_read(
    slot: &mut Option<(u64, DisplayReadReply)>,
    generation: u64,
    next: DisplayReadReply,
) {
    if slot.is_none_or(|(active, previous)| active != generation || previous.request <= next.request) {
        *slot = Some((generation, next));
    }
}

/// The legacy view renders its native screensaver capability control beside
/// these common choices. The private child can try only OS idle until
/// ready-to-apply topology proof and physical validation are available.
pub(crate) fn display_policy_choices(
    ui: &mut egui::Ui, current: &mut Option<DisplayPolicy>, sleep_label: impl Into<egui::WidgetText>,
    explicit_outputs: bool, system_idle: bool, include_saver: bool,
) {
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(explicit_outputs, |ui| {
            ui.selectable_value(current, Some(DisplayPolicy::SleepWake), sleep_label);
        });
        ui.add_enabled_ui(system_idle, |ui| {
            ui.selectable_value(current, Some(DisplayPolicy::SystemIdle), "OS idle");
        });
        ui.add_enabled_ui(explicit_outputs && cfg!(windows), |ui| {
            ui.selectable_value(current, Some(DisplayPolicy::SoftwareShade), "Custom");
        });
        if include_saver {
            ui.add_enabled_ui(false, |ui| {
                ui.selectable_value(current, Some(DisplayPolicy::SystemScreensaver), "System Screensaver");
            });
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum ProtectionActivity { NotRunning, Checking, Paused, DesktopWait, DisplayWait, AppWait, AppPause, Unavailable, CoverFailed, PartlyCovered, Fallback, Idle, Covering }

impl ProtectionActivity {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotRunning => "Enabled, not running",
            Self::Checking => "Checking screens",
            Self::Paused => "Paused",
            Self::DesktopWait => "Waiting for your desktop",
            Self::DisplayWait => "Waiting for another display action",
            Self::AppWait => "Waiting for an app rule",
            Self::AppPause => "Paused by an app rule",
            Self::Unavailable => "Enabled, some screens unavailable",
            Self::CoverFailed => "Could not cover the screen",
            Self::PartlyCovered => "Protecting some screens; others could not be covered",
            Self::Fallback => "Protecting with a software fallback on some screens",
            Self::Idle => "Waiting for screens to idle",
            Self::Covering => "Protecting idle screens",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HardwareOverview {
    pub input_targets: u8,
    pub input_shortcuts: u8,
    pub oled_enabled: bool,
    #[serde(default, skip_serializing_if = "playback_flag_off")]
    pub oled_playback_only: bool,
    #[serde(default, skip_serializing_if = "playback_flag_off")]
    pub oled_playback_unavailable: bool,
    pub oled_activity: ProtectionActivity,
    pub oled_restoring: bool,
    pub oled_pending: u8,
    pub oled_restore_error: bool,
    pub oled_screens: u8,
    pub oled_rules: u8,
}

fn playback_flag_off(value: &bool) -> bool { !*value }

impl HardwareOverview {
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub fn render(self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            ui.strong("Monitor inputs");
            if self.input_targets == 0 {
                muted(ui, "No monitor inputs are configured.");
            } else {
                ui.label(format!("{} saved targets · {} shortcuts", self.input_targets, self.input_shortcuts));
            }
            muted(ui, "Open standard Settings to configure input targets.");
        });
        card(ui, |ui| {
            ui.strong("OLED protection");
            ui.label(if self.oled_restoring { "Restoring screens" } else if self.oled_enabled { self.oled_activity.label() } else if self.oled_restore_error { "Off saved · check brightness restoration" } else if self.oled_pending != 0 { "Off saved · brightness restoration pending" } else { "Off" });
            ui.label(format!("{} selected screens · {} app rules", self.oled_screens, self.oled_rules));
            muted(ui, "Use standard Settings for per-screen brightness and wake rules.");
        });
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PowerPolicy {
    pub keep_display: bool,
    pub keep_system: bool,
    pub lock_grace: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PowerPatch {
    pub keep_display: Option<bool>,
    pub keep_system: Option<bool>,
    pub lock_grace: Option<u64>,
}

impl PowerPatch {
    pub fn valid(self) -> bool {
        self.lock_grace.is_none_or(|value| value == 0 || ABSENCE.contains(&value))
    }
}

pub(crate) fn power_policy(ui: &mut egui::Ui, settings: PowerPolicy, [display, system, lock]: [String; 3],
    wake_supported: bool, lock_supported: bool) -> PowerPatch
{
    let mut patch = PowerPatch::default();
    let mut keep_display = settings.keep_display;
    let mut keep_system = settings.keep_system;
    if ui.add_enabled(wake_supported, egui::Checkbox::new(&mut keep_display, display)).changed() {
        patch.keep_display = Some(keep_display);
    }
    if ui.add_enabled(wake_supported, egui::Checkbox::new(&mut keep_system, system)).changed() {
        patch.keep_system = Some(keep_system);
    }
    if cfg!(target_os = "linux") {
        muted(ui, "KDE’s display-idle inhibition also inhibits Plasma’s automatic suspend. The system setting alone inhibits Plasma’s idle-suspend policy. Manual OS sleep remains under desktop control.");
    }
    let mut locking = settings.lock_grace != 0;
    if ui.add_enabled(lock_supported, egui::Checkbox::new(&mut locking, lock)).changed() {
        patch.lock_grace = Some(if locking { 30_000 } else { 0 });
    }
    if locking && lock_supported {
        if let Some(new) = slider(ui, patch.lock_grace.unwrap_or(settings.lock_grace), "Lock grace period (ms)", ABSENCE) {
            patch.lock_grace = Some(new);
        }
    }
    if cfg!(target_os = "macos") {
        muted(ui, "Auto-lock uses macOS’s Lock Screen shortcut. Grant the native PresSense agent Accessibility access first. Touch ID, Apple Watch, and password sign-in are handled by macOS.");
    }
    patch
}

/// No paths, native commands, or auxiliary operations are expressible here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProfileEdit {
    Timing(TimingPatch),
    Media(MediaPatch),
    DisplayPolicy(DisplayPolicy),
    Camera(super::camera_settings_view::PolicyPatch),
    Power(PowerPatch),
}

impl ProfileEdit {
    pub fn valid_for(self, state: General) -> bool {
        match self {
            Self::Timing(patch) => patch.valid_for(state.timing),
            Self::Media(patch) => patch.valid_for(state.media),
            Self::DisplayPolicy(policy) => policy == DisplayPolicy::SystemIdle && state.display_policy != Some(policy),
            Self::Camera(patch) => patch.valid_for(state.camera),
            Self::Power(patch) => patch.valid(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    #[test]
    fn full_timing_draft_only_sends_fields_that_changed() {
        let current = PresenceTiming { absence: 8000, stale: 700, return_ms: 400, hysteresis: 4,
            motion: [1; 9], still: [2; 9], learned: false };
        assert!(!TimingPatch { stale: Some(300), ..Default::default() }.valid_for(current));
        let patch = TimingPatch { stale: Some(300), return_ms: Some(299),
            motion: Some([7; 9]), ..Default::default() };
        let draft = current.with_patch(patch).with_patch(TimingPatch { absence: Some(8000), ..Default::default() });
        assert_eq!(draft.diff(current), patch);
        assert!(patch.valid_for(current));
        assert!(!patch.valid_for(PresenceTiming { learned: true, ..current }));
        assert_eq!(draft.still, current.still);
    }

    #[test]
    fn private_display_action_can_only_remove_the_existing_explicit_policy() {
        let state = General { timing: PresenceTiming { absence: 1000, stale: 650, return_ms: 300,
            hysteresis: 4, motion: [0;9], still: [0;9], learned: false },
            media: MediaSettings { available: true, enabled: false, toggle: false, system_idle: false, resume_available: true, resume: false },
            notification_matches_theme: true, show_overview_debug: false, overview_debug_editable: false, display_policy: Some(DisplayPolicy::SleepWake),
            camera: super::super::camera_settings_view::Policy { os_idle: false, selected: false, enabled: false,
                away: false, returning: false, away_sensitivity: 50, return_sensitivity: 50 },
            power: PowerPolicy { keep_display: false, keep_system: false, lock_grace: 0 },
            #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
            wake_route: Default::default(),
            #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
            wake_prepare: Default::default(),
            #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
            sleep_policy: Default::default(),
        };
        assert!(ProfileEdit::DisplayPolicy(DisplayPolicy::SystemIdle).valid_for(state));
        assert!(!ProfileEdit::DisplayPolicy(DisplayPolicy::SoftwareShade).valid_for(state));
        assert!(!ProfileEdit::DisplayPolicy(DisplayPolicy::SystemScreensaver).valid_for(state));
        assert!(!ProfileEdit::DisplayPolicy(DisplayPolicy::SystemIdle).valid_for(General {
            display_policy: Some(DisplayPolicy::SystemIdle), ..state
        }));
    }

    #[test]
    fn private_power_patch_admits_only_off_or_bounded_lock_grace() {
        for (value, valid) in [(0, true), (999, false), (1000, true), (3_600_000, true), (3_600_001, false)] {
            assert_eq!(PowerPatch { lock_grace: Some(value), ..Default::default() }.valid(), valid);
        }
    }

    #[test]
    fn radar_thresholds_name_and_edit_each_gate_without_crossing_banks() {
        use egui::accesskit::{Action, ActionData, ActionRequest};
        let draft = PresenceTiming { absence: 8000, stale: 700, return_ms: 400, hysteresis: 4,
            motion: [100; 9], still: [0; 9], learned: false };
        for width in [275., 720.] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            ctx.memory_mut(|m| m.set_everything_is_visible(true));
            let draw = |events, learned| {
                let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO, egui::vec2(width, 1800.))), ..Default::default() };
                let mut edit = TimingPatch::default();
                let out = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        edit = presence_timing(ui, PresenceTiming { learned, ..draft });
                    });
                });
                (out.platform_output.accesskit_update.unwrap(), edit, out.shapes)
            };
            draw(vec![], false);
            let (tree, patch, shapes) = draw(vec![], false);
            assert_eq!(patch, TimingPatch::default());
            let control = |name: &str| {
                let mut matching = tree.nodes.iter().filter(|(_, n)| n.label() == Some(name));
                let (id, node) = matching.next().unwrap_or_else(|| panic!("missing {name}"));
                assert!(matching.next().is_none());
                let rect = node.bounds().unwrap();
                assert!(rect.x0 >= 0. && rect.x1 <= width as f64);
                (*id, rect)
            };
            for gate in 0..9 {
                let (_, motion) = control(&format!("Motion gate {gate}"));
                let (_, still) = control(&format!("Still gate {gate}"));
                assert!(motion.x1 <= still.x0 && motion.y0 == still.y0);
                assert!(shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
                    if t.galley.text() == gate.to_string() && (t.pos.x as f64) < motion.x0
                        && (t.pos.y as f64) >= motion.y0 - 1. && (t.pos.y as f64) < motion.y1)));
            }
            let edit = || vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::SetValue, target: control("Still gate 8").0,
                data: Some(ActionData::NumericValue(17.)) })];
            let mut still = draft.still;
            still[8] = 17;
            assert_eq!(draw(edit(), false).1, TimingPatch { still: Some(still), ..Default::default() });
            assert_eq!(draw(edit(), true).1, TimingPatch::default());
        }
    }

    #[test]
    fn timing_patches_bound_values_and_recheck_learned_source() {
        let current = PresenceTiming { absence: 1000, stale: 650, return_ms: 300, hysteresis: 4,
            motion: [0;9], still: [0;9], learned: false };
        assert!(TimingPatch { stale: Some(300), return_ms: Some(299), ..Default::default() }.valid_for(current));
        assert!(!TimingPatch { stale: Some(300), return_ms: Some(300), ..Default::default() }.valid_for(current));
        assert!(!TimingPatch { absence: Some(999), ..Default::default() }.valid_for(current));
        assert!(!TimingPatch { motion: Some([101;9]), ..Default::default() }.valid_for(current));
        assert!(!TimingPatch { hysteresis: Some(3), ..Default::default() }
            .valid_for(PresenceTiming { learned: true, ..current }));
    }

    #[test]
    fn media_change_cannot_enable_unavailable_control_and_can_always_disable() {
        let unavailable = MediaSettings { available: false, enabled: true, toggle: true, system_idle: true, resume_available: false, resume: false };
        assert!(MediaPatch { enabled: Some(false), toggle: None, resume: None }.valid_for(unavailable));
        assert!(!MediaPatch { enabled: Some(true), toggle: None, resume: None }.valid_for(unavailable));
        assert!(!MediaPatch { enabled: None, toggle: Some(false), resume: None }.valid_for(unavailable));
        assert!(MediaPatch { enabled: Some(true), toggle: Some(false), resume: None }
            .valid_for(MediaSettings { available: true, enabled: false, ..unavailable }));
        let windows = MediaSettings { available: true, enabled: true, toggle: false,
            system_idle: true, resume_available: true, resume: false };
        let resume = MediaPatch { resume: Some(true), ..Default::default() };
        assert!(resume.valid_for(windows));
        assert!(!resume.valid_for(MediaSettings { enabled: false, ..windows }));
        assert!(!resume.valid_for(MediaSettings { toggle: true, ..windows }));
        assert!(!resume.valid_for(MediaSettings { resume_available: false, ..windows }));
        assert!(!MediaPatch { enabled: Some(false), ..resume }.valid_for(windows));
        assert!(MediaPatch { resume: Some(false), ..Default::default() }.valid_for(unavailable));

    }
}
