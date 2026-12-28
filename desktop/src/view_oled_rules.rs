//! Typed controls for saved OLED rules and software-only screens while protection is off.
use crate::oled::{Action, PlaybackPolicy, Settings};

pub(crate) struct EnablePlan {
    pub next: Settings,
    pub all: Vec<String>,
    pub sdr: Vec<String>,
}

pub(crate) fn enable_plan(current: &Settings, allow_brightness: bool) -> Result<EnablePlan, String> {
    use crate::oled::Method;
    current.validate()?;
    if current.armed() { return Err("Turn off OLED protection first.".into()); }
    let selected: Vec<_> = current.screens.iter().filter(|screen| screen.enabled).collect();
    if selected.is_empty() { return Err("Select at least one screen for OLED protection.".into()); }
    if current.apps.iter().any(|rule| rule.overrides.iter().any(|(id, change)|
        change.enabled == Some(true) && !selected.iter().any(|screen| screen.id == *id)))
    {
        return Err("An app rule adds an unselected screen. Select that screen first.".into());
    }
    let sdr: Vec<_> = selected.iter().filter(|screen| !screen.software_only()
        || current.apps.iter().any(|rule| rule.overrides.get(&screen.id)
            .is_some_and(|change| matches!(change.method, Some(Method::Minimum | Method::Dim(_))))))
        .map(|screen| screen.id.clone()).collect();
    if !allow_brightness && !sdr.is_empty() {
        return Err("These options can change monitor brightness. Confirm brightness protection to continue.".into());
    }
    if allow_brightness && sdr.is_empty() {
        return Err("No selected screen uses brightness controls. Choose blackout protection instead.".into());
    }
    let all = selected.iter().map(|screen| screen.id.clone()).collect();
    let mut next = current.clone();
    next.toggle(true);
    if !next.armed() { return Err("Could not enable the saved protection policy.".into()); }
    next.validate()?;
    Ok(EnablePlan { next, all, sdr })
}

#[cfg(test)]
pub(crate) fn software_enable(current: &Settings) -> Result<Settings, String> {
    enable_plan(current, false).map(|plan| plan.next)
}

fn autosave_number<T: eframe::egui::emath::Numeric + Copy + Send + Sync + 'static>(
    ui: &mut eframe::egui::Ui, key: eframe::egui::Id, saved: T, range: std::ops::RangeInclusive<T>,
    suffix: &'static str,
) -> Option<T> {
    let mut value = ui.data(|data| data.get_temp::<T>(key)).unwrap_or(saved);
    let control = ui.add(eframe::egui::DragValue::new(&mut value).range(range).suffix(suffix));
    if control.dragged() || (control.has_focus() && !control.lost_focus()) {
        ui.data_mut(|data| data.insert_temp(key, value));
        None
    } else if control.drag_stopped() || control.lost_focus() || control.changed() {
        ui.data_mut(|data| data.remove::<T>(key));
        Some(value)
    } else {
        None
    }
}

fn clear_override_numbers(ctx: &eframe::egui::Context, delay: eframe::egui::Id, brightness: eframe::egui::Id) {
    ctx.data_mut(|data| {
        data.remove::<u32>(delay);
        data.remove::<u8>(brightness);
    });
}

const SHOWN: usize = 8;
const LABEL_BYTES: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edit {
    pub index: u8,
    pub foreground: bool,
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback: Option<PlaybackPolicy>,
}

impl Edit {
    pub fn apply(self, current: &Settings) -> Result<Settings, String> {
        if current.armed() { return Err("Turn off OLED protection before changing app rules.".into()); }
        let index = usize::from(self.index);
        if index >= SHOWN { return Err("Open standard Settings for more app rules.".into()); }
        let mut next = current.clone();
        let row = next.apps.get_mut(index).ok_or("This app rule changed. Refresh and try again.")?;
        row.foreground = self.foreground;
        row.action = self.action;
        if let Some(playback) = self.playback { row.playback = playback; }
        if next.armed() { return Err("This change would arm OLED protection. Use standard Settings.".into()); }
        next.validate()?;
        Ok(next)
    }
}

/// Inactive saved screen policy, addressed only by ordered saved row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScreenEdit {
    pub row: u8,
    pub enabled: bool,
    pub seconds: u32,
    pub sources: crate::oled::Sources,
    pub method: crate::oled::Method,
}

pub(crate) enum ScreenChange {
    Edit(ScreenEdit),
    Remove(u8),
    Add(String),
}

impl ScreenChange {
    pub fn apply(self, current: &Settings) -> Result<Settings, String> {
        if current.armed() { return Err("Turn off OLED protection before changing screens.".into()); }
        let mut next = current.clone();
        match self {
            Self::Edit(edit) => {
                if usize::from(edit.row) >= SHOWN { return Err("Use standard Settings for more saved screens.".into()); }
                let saved = next.screens.get_mut(usize::from(edit.row)).ok_or("Screen selection changed.")?;
                *saved = saved.customized(crate::oled::Overrides {
                    enabled: Some(edit.enabled), seconds: Some(edit.seconds),
                    activity: Some(edit.sources), method: Some(edit.method),
                });
            }
            Self::Remove(row) => {
                let index = usize::from(row);
                if index >= current.screens.len().min(SHOWN) { return Err("Screen selection changed.".into()); }
                if current.apps.iter().any(|rule| rule.overrides.contains_key(&current.screens[index].id)) {
                    return Err("Remove this screen's app overrides before removing it.".into());
                }
                next.remove_screen(index);
            }
            Self::Add(id) => {
                if current.screens.iter().any(|row| row.id.eq_ignore_ascii_case(&id)) {
                    return Err("That display is already selected.".into());
                }
                next.screens.push(crate::oled::Screen::new(id));
            }
        }
        if next.armed() { return Err("This change would activate protection. Turn it fully off first.".into()); }
        next.validate()?;
        Ok(next)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScreenRow {
    pub edit: ScreenEdit,
    pub location: ScreenLocation,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum ScreenLocation {
    AtLastCheck(String),
    NotSeenAtLastCheck,
    Unknown,
}

pub(crate) fn screen_location(id: &str, read: Option<&[crate::view_topology::ScreenReading]>) -> ScreenLocation {
    let Some(read) = read else { return ScreenLocation::Unknown; };
    let mut exact = read.iter().filter(|route| route.id.eq_ignore_ascii_case(id));
    let Some(found) = exact.next() else { return ScreenLocation::NotSeenAtLastCheck; };
    if exact.next().is_some() { return ScreenLocation::Unknown; }
    found.label.as_ref().map_or(ScreenLocation::Unknown, |label| ScreenLocation::AtLastCheck(label.clone()))
}

pub(crate) fn all_enabled_screens_visible(current: &Settings,
    read: &[crate::view_topology::ScreenReading]) -> bool
{
    let mut labels = std::collections::BTreeSet::new();
    let mut present = false;
    for (index, screen) in current.screens.iter().enumerate().filter(|(_, screen)| screen.enabled) {
        if index >= SHOWN { return false; }
        let ScreenLocation::AtLastCheck(label) = screen_location(&screen.id, Some(read)) else { return false; };
        if !labels.insert(label) { return false; }
        present = true;
    }
    present
}

pub(crate) struct ScreenLabels {
    pub listing: u64,
    pub topology: u64,
    pub focus: crate::view_process::FocusProof,
    pub until: Instant,
    pub readings: Vec<crate::view_topology::ScreenReading>,
}

impl ScreenLabels {
    pub fn authorize(&self, policy: &Settings, proof: crate::view_process::FocusProof,
        topology: u64, now: Instant) -> bool
    {
        self.topology == topology && self.focus == proof && now < self.until
            && all_enabled_screens_visible(policy, &self.readings)
    }
}

pub(crate) fn saved_screens(current: &Settings,
    read: Option<&[crate::view_topology::ScreenReading]>) -> Vec<ScreenRow> {
    if current.armed() || current.validate().is_err() { return Vec::new(); }
    current.screens.iter().take(SHOWN).enumerate().map(|(index, screen)| ScreenRow {
        edit: ScreenEdit { row: index as u8, enabled: screen.enabled, seconds: screen.seconds, sources: screen.sources(), method: screen.method() },
        location: screen_location(&screen.id, read),
    }).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SelectScreen {
    pub listing: u64,
    pub slot: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScreenChoices {
    pub listing: u64,
    pub labels: Vec<String>,
}

pub(crate) struct ScreenCatalog {
    choices: ScreenChoices,
    owner_ids: Vec<String>,
    until: Instant,
}

impl ScreenCatalog {
    pub fn new(listing: u64, choices: Vec<(String, String)>, current: &Settings, now: Instant) -> Option<Self> {
        if listing == 0 || current.armed() || current.validate().is_err() { return None; }
        let (owner_ids, labels): (Vec<_>, Vec<_>) = choices.into_iter().filter(|(id, _)| {
            !current.screens.iter().any(|screen| id.eq_ignore_ascii_case(&screen.id))
        }).take(SHOWN).unzip();
        Some(Self { choices: ScreenChoices { listing, labels }, owner_ids, until: now + Duration::from_secs(30) })
    }

    pub fn from_read(listing: u64, read: &[crate::view_topology::ScreenReading], current: &Settings, now: Instant) -> Option<Self> {
        let choices = read.iter().filter_map(|route| {
            if !route.blackout { return None; }
            match screen_location(&route.id, Some(read)) {
                ScreenLocation::AtLastCheck(label) => Some((route.id.clone(), label)),
                _ => None,
            }
        }).collect();
        Self::new(listing, choices, current, now)
    }

    pub fn choices(&self, now: Instant) -> Option<&ScreenChoices> {
        (now < self.until).then_some(&self.choices)
    }

    pub fn expires(&self) -> Instant { self.until }

    pub fn resolve(&self, selected: SelectScreen, now: Instant) -> Option<&str> {
        (self.choices(now)?.listing == selected.listing).then_some(())?;
        self.owner_ids.get(usize::from(selected.slot)).map(String::as_str)
    }
}

pub(crate) struct ScreenDiscovery {
    until: Instant,
    result: mpsc::Receiver<Option<Vec<crate::view_topology::ScreenReading>>>,
}

impl ScreenDiscovery {
    pub fn launch(repaint: eframe::egui::Context) -> Option<Self> {
        let until = Instant::now() + Duration::from_millis(500);
        let (send, result) = mpsc::sync_channel(1);
        let wake = repaint.clone();
        std::thread::Builder::new().name("OLED screen choices".into()).spawn(move || {
            let items = crate::view_topology::bounded_blackout_capture(until)
                .map(|paths| paths.screen_reading());
            let _ = send.send(items);
            wake.request_repaint();
        }).ok()?;
        repaint.request_repaint_after(Duration::from_millis(500));
        Some(Self { until, result })
    }

    pub fn poll(&self) -> Option<Option<Vec<crate::view_topology::ScreenReading>>> {
        if Instant::now() >= self.until { return Some(None); }
        match self.result.try_recv() {
            Ok(items) => Some(items),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(None),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScreenOverride {
    pub selection: u64,
    pub listing: u64,
    pub app: u8,
    pub screen: u8,
    pub values: crate::oled::Overrides,
}

pub(crate) struct OverrideSelection {
    selection: u64,
    app: u8,
    owner_name: String,
    focus: crate::view_process::FocusProof,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OverridePanel {
    selection: u64,
    app: u8,
    values: Vec<crate::oled::Overrides>,
}

#[cfg(test)]
impl OverridePanel {
    pub(crate) fn max_wire_fixture() -> Self {
        Self { selection: u64::MAX, app: 7, values: vec![crate::oled::Overrides {
            enabled: Some(false), seconds: Some(86400),
            activity: Some(crate::oled::Sources { pointer: true, focus: false, input: true }),
            method: Some(crate::oled::Method::Dim(99)),
        }; SHOWN] }
    }
}

impl OverrideSelection {
    pub fn select(current: &Settings, selection: u64, app: u8, focus: crate::view_process::FocusProof) -> Option<Self> {
        if current.armed() || selection == 0 || usize::from(app) >= SHOWN { return None; }
        Some(Self { selection, app, owner_name: current.apps.get(usize::from(app))?.exe.clone(), focus })
    }

    pub fn project(&self, current: &Settings, focus: crate::view_process::FocusProof) -> Option<OverridePanel> {
        if current.armed() || self.focus != focus { return None; }
        let rule = current.apps.get(usize::from(self.app)).filter(|rule| rule.exe == self.owner_name)?;
        Some(OverridePanel {
            selection: self.selection,
            app: self.app,
            values: current.screens.iter().take(SHOWN)
                .map(|screen| rule.overrides.get(&screen.id).copied().unwrap_or_default()).collect(),
        })
    }

    pub fn permits(&self, current: &Settings, proof: crate::view_process::FocusProof,
        override_: ScreenOverride, labels: &ScreenLabels, topology: u64, now: Instant) -> bool
    {
        if override_.app != self.app || override_.selection != self.selection || override_.listing != labels.listing
            || self.focus != proof || labels.focus != proof || labels.topology != topology || now >= labels.until
            || usize::from(override_.screen) >= SHOWN
        { return false; }
        self.project(current, proof).is_some() && current.screens.get(usize::from(override_.screen))
            .is_some_and(|screen| matches!(screen_location(&screen.id, Some(&labels.readings)), ScreenLocation::AtLastCheck(_)))
    }
}

/// Internal owner change. Asset identity comes only from owner-side discovery.
pub(crate) enum RuleChange {
    Edit(Edit),
    Override(ScreenOverride),
    Remove(u8),
    Add(String),
}

impl RuleChange {
    pub fn apply(self, current: &Settings) -> Result<Settings, String> {
        if let Self::Edit(edit) = self { return edit.apply(current); }
        if current.armed() { return Err("Turn off OLED protection before changing app rules.".into()); }
        let mut next = current.clone();
        match self {
            Self::Edit(_) => unreachable!("handled above"),
            Self::Override(change) => {
                let slot = usize::from(change.screen);
                let app = usize::from(change.app);
                if slot >= SHOWN || app >= SHOWN { return Err("Choose a visible screen and app rule.".into()); }
                let screen = next.screens.get(slot).ok_or("Screen selection changed.")?;
                let rule = next.apps.get_mut(app).ok_or("App rule changed.")?;
                if !screen.enabled && change.values.enabled == Some(true) {
                    return Err("Select this screen before a rule can enable it.".into());
                }
                if change.values == crate::oled::Overrides::default() {
                    rule.overrides.remove(&screen.id);
                } else {
                    screen.customized(change.values).validate()?;
                    rule.overrides.insert(screen.id.clone(), change.values);
                }
            }
            Self::Remove(slot) => {
                let index = usize::from(slot);
                if index >= current.apps.len().min(SHOWN) { return Err("This app rule changed. Refresh and try again.".into()); }
                next.apps.remove(index);
            }
            Self::Add(name) => {
                let canonical = crate::oled::app_name(&name).ok_or("The selected app is no longer available.")?;
                if canonical != name || current.apps.iter().any(|rule| rule.exe.eq_ignore_ascii_case(&name)) {
                    return Err("This app already has a rule or is unavailable.".into());
                }
                next.apps.push(crate::oled::Rule { exe: name, foreground: true, action: Action::Inherit, playback: Default::default(), overrides: Default::default() });
            }
        }
        if next.armed() { return Err("This change would arm OLED protection.".into()); }
        next.validate()?;
        Ok(next)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SelectApp { pub listing: u64, pub slot: u8 }

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogView {
    pub listing: u64,
    pub labels: Vec<String>,
    pub more: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogStatus {
    pub request: u64,
    pub epoch: u64,
    pub success: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub capture: bool,
}

pub(crate) enum Intent { Change(Edit), Remove(u8), ChooseOverrides(u8), ScreenOverride(ScreenOverride) }

pub(crate) struct Catalog {
    view: CatalogView,
    names: Vec<String>,
}

impl Catalog {
    pub fn new(
        id: u64, candidates: impl IntoIterator<Item = String>, current: &Settings,
    ) -> Option<Self> {
        if id == 0 || current.armed() { return None; }
        let mut seen = std::collections::BTreeSet::new();
        let mut names = Vec::new();
        let mut labels = Vec::new();
        let mut more = false;
        for candidate in candidates {
            let Some(name) = crate::oled::app_name(&candidate) else { continue; };
            if current.apps.iter().any(|rule| rule.exe == name) || !seen.insert(name.clone()) { continue; }
            if names.len() >= SHOWN { more = true; break; }
            labels.push(crate::view_process::bounded_label(&name, LABEL_BYTES));
            names.push(name);
        }
        Some(Self { names, view: CatalogView { listing: id, labels, more } })
    }

    pub fn project(&self) -> CatalogView { self.view.clone() }

    pub fn resolve(&self, pick: SelectApp) -> Option<String> {
        (self.view.listing == pick.listing).then(|| self.names.get(usize::from(pick.slot))).flatten().cloned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Projection {
    pub override_panel: Option<OverridePanel>,
    pub override_check: Option<CatalogStatus>,
    pub labeled_listing: u64,
    pub needs_brightness: bool,
    pub rows: Vec<Row>,
    pub screens: Vec<ScreenRow>,
    pub more_screens: bool,
    pub screen_choices: Option<ScreenChoices>,
    pub screen_check: Option<CatalogStatus>,
    pub more: bool,
    pub may_choose_enable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Row {
    pub label: String,
    pub foreground: bool,
    pub action: Action,
    pub playback: PlaybackPolicy,
}

impl Projection {
    pub fn from_off(current: &Settings, read: Option<&[crate::view_topology::ScreenReading]>) -> Option<Self> {
        if current.armed() || current.validate().is_err() { return None; }
        let rows = current.apps.iter().take(SHOWN).map(|rule| Row {
            label: crate::view_process::bounded_label(&rule.exe, LABEL_BYTES),
            foreground: rule.foreground, action: rule.action, playback: rule.playback,
        }).collect();
        Some(Self { override_panel: None, override_check: None, labeled_listing: 0, needs_brightness: enable_plan(current, true).is_ok(), rows, screens: saved_screens(current, read), screen_choices: None, screen_check: None, more_screens: current.screens.len() > SHOWN, more: current.apps.len() > SHOWN,
            may_choose_enable: current.mode == crate::oled::Mode::ForceOff || current.screens.is_empty() })
    }

    pub fn render_screens(&self, ui: &mut eframe::egui::Ui, writable: bool, revision: [u8; 32]) -> Option<ScreenChange> {
        use eframe::egui;
        let mut change = None;
        if self.screens.is_empty() { return None; }
        ui.label("Selected screens");
        for row in &self.screens {
            let mut edit = row.edit;
            ui.push_id(("oled-software-screen", self.labeled_listing, revision, edit.row), |ui| {
                let delay_key = ui.id().with("display-delay");
                let brightness_key = ui.id().with("display-brightness");
                match &row.location {
                    ScreenLocation::AtLastCheck(label) => { ui.label(label); }
                    ScreenLocation::NotSeenAtLastCheck => { ui.weak("Saved display: not connected at the last check."); return; }
                    ScreenLocation::Unknown => { ui.weak("Saved display: use Find displays to identify it."); return; }
                }
                ui.add_enabled_ui(writable, |ui| {
                    ui.checkbox(&mut edit.enabled, "Protect this screen");
                    ui.horizontal_wrapped(|ui| {
                        if let Some(value) = autosave_number(ui, delay_key, edit.seconds, 1..=86400, " s") {
                            edit.seconds = value;
                        }
                        ui.label("before protection");
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut edit.sources.pointer, "Pointer");
                        ui.checkbox(&mut edit.sources.focus, "Focused window");
                        ui.checkbox(&mut edit.sources.input, "Keyboard or mouse");
                    });
                    use crate::oled::Method;
                    ui.horizontal_wrapped(|ui| {
                        if ui.selectable_label(edit.method == Method::Blackout, "Blackout").clicked() {
                            edit.method = Method::Blackout;
                        }
                        if ui.selectable_label(edit.method == Method::Minimum, "Blackout + minimum brightness").clicked() {
                            edit.method = Method::Minimum;
                        }
                        if ui.selectable_label(matches!(edit.method, Method::Dim(_)), "Dim").clicked()
                            && !matches!(edit.method, Method::Dim(_))
                        { edit.method = Method::Dim(15); }
                        if !matches!(edit.method, Method::Dim(_)) {
                            ui.data_mut(|data| data.remove::<u8>(brightness_key));
                        }
                        if let Method::Dim(level) = &mut edit.method {
                            if let Some(value) = autosave_number(ui, brightness_key, *level, 1..=99, "%") {
                                *level = value;
                            }
                        }
                    });
                    if edit.method != Method::Blackout {
                        ui.weak("Saved while protection is off. Brightness controls need SDR and a verified route when protection starts.");
                    }
                    if ui.small_button("Remove screen").clicked() {
                        change = Some(ScreenChange::Remove(edit.row));
                    } else if edit != row.edit {
                        change = Some(ScreenChange::Edit(edit));
                    }
                });
            });
        }
        if self.more_screens { ui.weak("More displays are available in standard Settings."); }
        change
    }

    pub fn render(&self, ui: &mut eframe::egui::Ui, writable: bool, revision: [u8; 32]) -> Option<Intent> {
        use eframe::egui;
        let mut change = None;
        let name = |action| match action {
            Action::Inherit => "Use default", Action::On => "Turn protection on",
            Action::Off => "Pause protection", Action::Only => "Protect only while this app is active",
        };
        ui.add_enabled_ui(writable, |ui| {
            for (index, row) in self.rows.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(&row.label);
                    let (mut foreground, mut action, mut playback) = (row.foreground, row.action, row.playback);
                    egui::ComboBox::from_id_salt(("oled-rule-when", index))
                        .selected_text(if foreground { "In front" } else { "Running" })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut foreground, true, "In front");
                            ui.selectable_value(&mut foreground, false, "Running");
                        });
                    egui::ComboBox::from_id_salt(("oled-rule-action", index)).selected_text(name(action))
                        .show_ui(ui, |ui| {
                            for next in [Action::Inherit, Action::Off, Action::Only, Action::On] {
                                ui.add_enabled_ui(self.may_choose_enable || next != Action::On, |ui| {
                                    ui.selectable_value(&mut action, next, name(next));
                                });
                            }
                        });
                    if action != Action::Off {
                        egui::ComboBox::from_id_salt(("oled-rule-playback", index))
                            .selected_text(playback.label())
                            .show_ui(ui, |ui| {
                                for choice in [PlaybackPolicy::Inherit, PlaybackPolicy::Require, PlaybackPolicy::Ignore] {
                                    ui.selectable_value(&mut playback, choice, choice.label());
                                }
                            }).response.on_hover_text("Software Blackout only. Playback can come from any supported app.");
                    }
                    if ui.small_button("Screen overrides").clicked() {
                        change = Some(Intent::ChooseOverrides(index as u8));
                    }
                    if ui.small_button("Remove rule").clicked() {
                        change = Some(Intent::Remove(index as u8));
                    } else if (foreground, action, playback) != (row.foreground, row.action, row.playback) {
                        change = Some(Intent::Change(Edit { index: index as u8, foreground, action, playback: Some(playback) }));
                    }
                });
            }
        });
        if self.more { ui.weak("Use standard Settings for more app rules."); }
        if let Some(panel) = &self.override_panel {
            if let Some(row) = self.rows.get(usize::from(panel.app)) {
                ui.label(format!("Screen overrides for {}", row.label));
                ui.weak("Only the changed options replace this screen's saved defaults while the app rule matches.");
                for screen in &self.screens {
                    let ScreenLocation::AtLastCheck(label) = &screen.location else { continue; };
                    let Some(saved) = panel.values.get(usize::from(screen.edit.row)).copied() else { continue; };
                    let mut value = saved;
                    ui.push_id(("oled-app-screen", panel.selection, self.labeled_listing, revision, screen.edit.row), |ui| {
                        let delay_key = ui.id().with("app-delay");
                        let brightness_key = ui.id().with("app-brightness");
                        ui.label(label);
                        ui.add_enabled_ui(writable, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for (label, option) in [("Default", None), ("Skip this screen", Some(false)), ("Protect", Some(true))] {
                                    if ui.add_enabled_ui(option != Some(true) || screen.edit.enabled,
                                        |ui| ui.selectable_label(value.enabled == option, label)).inner.clicked() {
                                        value.enabled = option;
                                    }
                                }
                            });
                            let delay = value.seconds.unwrap_or(screen.edit.seconds);
                            let mut set_delay = value.seconds.is_some();
                            if ui.checkbox(&mut set_delay, "Custom delay").changed() {
                                value.seconds = set_delay.then_some(delay);
                            }
                            if set_delay {
                                if let Some(delay) = autosave_number(ui, delay_key, delay, 1..=86400, " s") {
                                    value.seconds = Some(delay);
                                }
                            } else { ui.data_mut(|data| data.remove::<u32>(delay_key)); }
                            let mut separate_activity = value.activity.is_some();
                            if ui.checkbox(&mut separate_activity, "Custom activity").changed() {
                                value.activity = separate_activity.then_some(screen.edit.sources);
                            }
                            if let Some(sources) = &mut value.activity {
                                ui.horizontal_wrapped(|ui| {
                                    ui.checkbox(&mut sources.pointer, "Pointer");
                                    ui.checkbox(&mut sources.focus, "Focused window");
                                    ui.checkbox(&mut sources.input, "Keyboard or mouse");
                                });
                                if !sources.pointer && !sources.focus && !sources.input {
                                    ui.weak("Keep at least one activity source.");
                                    value.activity = saved.activity;
                                }
                            }
                            use crate::oled::Method;
                            ui.horizontal_wrapped(|ui| {
                                for (label, method) in [("Default method", None), ("Blackout", Some(Method::Blackout)),
                                    ("Minimum brightness", Some(Method::Minimum)), ("Dim", Some(Method::Dim(15)))]
                                {
                                    let active = method == value.method || matches!((method, value.method),
                                        (Some(Method::Dim(_)), Some(Method::Dim(_))));
                                    if ui.selectable_label(active, label).clicked() && !active { value.method = method; }
                                }
                                if let Some(Method::Dim(level)) = &mut value.method {
                                    if let Some(setting) = autosave_number(ui, brightness_key, *level, 1..=99, "%") {
                                        *level = setting;
                                    }
                                } else { ui.data_mut(|data| data.remove::<u8>(brightness_key)); }
                            });
                            if ui.small_button("Reset this override").clicked() {
                                clear_override_numbers(ui.ctx(), delay_key, brightness_key);
                                value = Default::default();
                            }
                        });
                    });
                    if value != saved {
                        change = Some(Intent::ScreenOverride(ScreenOverride { selection: panel.selection, listing: self.labeled_listing,
                            app: panel.app, screen: screen.edit.row, values: value }));
                    }
                }
            }
        }
        change
    }

}

/// Explicit capture bridges *one* focus departure and return without carrying
/// write authority across either. Only the later focused Add request can save.
pub(crate) struct CaptureScope {
    generation: u64,
    focus: u64,
    ticket: u64,
    until: Instant,
    observed: bool,
}

impl CaptureScope {
    pub fn begin(generation: u64, focus: u64, ticket: u64, now: Instant) -> Option<Self> {
        if generation == 0 || focus == 0 || ticket == 0 { return None; }
        Some(Self { generation, focus, ticket, until: now + Duration::from_secs(15), observed: false })
    }

    pub fn deadline(&self) -> Instant { self.until }

    pub fn capture(
        &mut self, generation: u64, ticket: u64, verified_external_foreground: bool, now: Instant,
    ) -> bool {
        if self.observed || generation != self.generation || ticket <= self.ticket || !verified_external_foreground
            || now >= self.until { return false; }
        self.observed = true;
        true
    }

    pub fn bind_after_refocus(&self, generation: u64, focus: u64, ticket: u64, now: Instant) -> bool {
        self.observed && generation == self.generation && focus > self.focus && ticket > self.ticket && now < self.until
    }
}

enum CapturePhase {
    WaitingForApplication,
    Reading(Discovery),
    Captured(Option<std::collections::BTreeSet<String>>),
}

pub(crate) struct AppCapture {
    pub request: crate::view_settings::Request,
    pub scope: CaptureScope,
    phase: CapturePhase,
}

impl AppCapture {
    pub fn new(request: crate::view_settings::Request, scope: CaptureScope) -> Self {
        Self { request, scope, phase: CapturePhase::WaitingForApplication }
    }

    pub fn waiting_for_application(&self) -> bool { matches!(self.phase, CapturePhase::WaitingForApplication) }

    pub fn begin_read(&mut self, target: ForegroundTarget, generation: u64, ticket: u64,
        now: Instant, repaint: eframe::egui::Context)
    {
        if !self.waiting_for_application() || !self.scope.capture(generation, ticket, true, now) { return; }
        self.phase = Discovery::launch_foreground(repaint, target)
            .map_or(CapturePhase::Captured(None), CapturePhase::Reading);
    }

    pub fn poll_read(&mut self) {
        if let CapturePhase::Reading(probe) = &self.phase {
            if let Some(result) = probe.poll() {
                self.phase = CapturePhase::Captured(result);
            }
        }
    }

    pub fn take_candidate(&mut self) -> Option<Option<std::collections::BTreeSet<String>>> {
        if let CapturePhase::Captured(result) = &mut self.phase {
            Some(result.take())
        } else { None }
    }
}

use std::{collections::BTreeSet, sync::{mpsc, Arc, Mutex, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};

pub(crate) struct ForegroundTarget {
    pub window: usize,
    pub pid: u32,
    pub process: std::os::windows::io::OwnedHandle,
}

pub(crate) struct Discovery {
    until: Instant,
    result: mpsc::Receiver<Option<BTreeSet<String>>>,
    stop: Arc<AtomicBool>,
}

impl Discovery {
    pub fn launch(repaint: eframe::egui::Context) -> Option<Self> {
        Self::start(repaint, crate::oled::scoped_running_apps)
    }

    pub fn launch_foreground(repaint: eframe::egui::Context, target: ForegroundTarget) -> Option<Self> {
        Self::start(repaint, move || crate::oled::scoped_foreground_app(&target).map(|name| BTreeSet::from([name])))
    }

    fn start(
        repaint: eframe::egui::Context, read: impl FnOnce() -> Option<BTreeSet<String>> + Send + 'static,
    ) -> Option<Self> {
        static READ: Mutex<()> = Mutex::new(());
        let (send, result) = mpsc::sync_channel(1);
        let until = Instant::now() + Duration::from_secs(2);
        let worker = repaint.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        std::thread::Builder::new().name("OLED running application list".into()).spawn(move || {
            let apps = READ.try_lock().ok().and_then(|_live| {
                (Instant::now() < until && !cancel.load(Ordering::Acquire)).then(read).flatten()
            });
            if !cancel.load(Ordering::Acquire) && Instant::now() < until { let _ = send.send(apps); }
            worker.request_repaint();
        }).ok()?;
        repaint.request_repaint_after(Duration::from_secs(2));
        Some(Self { until, result, stop })
    }

    pub fn poll(&self) -> Option<Option<BTreeSet<String>>> {
        if Instant::now() >= self.until { return Some(None); }
        match self.result.try_recv() {
            Ok(value) => Some(value),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(None),
        }
    }
}

impl Drop for Discovery {
    fn drop(&mut self) { self.stop.store(true, Ordering::Release); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn screen_labels_follow_exact_ids_after_reversed_add_and_removal() {
        use crate::view_topology::ScreenReading;
        let read = [
            ScreenReading { id: "first-id".into(), label: Some("Display 1".into()), blackout: true },
            ScreenReading { id: "second-id".into(), label: Some("Display 2".into()), blackout: true },
        ];
        let base = Settings::default();
        let catalog = ScreenCatalog::from_read(1, &read, &base, Instant::now()).unwrap();
        assert_eq!(catalog.choices(Instant::now()).unwrap().labels, ["Display 1", "Display 2"]);
        let second_first = ScreenChange::Add("second-id".into()).apply(&base).unwrap();
        assert_eq!(saved_screens(&second_first, Some(&read))[0].location, ScreenLocation::AtLastCheck("Display 2".into()));
        let reverse = ScreenChange::Add("first-id".into()).apply(&second_first).unwrap();
        assert_eq!(saved_screens(&reverse, Some(&read))[1].location, ScreenLocation::AtLastCheck("Display 1".into()));
        let remove_first_row = ScreenChange::Remove(0).apply(&reverse).unwrap();
        assert_eq!(saved_screens(&remove_first_row, Some(&read))[0].location, ScreenLocation::AtLastCheck("Display 1".into()));
        assert_eq!(saved_screens(&remove_first_row, Some(&read[1..]))[0].location, ScreenLocation::NotSeenAtLastCheck);
        assert_eq!(saved_screens(&remove_first_row, None)[0].location, ScreenLocation::Unknown);
        assert!(!serde_json::to_string(&saved_screens(&reverse, Some(&read))).unwrap().contains("-id"));
    }

    #[test]
    fn screen_catalog_masks_device_ids_and_expires_on_original_clock() {
        let mut current = Settings::default();
        current.screens.push(crate::oled::Screen::new("already-there".into()));
        let now = Instant::now();
        let catalog = ScreenCatalog::new(9, vec![
            ("ALREADY-THERE".into(), "Display 1".into()),
            ("fixture-identity".into(), "Display 2".into()),
        ], &current, now).unwrap();
        let pick = SelectScreen { listing: 9, slot: 0 };
        assert_eq!(catalog.choices(now).unwrap().labels, ["Display 2"]);
        assert_eq!(catalog.resolve(pick, now), Some("fixture-identity"));
        assert!(!serde_json::to_string(catalog.choices(now).unwrap()).unwrap().contains("fixture-identity"));
        assert!(catalog.resolve(SelectScreen { listing: 8, slot: 0 }, now).is_none());
        assert!(catalog.resolve(pick, catalog.expires()).is_none());
    }

    #[test]
    fn inactive_screen_edit_keeps_other_targets_and_rejects_invalid_activity_and_native_method() {
        let mut current = Settings { mode: crate::oled::Mode::ForceOff, ..Default::default() };
        current.screens.push(crate::oled::Screen::new("inert-a".into()));
        current.screens.push(crate::oled::Screen::new("inert-b".into()));
        let mut edit = saved_screens(&current, None)[0].edit;
        edit.seconds = 92;
        edit.sources.focus = true;
        let updated = ScreenChange::Edit(edit).apply(&current).unwrap();
        assert_eq!(updated.screens[0].seconds, 92);
        assert!(updated.screens[0].focus && updated.screens[0].software_only());
        assert_eq!(updated.screens[1], current.screens[1]);
        assert!(!updated.armed());
        edit.sources = crate::oled::Sources { pointer: false, focus: false, input: false };
        assert!(ScreenChange::Edit(edit).apply(&current).is_err());
        assert!(serde_json::from_str::<ScreenEdit>(r#"{"row":0,"enabled":true,"seconds":30,"sources":{"pointer":true,"focus":false,"input":false},"method":"blackout","brightness":42}"#).is_err());
        assert!(ScreenChange::Add("INERT-A".into()).apply(&current).is_err());
        assert_eq!(ScreenChange::Remove(0).apply(&current).unwrap().screens[0], current.screens[1]);
    }

    #[test]
    fn oled_override_reset_discards_only_its_pending_numeric_drafts() {
        let ctx = eframe::egui::Context::default();
        let row = eframe::egui::Id::new((9_u64, 2_u64, [1_u8; 32], 0_u8));
        let shifted = eframe::egui::Id::new((9_u64, 2_u64, [2_u8; 32], 0_u8));
        let delay = row.with("app-delay");
        let brightness = row.with("app-brightness");
        ctx.data_mut(|data| {
            data.insert_temp(delay, 45_u32);
            data.insert_temp(brightness, 29_u8);
            data.insert_temp(shifted.with("app-delay"), 77_u32);
        });
        clear_override_numbers(&ctx, delay, brightness);
        ctx.data(|data| {
            assert_eq!(data.get_temp::<u32>(delay), None);
            assert_eq!(data.get_temp::<u8>(brightness), None);
            assert_eq!(data.get_temp::<u32>(shifted.with("app-delay")), Some(77));
        });
    }

    #[test]
    fn oled_override_is_tied_to_visible_owner_rows_and_never_arms() {
        use crate::oled::{Method, Overrides, Rule, Screen};
        use crate::view_process::FocusProof;
        use crate::view_topology::ScreenReading;
        let mut policy = Settings {
            screens: vec![Screen::new("owner-connector-A".into()), Screen::new("owner-connector-B".into())],
            ..Default::default()
        };
        policy.screens[1].enabled = false;
        policy.apps.push(Rule { exe: "player.exe".into(), foreground: true, action: Action::Inherit, playback: Default::default(), overrides: Default::default() });
        let focus = FocusProof::fixture((2, 3), 4);
        let changed_ticket = FocusProof::fixture((2, 3), 5);
        let clock = Instant::now();
        let labels = ScreenLabels { listing: 2, topology: 7, focus, until: clock + Duration::from_secs(1), readings: vec![
            ScreenReading { id: "owner-connector-A".into(), label: Some("Display 2".into()), blackout: true },
        ] };
        let selection = OverrideSelection::select(&policy, 9, 0, focus).unwrap();
        let change = ScreenOverride { selection: 9, listing: 2, app: 0, screen: 0, values: Overrides { seconds: Some(55),
            method: Some(Method::Dim(22)), ..Default::default() } };
        assert!(selection.permits(&policy, focus, change, &labels, 7, clock));
        let reselection = OverrideSelection::select(&policy, 10, 0, focus).unwrap();
        assert!(!reselection.permits(&policy, focus, change, &labels, 7, clock));
        let relisted = ScreenLabels { listing: 3, topology: labels.topology, focus: labels.focus,
            until: labels.until + Duration::from_secs(1), readings: labels.readings.iter().map(|reading|
                ScreenReading { id: reading.id.clone(), label: reading.label.clone(), blackout: reading.blackout }).collect() };
        assert!(!selection.permits(&policy, focus, change, &relisted, 7, clock));
        let mut reordered = policy.clone();
        reordered.screens.swap(0, 1);
        assert!(!selection.permits(&reordered, focus, change, &labels, 7, clock));

        assert!(!selection.permits(&policy, changed_ticket, change, &labels, 7, clock));
        assert!(!selection.permits(&policy, focus, change, &labels, 8, clock));
        assert!(!selection.permits(&policy, focus, change, &labels, 7, labels.until));
        assert!(!selection.permits(&policy, focus, ScreenOverride { screen: 1, ..change }, &labels, 7, clock));
        let updated = RuleChange::Override(change).apply(&policy).unwrap();
        assert!(!updated.armed());
        assert_eq!(updated.screens, policy.screens);
        assert_eq!(updated.apps[0].overrides.get("owner-connector-A"), Some(&change.values));
        let projected = serde_json::to_string(&selection.project(&updated, focus).unwrap()).unwrap();
        assert!(!projected.contains("owner-connector") && !projected.contains("player.exe"));
        assert!(RuleChange::Override(ScreenOverride { screen: 1, values: Overrides {
            enabled: Some(true), ..Default::default()
        }, ..change }).apply(&policy).is_err());
        let restored = RuleChange::Override(ScreenOverride { values: Default::default(), ..change }).apply(&updated).unwrap();
        assert_eq!(restored, policy);
    }

    #[test]
    fn oled_enable_requires_every_selected_brightness_target_to_have_a_distinct_visible_name() {
        use crate::oled::Screen;
        use crate::view_topology::ScreenReading;
        let mut policy = Settings {
            screens: vec![Screen::new("B".into()), Screen::new("A".into())], ..Default::default()
        };
        let mut read = vec![
            ScreenReading { id: "A".into(), label: Some("Display 1".into()), blackout: true },
            ScreenReading { id: "B".into(), label: Some("Display 2".into()), blackout: true },
        ];
        assert!(all_enabled_screens_visible(&policy, &read));
        read[1].label = Some("Display 1".into());
        assert!(!all_enabled_screens_visible(&policy, &read));
        read[1].label = None;
        assert!(!all_enabled_screens_visible(&policy, &read));
        policy.screens[0].enabled = false;
        assert!(all_enabled_screens_visible(&policy, &read));
        for i in 0..8 {
            let mut row = Screen::new(format!("Hidden {i}"));
            row.enabled = i == 7;
            policy.screens.push(row);
        }
        assert!(!all_enabled_screens_visible(&policy, &read));
    }

    #[test]
    fn oled_brightness_consent_is_required_for_rule_override_on_selected_screen() {
        use crate::oled::{Method, Overrides, Rule, Screen};
        let mut current = Settings {
            screens: vec![Screen::new("SDR".into()), Screen::new("Advanced Color".into())],
            ..Default::default()
        };
        assert!(enable_plan(&current, false).is_ok());
        assert!(enable_plan(&current, true).is_err());
        current.apps.push(Rule {
            exe: "player.exe".into(), foreground: true, action: Action::Inherit, playback: Default::default(),
            overrides: [("SDR".into(), Overrides { method: Some(Method::Dim(30)), ..Default::default() })].into(),
        });
        assert!(enable_plan(&current, false).is_err());
        let plan = enable_plan(&current, true).unwrap();
        assert_eq!(plan.all, ["SDR", "Advanced Color"]);
        assert_eq!(plan.sdr, ["SDR"]);
        assert!(plan.next.armed() && !current.armed());
    }

    #[test]
    fn app_override_can_never_expand_software_blackout_beyond_visibly_selected_screens() {
        let mut other = crate::oled::Screen::new("B".into());
        other.enabled = false;
        let mut policy = Settings { screens: vec![crate::oled::Screen::new("A".into()), other], ..Default::default() };
        assert!(software_enable(&policy).is_ok());
        policy.apps.push(crate::oled::Rule { exe: "player.exe".into(), foreground: true, action: Action::Inherit, playback: Default::default(),
            overrides: [("B".into(), crate::oled::Overrides { enabled: Some(true), ..Default::default() })]
                .into_iter().collect() });
        assert!(software_enable(&policy).is_err());
        assert!(!policy.armed());
    }

    #[test]
    fn software_enable_requires_existing_blackout_targets_and_rejects_dim_overrides() {
        let mut policy = Settings::default();
        assert!(software_enable(&policy).is_err());
        policy.screens.push(crate::oled::Screen::new("inert".into()));
        let armed = software_enable(&policy).unwrap();
        assert!(armed.armed() && !armed.may_dim());
        assert!(software_enable(&armed).is_err());
        policy.apps.push(crate::oled::Rule { exe: "player.exe".into(), foreground: true, action: Action::Inherit, playback: Default::default(),
            overrides: [("inert".into(), crate::oled::Overrides {
                method: Some(crate::oled::Method::Dim(15)), ..Default::default()
            })].into_iter().collect() });
        assert!(software_enable(&policy).is_err());
    }

    #[test]
    fn foreground_capture_is_one_shot_and_never_transfers_the_original_focus_grant() {
        let now = Instant::now();
        let mut scope = CaptureScope::begin(4, 3, 10, now).unwrap();
        assert!(!scope.capture(4, 10, true, now));
        assert!(!scope.capture(4, 11, false, now));
        assert!(!scope.capture(5, 11, true, now));
        assert!(scope.capture(4, 11, true, now));
        assert!(!scope.capture(4, 12, true, now));
        assert!(!scope.bind_after_refocus(4, 3, 12, now));
        assert!(!scope.bind_after_refocus(5, 5, 12, now));
        assert!(scope.bind_after_refocus(4, 5, 12, now));
        assert!(!scope.bind_after_refocus(4, 6, 13, scope.deadline()));
    }

    #[test]
    fn catalog_discovery_never_overlaps_an_old_query_after_scope_is_revoked() {
        let (began, started) = mpsc::sync_channel(1);
        let (release, gated) = mpsc::sync_channel::<()>(0);
        let first = Discovery::start(eframe::egui::Context::default(), move || {
            began.send(()).unwrap();
            let _ = gated.recv_timeout(Duration::from_secs(3));
            Some(BTreeSet::from([String::from("never-projected.exe")]))
        }).unwrap();
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        drop(first);
        let overlap = Discovery::start(eframe::egui::Context::default(), ||
            panic!("replacement process-list query overlapped still-active original")).unwrap();
        assert!(matches!(overlap.result.recv_timeout(Duration::from_secs(1)), Ok(None)));
        drop(release);
    }

    #[test]
    fn catalog_hides_paths_and_only_returns_an_opaque_row_from_its_own_scope() {
        let current = Settings::default();
        let items = [r"C:\private\player.exe", "music.exe", "MUSIC.EXE", "editor.exe", "PresSense.exe"]
            .map(str::to_owned);
        let catalog = Catalog::new(8, items, &current).unwrap();
        assert_eq!(catalog.project().labels, ["music.exe", "editor.exe"]);
        assert!(catalog.resolve(SelectApp { listing: 9, slot: 0 }).is_none());
        let name = catalog.resolve(SelectApp { listing: 8, slot: 0 }).unwrap();
        let with_app = RuleChange::Add(name).apply(&current).unwrap();
        assert_eq!(with_app.apps[0].action, Action::Inherit);
        assert!(with_app.apps[0].foreground && !with_app.armed());
        assert!(RuleChange::Add("music.exe".into()).apply(&with_app).is_err());
        assert_eq!(RuleChange::Remove(0).apply(&with_app).unwrap(), current);
        assert!(RuleChange::Remove(0).apply(&current).is_err());
    }

    #[test]
    fn rule_edit_never_arms_paused_policy_or_accepts_device_fields() {
        let bytes = br#"{"enabled":false,"mode":"follow","screens":[{"id":"inert","enabled":true,
            "seconds":30,"pointer":true,"focus":false,"input":false,"blackout":true,"brightness":null}],
            "apps":[{"exe":"player.exe","foreground":true,"action":"inherit"}]}"#;
        let current: Settings = serde_json::from_slice(bytes).unwrap();
        let edit = Edit { index: 0, foreground: false, action: Action::Off, playback: None };
        let next = edit.apply(&current).unwrap();
        assert_eq!(next.apps[0].exe, "player.exe");
        assert_eq!(next.screens, current.screens);
        assert_eq!(next.mode, current.mode);
        assert!(!next.armed() && !next.apps[0].foreground);
        assert!(Edit { action: Action::On, ..edit }.apply(&current).is_err());
        assert!(Edit { index: 8, ..edit }.apply(&current).is_err());
        assert!(serde_json::from_str::<Edit>(r#"{"index":0,"foreground":false,"action":"off","exe":"override.exe"}"#).is_err());
        let visible = Projection::from_off(&next, None).unwrap();
        let wire = serde_json::to_string(&visible).unwrap();
        assert!(!wire.contains("\"brightness\":") && !wire.contains("inert"));
    }
}
