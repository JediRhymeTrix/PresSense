//! HDR settings and hardware transactions run away from the render path.
use crate::{
    hdr_preference::{Content, PlaybackSource, Policy, Preference, Reason, Rule},
    hdr_preference_windows::{self, Availability, DisplayInfo, WindowsDisplay},
    hdr_process_windows, native,
    pinned_settings_file::{LeafMode, PinnedLocalFile},
};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    sync::mpsc,
    time::{Duration, Instant},
};

const NAME: &str = "hdr-format.v1.json";
const MAX_CONFIG: usize = 64 * 1024;
const MAX_DISPLAYS: usize = 16;
const MAX_RULES: usize = 64;
const PERIOD: Duration = Duration::from_secs(5);
const RECHECK_SECONDS: [u64; 4] = [1, 4, 15, 40];
const DISCOVERY_ERROR: &str = "Windows display check failed. Previous displays are unverified. Try Check display again.";
const SAVE_ERROR: &str = "HDR format settings could not be verified. No settings were applied.";

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DisplaySettings { manage: bool, playback: bool }

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    version: u8,
    displays: BTreeMap<String, DisplaySettings>,
    #[serde(default)]
    quick_display: Option<String>,
    apps: Vec<String>,
    players: Vec<String>,
    rules: Vec<Rule>,
}

impl Default for Settings {
    fn default() -> Self { Self { version: 1, displays: BTreeMap::new(), quick_display: None, apps: Vec::new(), players: Vec::new(), rules: Vec::new() } }
}

impl Settings {
    fn duplicate_rule(&self, display: &str, executable: &str, skip: Option<usize>) -> bool {
        self.rules.iter().enumerate().any(|(index, rule)| Some(index) != skip && rule.display == display
            && hdr_process_windows::same_executable(&rule.executable, executable))
    }

    fn select_executable(&mut self, id: &str, path: String, mode: Option<Preference>) -> Result<(), &'static str> {
        if path.len() > 8192 || !hdr_process_windows::valid_executable(&path) {
            return Err("Choose a local .exe file or select a running app.");
        }
        let known = self.apps.iter().find(|app| hdr_process_windows::same_executable(app, &path));
        if known.is_none() && self.apps.len() >= MAX_RULES { return Err("The saved app list is full."); }
        let executable = known.cloned().unwrap_or(path);
        if let Some(preference) = mode {
            if self.duplicate_rule(id, &executable, None) {
                return Err("This app already has a rule on this display. Edit its preferred format above.");
            }
            if self.rules.len() >= MAX_RULES { return Err("The app rule list is full."); }
            self.displays.entry(id.to_owned()).or_default();
            self.rules.push(Rule { enabled: true, executable: executable.clone(), display: id.to_owned(), preference });
        } else {
            if self.players.iter().any(|app| hdr_process_windows::same_executable(app, &executable)) {
                return Err("This player is already selected.");
            }
            if self.players.len() >= 16 { return Err("The player list is full."); }
            self.players.push(executable.clone());
        }
        if known.is_none() { self.apps.push(executable); }
        Ok(())
    }

    fn quick_target(&self) -> Option<&str> {
        if let Some(id) = &self.quick_display {
            return self.displays.get(id).is_some_and(|entry| entry.manage).then_some(id.as_str());
        }
        let mut managed = self.displays.iter().filter(|(_, entry)| entry.manage);
        let (id, _) = managed.next()?;
        managed.next().is_none().then_some(id.as_str())
    }

    fn validate(&self) -> bool {
        self.version == 1 && self.displays.len() <= MAX_DISPLAYS && self.rules.len() <= MAX_RULES
            && self.apps.len() <= MAX_RULES && self.players.len() <= 16
            && self.apps.iter().all(|app| app.len() <= 8192 && hdr_process_windows::valid_executable(app))
            && self.players.iter().all(|app| self.apps.contains(app))
            && self.quick_display.as_ref().is_none_or(|id| self.displays.contains_key(id))
            && self.displays.keys().all(|id| {
                id.len() <= 1024 && id.starts_with(r"\\?\display#") && !id.chars().any(char::is_control)
            })
            && self.rules.iter().all(|rule| self.displays.contains_key(&rule.display)
                && rule.executable.len() <= 8192 && hdr_process_windows::valid_executable(&rule.executable))
    }
}

fn pin(paths: &native::Paths, mode: LeafMode) -> Result<(PinnedLocalFile, Option<Vec<u8>>), String> {
    let mut pin = PinnedLocalFile::open(&paths.root, OsStr::new(NAME), mode)?;
    pin.pin_leaf()?;
    let original = pin.read()?;
    if original.as_ref().is_some_and(|value| value.len() > MAX_CONFIG) { return Err(SAVE_ERROR.into()); }
    pin.verify_unchanged()?;
    Ok((pin, original))
}

fn load(paths: &native::Paths) -> Result<(Settings, Option<Vec<u8>>), String> {
    if !paths.root.exists() { return Ok((Settings::default(), None)); }
    let (_, original) = pin(paths, LeafMode::ReadOnly)?;
    let settings = original.as_ref().map_or_else(
        || Ok(Settings::default()), |body| serde_json::from_slice(body).map_err(|_| SAVE_ERROR.to_string())
    )?;
    if !settings.validate() { return Err(SAVE_ERROR.into()); }
    Ok((settings, original))
}

fn save(paths: &native::Paths, settings: &Settings, before: &Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    if !settings.validate() { return Err(SAVE_ERROR.into()); }
    let bytes = serde_json::to_vec(settings).map_err(|_| SAVE_ERROR)?;
    if bytes.len() > MAX_CONFIG { return Err(SAVE_ERROR.into()); }
    // On a first-run empty profile, use the existing owner to create the
    // profile root; pin it, then enroll only the exact ordinary writer leaf.
    let first_parent = if !paths.root.exists() {
        let parent = paths.root.parent().ok_or(SAVE_ERROR)?;
        let leaf = paths.root.file_name().ok_or(SAVE_ERROR)?;
        let mut guard = PinnedLocalFile::open(parent, leaf, LeafMode::ReadOnly)?;
        guard.pin_leaf()?;
        if guard.read()?.is_some() { return Err(SAVE_ERROR.into()); }
        guard.verify_unchanged()?;
        std::fs::create_dir(&paths.root).map_err(|_| SAVE_ERROR)?;
        Some(guard)
    } else { None };
    let (mut pin, disk) = pin(paths, LeafMode::ReplaceExclusive)?;
    let _writer = native::profile_writer_existing_plain(paths)?;
    drop(first_parent);
    if &disk != before { return Err("HDR preferences changed elsewhere. Restart PresSense before editing.".into()); }
    let update = native::stage_file(pin.path(), &bytes)?;
    pin.verify_unchanged()?;
    if disk.is_none() {
        update.commit_if_absent()?;
    } else {
        pin.release_replacement_leaf()?;
        update.commit()?;
    }
    let (_, found) = load(paths)?;
    if found.as_ref() != Some(&bytes) { return Err(SAVE_ERROR.into()); }
    Ok(bytes)
}

enum Request {
    Bootstrap,
    Check,
    Recheck,
    CheckOne(String),
    Configure(Settings),
    Override(String, Option<Preference>),
    Quick(String, bool, Option<crate::alerts::PreviewGuard>),
    Tick,
    Shutdown,
}

struct WriterClaim { _handle: std::os::windows::io::OwnedHandle }
impl WriterClaim {
    fn acquire() -> Option<Self> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows_sys::Win32::{Foundation::{GetLastError, ERROR_ALREADY_EXISTS}, System::Threading::CreateEventW};
        // Object existence fences other PresSense instances in this Windows
        // session. No signal grants authority; a preexisting object only denies.
        let name = "Local\\PresSense.HdrPreference.Owner.v1\0".encode_utf16().collect::<Vec<_>>();
        let raw = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        if raw.is_null() { return None; }
        let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let owned = unsafe { OwnedHandle::from_raw_handle(raw) };
        (!existed).then_some(Self { _handle: owned })
    }
}

#[derive(Default)]
struct State {
    loaded: bool,
    error: Option<String>,
    configuration: Settings,
    writer: Option<WriterClaim>,
    census: Option<crate::hdr_process_windows::Census>,
    census_at: Option<Instant>,
    #[cfg(pressense_hdr_playback)]
    playback: crate::hdr_playback_runtime::Runtime,
    #[cfg(pressense_hdr_playback)]
    playback_wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    saved: Option<Vec<u8>>,
    displays: Vec<DisplayInfo>,
    policies: BTreeMap<String, Policy>,
    reasons: BTreeMap<String, Reason>,
    #[cfg(feature = "developer-webhooks-transport")]
    event_sink: Option<(crate::developer_live::LiveEvents, crate::developer_live::HdrScope)>,
}

impl State {
    fn tick_needed(&self) -> bool {
        self.error.is_none() && self.configuration.rules.iter().any(|rule| rule.enabled && self.ready(&rule.display)
            && self.configuration.displays.get(&rule.display).is_some_and(|d| d.manage))
    }

    fn deadline(&self) -> Option<Instant> {
        // Check/CheckOne are read-only. If discovery makes a saved rule
        // eligible again after a disconnect, arm its next ordinary tick.
        let next_census = self.tick_needed().then(|| self.census_at.unwrap_or_else(|| Instant::now() + PERIOD));
        #[cfg(pressense_hdr_playback)]
        {
            // A read-only check may rediscover an opted-in screen after HDR
            // was off. Reconcile the subscription once, on the normal tick.
            let changed = self.error.is_none() && self.configuration.displays.iter().any(|(id, d)| {
                (d.manage && d.playback && self.ready(id)) != self.playback.targets(id)
            });
            next_census.into_iter().chain(self.playback.deadline())
                .chain(changed.then(|| Instant::now() + PERIOD)).min()
        }
        #[cfg(not(pressense_hdr_playback))]
        { next_census }
    }

    fn ready(&self, display: &str) -> bool {
        self.displays.iter().any(|d| d.key == display && matches!(d.state, Availability::Ready(_)))
    }

    fn discover(&mut self) {
        self.install_readback(hdr_preference_windows::inspect());
    }

    fn install_readback(&mut self, result: Option<Vec<DisplayInfo>>) {
        // Keep names and selection on an inconclusive Windows read, never write authority.
        let Some(displays) = result else {
            for display in &mut self.displays { display.state = Availability::Unavailable; }
            self.error = Some(DISCOVERY_ERROR.into());
            return;
        };
        self.displays = displays; // A complete inventory is authoritative, including removal.
        for display in &self.displays {
            if matches!(display.state, Availability::Ready(_))
                && self.reasons.get(&display.key) == Some(&Reason::Unavailable) {
                // Drop an unavailable observation and any stale manual intent, never
                // retry a write or release a WriteUnverified / external-change fence.
                self.reasons.remove(&display.key);
                if let Some(policy) = self.policies.get_mut(&display.key) { policy.follow(); }
            }
        }
    }

    fn uncertain(&self, id: &str) -> bool {
        let reason = self.reasons.get(id);
        reason != Some(&Reason::WriteUnverified) && self.displays.iter().any(|d| d.key == id && match d.state {
            Availability::Unavailable | Availability::Unsupported => true,
            Availability::Ready(_) => reason == Some(&Reason::Unavailable),
            Availability::HdrOff | Availability::Ambiguous => false,
        })
    }

    fn operate(&mut self, paths: &native::Paths, request: Request) {
        if native::simulation_active() { return; }
        if !self.loaded {
            match load(paths) {
                Ok((configuration, saved)) => {
                    self.configuration = configuration;
                    self.saved = saved;
                    self.loaded = true;
                }
                Err(_) => {
                    self.error = Some(SAVE_ERROR.to_owned());
                    return;
                }
            }
        }
        self.error = None;
        let shutting_down = matches!(&request, Request::Shutdown);
        #[cfg(pressense_hdr_playback)]
        let retry_trace = match &request {
            Request::Bootstrap => true,
            Request::Configure(next) => next.players != self.configuration.players || next.displays.iter().any(|(id, display)| {
                display.manage && display.playback
                    && !self.configuration.displays.get(id).is_some_and(|old| old.manage && old.playback)
            }),
            _ => false,
        };
        let changed = !matches!(&request, Request::Tick);
        let now = Instant::now();
        let mut quick = None;
        match request {
            Request::Bootstrap => {
                if self.configuration.displays.values().all(|d| !d.manage) { return; }
                self.discover();
            }
            Request::Check | Request::Recheck => { self.discover(); return; }
            Request::CheckOne(id) => {
                if let Some(detail) = self.displays.iter_mut().find(|detail| detail.key == id) {
                    detail.state = hdr_preference_windows::read_current(&id);
                }
                return;
            }
            Request::Configure(next) => match save(paths, &next, &self.saved) {
                Ok(saved) => { self.configuration = next; self.saved = Some(saved); }
                Err(_) => { self.error = Some(SAVE_ERROR.to_owned()); return; }
            },
            Request::Override(id, chosen) => {
                if !self.ready(&id) || !self.configuration.displays.get(&id).is_some_and(|config| config.manage) {
                    self.error = Some("Check and enable this display before changing HDR format.".to_owned());
                    return;
                }
                let policy = self.policies.entry(id).or_default();
                match chosen {
                    Some(preference) => policy.manual(preference),
                    None => policy.follow(),
                }
            }
            Request::Quick(id, follow, guard) => {
                if self.configuration.quick_target() != Some(id.as_str()) || !self.ready(&id)
                    || guard.as_ref().is_some_and(|current| !current()) { return; }
                quick = Some((id, follow, guard));
            }
            Request::Tick => {
                for detail in &mut self.displays {
                    if self.configuration.displays.get(&detail.key).is_some_and(|config| config.manage)
                        && (self.census_at.is_some_and(|due| now >= due)
                            || self.configuration.displays.get(&detail.key).is_some_and(|d| d.playback)) {
                        detail.state = hdr_preference_windows::read_current(&detail.key);
                    }
                }
            }
            Request::Shutdown => {
                for config in self.configuration.displays.values_mut() { config.manage = false; }
            }
        }
        let eligible: BTreeSet<String> = self.configuration.displays.iter().filter(|(id, d)| {
            d.manage && self.ready(id)
        }).map(|(id, _)| id.clone()).collect();
        if !eligible.is_empty() && self.writer.is_none() {
            self.writer = WriterClaim::acquire();
            if self.writer.is_none() {
                self.error = Some("Another PresSense window is managing HDR formats. Quit it and check again.".into());
                return;
            }
        }
        let executables = self.configuration.rules.iter().filter(|rule| {
            rule.enabled && eligible.contains(&rule.display)
        }).map(|rule| rule.executable.clone()).collect::<BTreeSet<_>>();
        if executables.is_empty() {
            self.census = None;
            self.census_at = None;
        } else if changed || self.census_at.is_none_or(|due| now >= due) {
            self.census = hdr_process_windows::read(&executables);
            self.census_at = Some(now + PERIOD);
        }
        #[cfg(pressense_hdr_playback)]
        self.playback.refresh(
            eligible.iter().filter(|id| self.configuration.displays.get(*id).is_some_and(|d| d.playback)).cloned().collect(),
            &self.configuration.players, self.playback_wake.clone(), retry_trace && !shutting_down, now,
        );
        let keys = if let Some((id, _, _)) = &quick {
            BTreeSet::from([id.clone()])
        } else {
            eligible.iter().chain(self.policies.keys()).cloned().collect::<BTreeSet<_>>()
        };
        let mut backend = WindowsDisplay {
            quick_guard: quick.as_ref().and_then(|(_, _, guard)| guard.clone()),
            quick_withdrawn: false,
            #[cfg(pressense_hdr_playback)]
            provisional_expiry: self.playback.provisional_expiry(),
            #[cfg(pressense_hdr_playback)]
            trace_guard: self.playback.trace_guard(),
            #[cfg(feature = "developer-webhooks-transport")]
            event_sink: self.event_sink.take(),
        };
        for id in keys {
            let managed = self.configuration.displays.get(&id).is_some_and(|d| d.manage);
            let playback = cfg!(pressense_hdr_playback)
                && self.configuration.displays.get(&id).is_some_and(|d| d.playback);
            let running = self.census.as_ref().and_then(|c| c.running_if_current());
            #[cfg(pressense_hdr_playback)]
            let content = self.playback.content(&id, Instant::now());
            #[cfg(not(pressense_hdr_playback))]
            let content = Content::Unknown;
            let mut previous_policy = None;
            if let Some((target, follow, guard)) = &quick {
                if target == &id {
                    if guard.as_ref().is_some_and(|current| !current()) { continue; }
                    let owner = self.policies.entry(id.clone()).or_default();
                    if *follow {
                        if guard.is_some() { previous_policy = Some(owner.clone()); }
                        owner.follow();
                    } else {
                        let reason = owner.toggle_manual(&id, &mut backend);
                        if !backend.quick_withdrawn {
                            if reason == Reason::Manual {
                                owner.observe_automation(&id, &self.configuration.rules, running,
                                    playback, content);
                            }
                            self.reasons.insert(id, reason);
                        }
                        continue;
                    }
                }
            }
            let policy = self.policies.entry(id.clone()).or_default();
            // Revoking playback is itself a valid release, not inferred HDR10.
            let reason = policy.reconcile(&id, managed, &self.configuration.rules, running,
                playback, content, &mut backend);
            if let Some(previous) = previous_policy.filter(|_| backend.quick_withdrawn) {
                *policy = previous;
                continue;
            }
            #[cfg(pressense_hdr_playback)]
            if content == Content::Released && !policy.has_playback_ownership() {
                self.playback.settle_release(&id);
            }
            self.reasons.insert(id, reason);
        }
        if !shutting_down {
            for detail in &mut self.displays {
                if self.reasons.contains_key(&detail.key) {
                    // Repaint consumes a verified read, not an assumed effect.
                    detail.state = hdr_preference_windows::read_current(&detail.key);
                }
            }
        }
        self.policies.retain(|id, policy| policy.has_ownership()
            || self.configuration.displays.get(id).is_some_and(|d| d.manage));
        if !self.configuration.displays.iter().any(|(id, setting)| setting.manage && self.ready(id))
            && !self.policies.values().any(Policy::has_ownership) {
            self.writer = None;
        }
    }
}

struct View {
    error: Option<String>,
    configuration: Settings,
    displays: Vec<DisplayInfo>,
    reasons: BTreeMap<String, Reason>,
    playback_source: PlaybackSource,
}

impl From<&State> for View {
    fn from(source: &State) -> Self {
        Self {
            error: source.error.clone(), configuration: source.configuration.clone(),
            displays: source.displays.clone(), reasons: source.reasons.clone(),
            #[cfg(pressense_hdr_playback)]
            playback_source: source.playback.source(),
            #[cfg(not(pressense_hdr_playback))]
            playback_source: PlaybackSource::NotBuilt,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuickMenu {
    pub label: String,
    pub ready: bool,
    pub follow: bool,
    pub reason: String,
    pub generation: u64,
}

fn quick_hotkey_eligible(target: &str, displays: &[DisplayInfo], reasons: &BTreeMap<String, Reason>) -> bool {
    let mut matching = displays.iter().filter(|item| item.key == target);
    matching.next().is_some_and(|item| matches!(item.state, Availability::Ready(_)))
        && matching.next().is_none()
        && !reasons.get(target).is_some_and(|reason| matches!(reason,
            Reason::Unavailable | Reason::WriteUnverified))
}

// Like the OLED running-app picker, discover on demand away from the
// renderer. These paths are local to this picker, never CLI/MCP options.
struct RunningPicker {
    display: String,
    expires: Instant,
    result: mpsc::Receiver<Option<Vec<String>>>,
    choices: Option<Vec<String>>,
}

impl RunningPicker {
    fn start(display: &str, ctx: egui::Context) -> Option<Self> {
        let (send, result) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("presense-hdr-picker".into()).spawn(move || {
            let _ = send.send(hdr_process_windows::running_choices());
            ctx.request_repaint();
        }).ok()?;
        Some(Self { display: display.into(), expires: Instant::now() + Duration::from_secs(60), result, choices: None })
    }

    fn show(&mut self, ui: &mut egui::Ui) -> Option<String> {
        if self.choices.is_none() {
            self.choices = match self.result.try_recv() {
                Ok(Some(paths)) => Some(paths),
                Err(mpsc::TryRecvError::Empty) => { ui.label("Checking running apps..."); return None; }
                _ => Some(Vec::new()),
            };
        }
        let choices = self.choices.as_ref()?;
        if choices.is_empty() { ui.label("No accessible apps found. Choose an executable instead."); return None; }
        let mut selected = None;
        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
            for path in choices {
                ui.push_id(path, |ui| {
                    let name = path.rsplit('\\').next().unwrap_or(path);
                    if ui.selectable_label(false, name).on_hover_text(path).clicked() { selected = Some(path.clone()); }
                    ui.weak(path);
                });
            }
        });
        selected
    }
}

#[derive(Default)]
pub(crate) struct Manager {
    #[cfg(any(test, pressense_hdr_playback))]
    simulation: Option<crate::hdr_simulation_panel::Fixture>,
    #[cfg(any(test, pressense_hdr_playback))]
    simulation_events: Vec<crate::developer_event_wire::EventPayload>,
    state: Option<State>,
    cached: Option<View>,
    initialized: bool,
    authorized_entry: bool,
    nonce: Option<[u8; 16]>,
    #[cfg(feature = "developer-webhooks-transport")]
    event_sink: Option<crate::developer_live::LiveEvents>,
    generation: u64,
    review_until: Option<Instant>,
    #[cfg(pressense_hdr_playback)]
    playback_wake: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    inflight: Option<mpsc::Receiver<State>>,
    due: Option<Instant>,
    recheck_at: Option<Instant>,
    rechecks: usize,
    retained_hotkey: Option<String>,
    hotkey_topology_dirty: bool,
    selected: Option<String>,
    rule_preference: Option<Preference>,
    running_picker: Option<RunningPicker>,
    selection_error: Option<&'static str>,
}

impl Manager {
    #[cfg(feature = "developer-webhooks-transport")]
    pub(crate) fn set_events(&mut self, events: &crate::developer_live::LiveEvents) {
        if self.event_sink.is_none() { self.event_sink = Some(events.clone()); }
    }

    fn send(&mut self, ctx: &egui::Context, paths: &native::Paths, request: Request) -> bool {
        #[cfg(any(test, pressense_hdr_playback))]
        if self.simulation.is_some() {
            self.operate_fixture(request);
            return true;
        }
        if !self.authorized_entry || self.inflight.is_some() || native::simulation_active() { return false; }
        if !matches!(&request, Request::Tick) {
            let Some(next) = self.generation.checked_add(1) else { return false; };
            self.generation = next;
            if !matches!(&request, Request::Recheck) {
                self.review_until = Some(Instant::now() + Duration::from_secs(600));
            }
        }
        if matches!(&request, Request::Check | Request::CheckOne(_)) {
            self.rechecks = 0;
            self.recheck_at = None;
        }
        let mut state = self.state.take().unwrap_or_default();
        #[cfg(feature = "developer-webhooks-transport")]
        { state.event_sink = self.event_sink.as_ref().and_then(|sink| Some((sink.clone(), sink.hdr_scope()?))); }
        self.cached = Some(View::from(&state));
        let paths = paths.clone();
        let repaint = ctx.clone();
        #[cfg(pressense_hdr_playback)]
        {
            use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
            let pending = self.playback_wake.get_or_insert_with(|| Arc::new(AtomicBool::new(false))).clone();
            pending.store(false, Ordering::Release);
            let signal = repaint.clone();
            state.playback_wake = Some(Arc::new(move || {
                if !pending.swap(true, Ordering::AcqRel) { signal.request_repaint(); }
            }));
        }
        let claim = std::sync::Arc::new(std::sync::Mutex::new(Some(state)));
        let for_worker = claim.clone();
        let (sender, receiver) = mpsc::sync_channel(1);
        match std::thread::Builder::new().name("presense-hdr".into()).spawn(move || {
            let Some(mut state) = for_worker.lock().ok().and_then(|mut slot| slot.take()) else { return; };
            state.operate(&paths, request);
            let _ = sender.send(state);
            repaint.request_repaint();
        }) {
            Ok(_) => { self.inflight = Some(receiver); true }
            Err(_) => {
                self.state = claim.lock().ok().and_then(|mut slot| slot.take());
                if let Some(state) = self.state.as_mut() { state.error = Some("HDR format worker couldn't start.".into()); }
                self.cached = None;
                self.due = None;
                false
            }
        }
    }

    fn received(&mut self, state: State, now: Instant) {
        // Reserve only an already eligible binding for the same enrolled target.
        // quick_menu and quick_action still require a fresh Ready observation.
        self.retained_hotkey = self.quick_hotkey_target().filter(|&id|
            state.configuration.quick_target() == Some(id) && state.uncertain(id)).map(str::to_owned);
        let retry = state.configuration.displays.iter().any(|(id, d)| d.manage && match state.error.as_deref() {
            Some(DISCOVERY_ERROR) => true,
            None => state.uncertain(id),
            _ => false,
        });
        if !retry {
            self.rechecks = 0;
            self.recheck_at = None;
        } else if let Some(&delay) = RECHECK_SECONDS.get(self.rechecks) {
            self.recheck_at.get_or_insert(now + Duration::from_secs(delay));
        }
        self.due = state.deadline().into_iter().chain(self.recheck_at).min();
        self.state = Some(state);
        self.inflight = None;
        self.cached = None;
    }

    fn scheduled_request(&mut self, now: Instant) -> Request {
        self.due = None;
        if self.recheck_at.is_some_and(|at| at <= now) {
            self.recheck_at = None;
            self.rechecks += 1;
            Request::Recheck
        } else {
            Request::Tick
        }
    }

    pub(crate) fn hotkey_topology_changed(&mut self) {
        if self.quick_menu().is_some() { self.hotkey_topology_dirty = true; }
    }

    pub(crate) fn tick(&mut self, ctx: &egui::Context, paths: &native::Paths, enabled: bool) {
        if !self.authorized_entry { return; }
        if let Some(picker) = &self.running_picker {
            if !enabled || Instant::now() >= picker.expires { self.running_picker = None; }
            else { ctx.request_repaint_after(picker.expires.saturating_duration_since(Instant::now())); }
        }
        if enabled && !self.initialized {
            self.initialized = true;
            let mut nonce = [0u8; 16];
            if getrandom::getrandom(&mut nonce).is_ok() { self.nonce = Some(nonce); }
            match load(paths) {
                Ok((configuration, saved)) => {
                    let start = configuration.displays.values().any(|display| display.manage);
                    self.state = Some(State { loaded: true, saved, configuration, ..State::default() });
                    if start { self.send(ctx, paths, Request::Bootstrap); }
                }
                Err(_) => self.state = Some(State { error: Some(SAVE_ERROR.into()), ..State::default() }),
            }
        }
        if let Some(receiver) = &self.inflight {
            match receiver.try_recv() {
                Ok(state) => self.received(state, Instant::now()),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.inflight = None;
                    self.cached = None;
                    self.due = None;
                    self.state = Some(State { error: Some("HDR format worker stopped unexpectedly.".into()), ..State::default() });
                }
                Err(mpsc::TryRecvError::Empty) => return,
            }
        }
        if enabled && std::mem::take(&mut self.hotkey_topology_dirty) && self.quick_menu().is_some() {
            // Reuse the owner display-change notification. No polling or writes
            // just to keep hotkey eligibility and menu status current.
            self.send(ctx, paths, Request::Check);
            return;
        }
        #[cfg(pressense_hdr_playback)]
        if enabled && self.playback_wake.as_ref().is_some_and(|pending| pending.load(std::sync::atomic::Ordering::Acquire)) {
            self.send(ctx, paths, Request::Tick);
            return;
        }
        if let Some(due) = self.due {
            if !enabled { return; }
            if due <= Instant::now() {
                let request = self.scheduled_request(Instant::now());
                self.send(ctx, paths, request);
            } else {
                ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
            }
        }
    }

    pub(crate) fn finish(&mut self, paths: &native::Paths) {
        if let Some(receiver) = self.inflight.take() {
            self.state = receiver.recv().ok();
        }
        if let Some(state) = &mut self.state {
            if state.policies.values().any(Policy::has_ownership) {
                state.operate(paths, Request::Shutdown);
            }
        }
        self.due = None;
    }

    pub(crate) fn authorize_committed_entry(&mut self) { self.authorized_entry = true; }

    #[cfg(all(test, feature = "verified-app-updates"))]
    pub(crate) fn fixture_saved_management(paths: &native::Paths) {
        let mut configuration = Settings::default();
        configuration.displays.insert(r"\\?\display#fixture#ready#guid".into(), DisplaySettings { manage: true, playback: false });
        save(paths, &configuration, &None).unwrap();
    }

    #[cfg(all(test, feature = "verified-app-updates"))]
    pub(crate) fn fixture_assert_parked(&mut self, ctx: &egui::Context, paths: &native::Paths) {
        assert!(!self.authorized_entry);
        assert!(!self.send(ctx, paths, Request::Check));
        assert!(!self.initialized && self.state.is_none() && self.inflight.is_none() && self.due.is_none());
        assert!(self.quick_menu().is_none() && self.quick_hotkey_target().is_none());
    }

    #[cfg(all(test, feature = "verified-app-updates"))]
    pub(crate) fn fixture_authorized(&self) -> bool { self.authorized_entry }

    // This identity intentionally ignores a pending worker: blocking a hotkey
    // press while busy does not surrender a valid registration.
    pub(crate) fn quick_hotkey_target(&self) -> Option<&str> {
        let (configuration, displays, reasons) = self.state.as_ref()
            .map(|state| (&state.configuration, &state.displays, &state.reasons))
            .or_else(|| self.cached.as_ref().map(|state| (&state.configuration, &state.displays, &state.reasons)))?;
        let target = configuration.quick_target()?;
        (quick_hotkey_eligible(target, displays, reasons)
            || self.retained_hotkey.as_deref() == Some(target)).then_some(target)
    }

    // A busy worker can temporarily hide the menu without invalidating the
    // last verified display reading or its shortcut registration.
    pub(crate) fn quick_hotkey_readback_verified(&self) -> bool {
        let Some((configuration, displays, reasons)) = self.state.as_ref()
            .map(|state| (&state.configuration, &state.displays, &state.reasons))
            .or_else(|| self.cached.as_ref().map(|state| (&state.configuration, &state.displays, &state.reasons)))
        else { return false; };
        configuration.quick_target().is_some_and(|target| quick_hotkey_eligible(target, displays, reasons))
    }

    pub(crate) fn quick_menu(&self) -> Option<QuickMenu> {
        let (configuration, displays, reasons) = self.state.as_ref()
            .map(|state| (&state.configuration, &state.displays, &state.reasons))
            .or_else(|| self.cached.as_ref().map(|state| (&state.configuration, &state.displays, &state.reasons)))?;
        if !configuration.displays.values().any(|display| display.manage) { return None; }
        let target = configuration.quick_target();
        let info = target.and_then(|id| displays.iter().find(|item| item.key == id));
        let manual = target.and_then(|id| self.state.as_ref()?.policies.get(id)).is_some_and(Policy::manual_active);
        let busy = self.inflight.is_some() || self.hotkey_topology_dirty;
        let ready = !busy && target.is_some_and(|id| quick_hotkey_eligible(id, displays, reasons));
        let reason = if busy { "HDR is busy" }
            else if target.is_none() { "Choose a quick control display" }
            else if self.recheck_at.is_some() && !ready { "Rechecking HDR availability" }
            else if !info.is_some_and(|item| matches!(item.state, Availability::Ready(_))) { "Display unavailable. Check HDR format in Monitors." }
            else if !ready { "HDR preference is not confirmed. Check the display in Monitors." }
            else { "" };
        Some(QuickMenu { label: info.map(|info| info.label.chars().filter(|ch| !ch.is_control()).take(40).collect()).unwrap_or_default(),
            ready, follow: manual && !busy && info.is_some_and(|item| matches!(item.state, Availability::Ready(_))), reason: reason.into(), generation: self.generation })
    }

    pub(crate) fn quick_action(&mut self, ctx: &egui::Context, paths: &native::Paths, follow: bool,
        guard: Option<crate::alerts::PreviewGuard>,
    ) -> bool {
        if !self.quick_menu().is_some_and(|menu| if follow { menu.follow } else { menu.ready }) { return false; }
        let Some(target) = self.state.as_ref().and_then(|state| state.configuration.quick_target()).map(str::to_owned)
        else { return false; };
        self.send(ctx, paths, Request::Quick(target, follow, guard))
    }

    fn root_token(&self) -> Option<[u8; 16]> { self.nonce }

    fn token(&self, label: &str, index: usize, identity: &str) -> Option<String> {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(self.root_token()?);
        hasher.update(self.generation.to_le_bytes());
        hasher.update(label.as_bytes());
        hasher.update(index.to_le_bytes());
        hasher.update(identity.as_bytes());
        Some(hex::encode(&hasher.finalize()[..16]))
    }

    pub(crate) fn options(&self) -> serde_json::Value {
        let Some(state) = self.state.as_ref().filter(|_| self.inflight.is_none()) else {
            return serde_json::json!({"version":1,"availability":"unavailable","revision":null,
                "displays":[],"apps":[],"rules":[]});
        };
        let expiry = self.review_until.map_or(Duration::ZERO, |at| at.saturating_duration_since(Instant::now()));
        let revision = (expiry > Duration::ZERO).then(|| self.token("revision", 0, "")).flatten();
        let displays = state.displays.iter().filter_map(|d| self.token("display", 0, &d.key)).collect::<Vec<_>>();
        let apps = state.configuration.apps.iter().filter_map(|path| self.token("app", 0, path)).collect::<Vec<_>>();
        let rules = state.configuration.rules.iter().enumerate().filter_map(|(index, rule)| {
            Some(serde_json::json!({
                "id":self.token("rule", index, &rule.display)?,
                "app_id":self.token("app", 0, &rule.executable)?,
                "display_id":self.token("display", 0, &rule.display)?,
                "mode":rule.preference, "enabled":rule.enabled,
            }))
        }).collect::<Vec<_>>();
        serde_json::json!({"version":1,"availability":if revision.is_some() {"available"} else {"stale"},"revision":revision,"valid_for_seconds":expiry.as_secs(),"displays":displays,"apps":apps,"rules":rules,"quick_display":state.configuration.quick_target().and_then(|id| self.token("display",0,id))})
    }

    pub(crate) fn proposal(&self, change: &crate::control::HdrChange) -> Result<String, crate::control::Fault> {
        let (text, _) = self.resolve_change(change)?;
        Ok(text)
    }

    pub(crate) fn commit(
        &mut self, ctx: &egui::Context, paths: &native::Paths, change: &crate::control::HdrChange,
        expected: &str,
    ) -> Result<(), crate::control::Fault> {
        let (text, request) = self.resolve_change(change)?;
        if text != expected { return Err(crate::control::Fault::Conflict); }
        if !self.send(ctx, paths, request) { return Err(crate::control::Fault::Unavailable); }
        Ok(())
    }

    fn resolve_change(&self, change: &crate::control::HdrChange) -> Result<(String, Request), crate::control::Fault> {
        use crate::control::{hdr_change::{Direction, Format, Override}, Fault, HdrChange::*};
        if self.inflight.is_some() || !change.valid_shape()
            || self.review_until.is_none_or(|until| Instant::now() >= until) { return Err(Fault::Conflict); }
        let state = self.state.as_ref().filter(|s| s.loaded).ok_or(Fault::Unavailable)?;
        let revision = self.token("revision",0,"").ok_or(Fault::Unavailable)?;
        let exact = |value: &str| if value == revision { Ok(()) } else { Err(Fault::Conflict) };
        let display = |value: &str| state.displays.iter().find(|d| self.token("display", 0, &d.key).as_deref() == Some(value))
            .ok_or(Fault::Conflict);
        let app = |value: &str| state.configuration.apps.iter().find(|p| self.token("app",0,p).as_deref() == Some(value))
            .ok_or(Fault::Conflict);
        let rule = |value: &str| state.configuration.rules.iter().enumerate()
            .find(|(i,r)| self.token("rule", *i, &r.display).as_deref() == Some(value)).map(|(i,_)| i).ok_or(Fault::Conflict);
        let format = |value: Format| match value { Format::Hdr10 => Preference::Hdr10, Format::DolbyVision => Preference::DolbyVision };
        let mut edited = state.configuration.clone();
        let (text, operation) = match change {
            CheckDisplay { id } => {
                let chosen = display(id)?;
                return Ok((format!("Check the Windows HDR preference for {}? This does not change the display.", chosen.label), Request::CheckOne(chosen.key.clone())));
            }
            SetManaged { revision, id, enabled } => {
                exact(revision)?;
                let d = display(id)?;
                if *enabled && !state.ready(&d.key) { return Err(Fault::Unavailable); }
                edited.displays.entry(d.key.clone()).or_default().manage = *enabled;
                (format!("{} HDR format management for {}?", if *enabled {"Enable"} else {"Disable"}, d.label), Request::Configure(edited))
            }
            SetOverride { revision, id, mode } => {
                exact(revision)?;
                let d = display(id)?;
                if !state.ready(&d.key) || !state.configuration.displays.get(&d.key).is_some_and(|d| d.manage) {
                    return Err(Fault::Unavailable);
                }
                let choice = match mode { Override::FollowAutomation => None, Override::Hdr10 => Some(Preference::Hdr10), Override::DolbyVision => Some(Preference::DolbyVision) };
                (format!("{} on {}? The display may blink.", choice.map_or("Follow HDR automation", Preference::label), d.label),
                    Request::Override(d.key.clone(), choice))
            }
            ToggleOverride { revision, id } => {
                exact(revision)?;
                let d = display(id)?;
                if state.configuration.quick_target() != Some(d.key.as_str())
                    || !self.quick_menu().is_some_and(|menu| menu.ready) { return Err(Fault::Unavailable); }
                (format!("Toggle Dolby Vision for {}? The display may blink.", d.label), Request::Quick(d.key.clone(), false, None))
            }
            SetQuickDisplay { revision, id } => {
                exact(revision)?;
                if let Some(id) = id {
                    let d = display(id)?;
                    if !edited.displays.get(&d.key).is_some_and(|setting| setting.manage) { return Err(Fault::Unavailable); }
                    edited.quick_display = Some(d.key.clone());
                    (format!("Use {} as the Dolby Vision shortcut display?", d.label), Request::Configure(edited))
                } else {
                    edited.quick_display = None;
                    ("Clear the selected quick control display?".into(), Request::Configure(edited))
                }
            }
            SetPlaybackDisplay { revision, id, enabled } => {
                exact(revision)?;
                let d = display(id)?;
                if *enabled && (!cfg!(pressense_hdr_playback)
                    || !state.ready(&d.key)
                    || !edited.displays.get(&d.key).is_some_and(|target| target.manage)) { return Err(Fault::Unavailable); }
                edited.displays.entry(d.key.clone()).or_default().playback = *enabled;
                (format!("{} automatic Dolby Vision detection from compatible players for {}? Selected displays may briefly switch, and Dolby Vision may stay on until the player closes or you override it.", if *enabled {"Enable"} else {"Disable"}, d.label), Request::Configure(edited))
            }
            SetPlaybackPlayer { revision, app_id, enabled } => {
                exact(revision)?;
                let player = app(app_id)?;
                if *enabled && !cfg!(pressense_hdr_playback) { return Err(Fault::Unavailable); }
                edited.players.retain(|entry| entry != player);
                if *enabled { edited.players.push(player.clone()); }
                (format!("{} {} {} optional late display matching? Automatic detection still requires Dolby playback events.", if *enabled {"Add"} else {"Remove"}, player, if *enabled {"to"} else {"from"}), Request::Configure(edited))
            }
            AddRule { revision, app_id, display_id, mode, enabled } |
            UpdateRule { revision, app_id, display_id, mode, enabled, .. } => {
                exact(revision)?;
                let d = display(display_id)?;
                if *enabled && !state.ready(&d.key) { return Err(Fault::Unavailable); }
                let path = app(app_id)?;
                let skip = if let UpdateRule { rule_id, .. } = change { Some(rule(rule_id)?) } else { None };
                if edited.duplicate_rule(&d.key, path, skip) { return Err(Fault::Invalid); }
                let next = Rule { enabled:*enabled, executable:path.clone(), display:d.key.clone(), preference:format(*mode) };
                edited.displays.entry(d.key.clone()).or_default();
                let verb = if let UpdateRule { rule_id, .. } = change {
                    edited.rules[rule(rule_id)?] = next;
                    "Update"
                } else {
                    edited.rules.push(next);
                    "Add"
                };
                (format!("{} {} rule for {} on {}?", verb, format(*mode).label(), path, d.label), Request::Configure(edited))
            }
            MoveRule { revision, rule_id, direction } => {
                exact(revision)?;
                let index = rule(rule_id)?;
                let r = &edited.rules[index];
                let same_display = |candidate: &&Rule| candidate.display == r.display;
                let other = match direction {
                    Direction::Up => (0..index).rev().find(|&i| same_display(&&edited.rules[i])),
                    Direction::Down => ((index+1)..edited.rules.len()).find(|&i| same_display(&&edited.rules[i])),
                }.ok_or(Fault::Conflict)?;
                let text = format!("Move the rule for {} {}?", r.executable, match direction {Direction::Up=>"up",Direction::Down=>"down"});
                edited.rules.swap(index,other);
                (text, Request::Configure(edited))
            }
            RemoveRule { revision, rule_id } => {
                exact(revision)?;
                let removed = edited.rules.remove(rule(rule_id)?);
                (format!("Remove the HDR rule for {}?",removed.executable), Request::Configure(edited))
            }
        };
        if let Request::Configure(settings) = &operation {
            if !settings.validate() { return Err(Fault::Invalid); }
        }
        Ok((text, operation))
    }

    // Unlike the per-display API, the local report contains neither tokens
    // nor labels. Read the committed view, even during a pending change.
    pub(crate) fn diagnostics(&self) -> Option<crate::diagnostics::Hdr> {
        let (config, displays, reasons, source, error) = if let Some(v) = &self.cached {
            (&v.configuration, &v.displays, &v.reasons, v.playback_source, v.error.is_some())
        } else {
            let s = self.state.as_ref()?;
            #[cfg(pressense_hdr_playback)]
            let source = s.playback.source();
            #[cfg(not(pressense_hdr_playback))]
            let source = PlaybackSource::NotBuilt;
            (&s.configuration, &s.displays, &s.reasons, source, s.error.is_some())
        };
        let mut summary = crate::diagnostics::Hdr {
            pending: self.inflight.is_some(), error,
            managed: config.displays.values().filter(|d| d.manage).count(),
            playback_enabled: config.displays.values().filter(|d| d.manage && d.playback).count(),
            rules: config.rules.len(), active_rules: config.rules.iter().filter(|r| r.enabled).count(),
            optional_players: config.players.len(),
            playback_source: match source {
                PlaybackSource::NotBuilt => "not_built", PlaybackSource::Inactive => "inactive",
                PlaybackSource::Listening => "listening", PlaybackSource::PermissionDenied => "permission_denied",
                PlaybackSource::SessionBlocked => "session_blocked", PlaybackSource::Unavailable => "unavailable",
                PlaybackSource::Lost => "lost",
            },
            ..Default::default()
        };
        for d in displays {
            match d.state {
                Availability::Ready(Preference::Hdr10) => summary.hdr10 += 1,
                Availability::Ready(Preference::DolbyVision) => summary.dolby_vision += 1,
                Availability::HdrOff => summary.off += 1,
                Availability::Unsupported => summary.unsupported += 1,
                Availability::Ambiguous => summary.ambiguous += 1,
                Availability::Unavailable => summary.unavailable += 1,
            }
            match reasons.get(&d.key) {
                Some(Reason::Application) => summary.app_rule += 1,
                Some(Reason::Baseline) => summary.baseline += 1,
                Some(Reason::Manual) => summary.manual += 1,
                Some(Reason::External) => summary.external += 1,
                Some(Reason::Playback) => summary.playback_matched += 1,
                Some(Reason::PlaybackPending) => summary.playback_pending += 1,
                Some(Reason::PlaybackHeld) => summary.playback_held += 1,
                Some(Reason::WriteUnverified) => summary.unverified += 1,
                _ => {}
            }
        }
        Some(summary)
    }

    pub(crate) fn summary(&self) -> serde_json::Value {
        let state = self.state.as_ref().map(View::from);
        let view = self.cached.as_ref().or(state.as_ref());
        let pending = self.inflight.is_some();
        let displays = view.map(|v| v.displays.iter().filter_map(|d| {
            let (reason, preference) = match d.state {
                Availability::Ready(Preference::Hdr10) => (None, "hdr10"),
                Availability::Ready(Preference::DolbyVision) => (None, "dolby_vision"),
                Availability::HdrOff => (Some("hdr_off"), "unknown"),
                Availability::Unsupported => (Some("unsupported"), "unknown"),
                Availability::Ambiguous => (Some("ambiguous"), "unknown"),
                Availability::Unavailable => (Some("unavailable"), "unknown"),
            };
            let managed = v.configuration.displays.get(&d.key).is_some_and(|setting| setting.manage);
            let control = match (managed, v.reasons.get(&d.key)) {
                (false, _) => "unmanaged",
                (true, Some(Reason::Application)) => "app_rule",
                (true, Some(Reason::Manual)) => "manual",
                (true, Some(Reason::Playback)) => "playback_matched",
                (true, Some(Reason::PlaybackPending)) => "playback_pending",
                (true, Some(Reason::PlaybackHeld)) => "playback_held",
                _ => "windows",
            };
            let playback = if !cfg!(pressense_hdr_playback) { "unavailable" }
                else if !v.configuration.displays.get(&d.key).is_some_and(|target| target.playback) { "disabled" }
                else { match control {
                    "playback_pending" => "pending", "playback_matched" => "matched", "playback_held" => "held",
                    _ if v.playback_source == PlaybackSource::Listening => "waiting", _ => "unavailable",
                }};
            Some(serde_json::json!({"id":self.token("display",0,&d.key)?, "managed": managed, "preference": preference,
                "control":control, "playback":playback, "reason":reason}))
        }).collect::<Vec<_>>()).unwrap_or_default();
        let available = displays.iter().any(|d| d["preference"] != "unknown");
        let source = view.map_or(if cfg!(pressense_hdr_playback) { PlaybackSource::Inactive }
            else { PlaybackSource::NotBuilt }, |v| v.playback_source);
        serde_json::json!({"version":1,"availability": if available {"available"} else if view.is_some_and(|v| !v.displays.is_empty()) {"unavailable"} else {"unchecked"},
            "pending": pending, "managed": displays.iter().any(|d| d["managed"] == true),
            "playback_matching": if source == PlaybackSource::Listening {"available"} else {"unavailable"},
            "playback_source": source, "displays": displays})
    }

    #[cfg(any(test, pressense_hdr_playback))]
    fn operate_fixture(&mut self, request: Request) {
        let Some(fixture) = self.simulation.as_mut() else { return; };
        let state = self.state.get_or_insert_with(State::default);
        state.loaded = true;
        state.displays = fixture.inspect();
        match request {
            Request::Check | Request::Recheck | Request::CheckOne(_) => return,
            Request::Configure(next) if next.validate() => state.configuration = next,
            Request::Configure(_) => return,
            Request::Override(id, mode) => {
                if !state.configuration.displays.get(&id).is_some_and(|entry| entry.manage) || !state.ready(&id) { return; }
                let policy = state.policies.entry(id).or_default();
                match mode { Some(mode) => policy.manual(mode), None => policy.follow() }
            }
            Request::Shutdown => {
                for entry in state.configuration.displays.values_mut() { entry.manage = false; }
            }
            Request::Quick(id, follow, _) => {
                if state.configuration.quick_target() != Some(id.as_str()) || !state.ready(&id) { return; }
                let policy = state.policies.entry(id.clone()).or_default();
                if follow { policy.follow(); }
                else { state.reasons.insert(id, policy.toggle_manual(state.configuration.quick_target().unwrap_or_default(), fixture)); }
            }
            Request::Tick | Request::Bootstrap => {}
        }
        let ids = state.configuration.displays.keys().cloned().collect::<Vec<_>>();
        let active = fixture.running().clone();
        fixture.set_targets(ids.iter().filter_map(|id| {
            let setting = state.configuration.displays.get(id)?;
            (setting.manage && setting.playback && state.ready(id))
                .then_some(id.as_str())
        }));
        for id in ids {
            let setting = &state.configuration.displays[&id];
            let content = fixture.content(&id);
            let reason = state.policies.entry(id.clone()).or_default().reconcile(
                &id, setting.manage, &state.configuration.rules, Some(&active), setting.playback, content, fixture,
            );
            state.reasons.insert(id, reason);
        }
        state.displays = fixture.inspect();
        #[cfg(any(test, feature = "developer-webhooks-transport"))]
        {
            self.simulation_events.extend(fixture.take_events());
            let excess = self.simulation_events.len().saturating_sub(8);
            self.simulation_events.drain(..excess);
        }
    }

    pub(crate) fn preview(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, paths: &native::Paths) {
        #[cfg(any(test, pressense_hdr_playback))]
        {
            if self.simulation.is_none() {
                self.simulation = Some(crate::hdr_simulation_panel::Fixture::default());
                self.operate_fixture(Request::Bootstrap);
            }
            ui.label("Simulated displays and playback. No real writes, trace, or webhooks.");
            let app = if let Some(fixture) = self.simulation.as_mut() {
                let app = fixture.picked_app();
                if fixture.controls(ui) { self.operate_fixture(Request::Tick); }
                Some(app)
            } else { None };
            self.view(ui, ctx, paths, move || app);
            #[cfg(any(test, feature = "developer-webhooks-transport"))]
            ui.collapsing("Simulated developer events", |ui| {
                if self.simulation_events.is_empty() { ui.label("No preference transitions."); }
                for (i, payload) in self.simulation_events.iter().copied().enumerate() {
                    use crate::developer_event_wire::Event;
                    let data = crate::developer_event_store::payload(Event {
                        stream_epoch:1, sequence:i as u64 + 1, monotonic_ms:0, dropped:0, payload,
                    });
                    if let Some(event) = data["event"].as_str() { ui.label(event); }
                }
            });
        }
        #[cfg(not(any(test, pressense_hdr_playback)))]
        { let _ = (ctx, paths); ui.label("The HDR format simulator is unavailable in this build."); }
    }

    pub(crate) fn view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, paths: &native::Paths, pick: impl FnOnce() -> Option<String>) {
        ui.strong("HDR format");
        #[cfg(any(test, pressense_hdr_playback))]
        let simulated = self.simulation.is_some();
        #[cfg(not(any(test, pressense_hdr_playback)))]
        let simulated = false;
        if !self.authorized_entry && !simulated {
            ui.label("HDR format management is unavailable until this desktop is ready.");
            return;
        }
        ui.label("Changes the preference in Windows. The display may blink briefly.");
        // Keep the same button and focus target while the worker owns the display.
        // A disabled egui widget surrenders keyboard focus on every automatic check.
        let checking = self.inflight.is_some();
        let check = ui.horizontal(|ui| {
            let button = egui::Button::new("Check display");
            if checking {
                const STATUS: &str = "Checking HDR format...";
                let response = ui.add(button.sense(egui::Sense::focusable_noninteractive()));
                ctx.accesskit_node_builder(response.id, |node| {
                    node.set_disabled();
                    node.set_busy();
                    node.set_description(STATUS);
                });
                ui.add(egui::Label::new(STATUS).selectable(false).truncate());
                false
            } else {
                ui.add(button).clicked()
            }
        }).inner;
        if check { self.send(ctx, paths, Request::Check); }
        // Keep rendering the last observation on the dispatch frame and throughout
        // refresh. Only a live, ready display can accept a new change.
        let pending = self.inflight.is_some();
        let fresh = self.state.as_ref().map(View::from);
        let Some(state) = self.cached.as_ref().or(fresh.as_ref()) else {
            ui.label("Check which displays support changing the Windows HDR format preference.");
            return;
        };
        if self.recheck_at.is_some() { ui.label("Rechecking HDR availability. Your settings are saved."); }
        else if let Some(error) = &state.error { ui.label(error); }
        if state.displays.is_empty() { return; }
        if self.selected.as_ref().is_none_or(|id| !state.configuration.displays.contains_key(id)
            && !state.displays.iter().any(|d| d.key == *id)) {
            self.selected = state.displays.first().map(|d| d.key.clone());
        }
        fn display_label(detail: &DisplayInfo) -> &str { if detail.label.is_empty() { "Unnamed display" } else { &detail.label } }
        let selected_name = state.displays.iter().find(|d| self.selected.as_ref() == Some(&d.key))
            .map(|d| display_label(d).to_owned()).unwrap_or_else(|| "Selected display disconnected".into());
        egui::ComboBox::from_label("HDR display").selected_text(selected_name).show_ui(ui, |ui| {
            for (index, d) in state.displays.iter().enumerate() {
                ui.selectable_value(&mut self.selected, Some(d.key.clone()), format!("{} ({})", display_label(d), index + 1));
            }
        });
        let Some(id) = self.selected.as_deref() else { return; };
        if self.running_picker.as_ref().is_some_and(|picker| picker.display != id || simulated) {
            self.running_picker = None;
        }
        let Some(info) = state.displays.iter().find(|d| d.key == id) else { return; };
        let enrolled = state.configuration.displays.get(id).cloned().unwrap_or_default();
        let observed_ready = match info.state {
            Availability::Ready(value) => { ui.label(format!("{} preference", value.label())); true }
            Availability::Unavailable => { ui.label("Windows could not verify this display."); false }
            Availability::HdrOff => { ui.label("HDR is off. Enable HDR in Windows, then check the display."); false }
            Availability::Unsupported => { ui.label("Windows or this display doesn't expose a supported HDR format preference."); false }
            Availability::Ambiguous => { ui.label("Windows reported this display more than once. No changes are safe."); false }
        };
        let ready = observed_ready && !pending;
        if let Some(reason) = state.reasons.get(id) { ui.label(reason.label()); }
        let mut next = state.configuration.clone();
        let mut changed = false;
        let mut manage = enrolled.manage;
        if ui.add_enabled(!pending && (ready || manage), egui::Checkbox::new(&mut manage, "Manage HDR format on this display")).changed() {
            next.displays.entry(id.to_owned()).or_default().manage = manage;
            changed = true;
        }
        let mut request = None;
        let mut pick = Some(pick);
        if enrolled.manage {
            ui.add_enabled_ui(ready, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Follow automation").clicked() { request = Some(Request::Override(id.to_owned(), None)); }
                    if ui.button("HDR10").clicked() { request = Some(Request::Override(id.to_owned(), Some(Preference::Hdr10))); }
                    if ui.button("Dolby Vision").clicked() { request = Some(Request::Override(id.to_owned(), Some(Preference::DolbyVision))); }
                });
            });
            #[cfg(not(pressense_hdr_playback))]
            ui.label("This build does not include playback matching. Use the Windows release or an app rule.");
            #[cfg(pressense_hdr_playback)]
            crate::app::settings_view::counted_header(ui, "Best-effort Dolby Vision playback (Experimental)",
                state.configuration.players.len()).show(ui, |ui| {
                ui.label("Automatically detects supported Windows Media Foundation players. No player list is required.");
                ui.label("Your selected displays may briefly switch before Windows identifies the playback display.");
                ui.label("If Windows can't tell which stream ended, Dolby Vision may stay on until you close the player or override it.");
                if !simulated && enrolled.playback && observed_ready {
                    match state.playback_source {
                        PlaybackSource::PermissionDenied => { ui.label("Windows denied access to Dolby playback events. Use an app rule or choose a format manually."); }
                        PlaybackSource::SessionBlocked => { ui.label("Playback detection needs the local unlocked desktop. Turn matching off and back on when you return."); }
                        PlaybackSource::Unavailable | PlaybackSource::Lost => { ui.label("Dolby playback events are unavailable. Turn matching off and back on to retry, or use an app rule."); }
                        PlaybackSource::Inactive | PlaybackSource::NotBuilt => { ui.label("Playback detection is inactive. Check the display, then turn matching off and back on."); }
                        PlaybackSource::Listening if !matches!(state.reasons.get(id), Some(Reason::Playback | Reason::PlaybackPending | Reason::PlaybackHeld)) => {
                            ui.label("Listening for Dolby Vision events from compatible players.");
                        }
                        _ => {}
                    }
                }
                let mut playback = enrolled.playback;
                if ui.add_enabled(!pending && (ready || playback),
                    egui::Checkbox::new(&mut playback, "Match playback on this display")).changed() {
                    next.displays.entry(id.to_owned()).or_default().playback = playback;
                    changed = true;
                }
                ui.label("If Windows reports the display late, you can add that player here. This cannot enable detection in an unsupported player.");
                if ui.add_enabled(!pending && next.players.len() < 16, egui::Button::new("Choose supported player executable...")).clicked() {
                    if let Some(player) = pick.take().and_then(|choose| choose()) {
                        self.selection_error = next.select_executable(id, player, None).err();
                        changed |= self.selection_error.is_none();
                    }
                }
                let mut remove = None;
                for (index, player) in next.players.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(player.rsplit('\\').next().unwrap_or(player)).on_hover_text(player);
                        if ui.add_enabled(!pending, egui::Button::new("Remove player")).clicked() { remove = Some(index); }
                    });
                }
                if let Some(index) = remove { next.players.remove(index); changed = true; }
            });
        }
        if state.configuration.displays.values().any(|display| display.manage) {
            let selected = state.configuration.quick_target()
                .and_then(|id| state.displays.iter().find(|d| d.key == id))
                .map(display_label).unwrap_or("Choose a managed display");
            egui::ComboBox::from_label("Quick control display").selected_text(selected).show_ui(ui, |ui| {
                changed |= ui.selectable_value(&mut next.quick_display, None, "Automatic (one managed display)").changed();
                for output in state.displays.iter().filter(|d| state.configuration.displays.get(&d.key).is_some_and(|display| display.manage)) {
                    changed |= ui.selectable_value(&mut next.quick_display, Some(output.key.clone()), display_label(output)).changed();
                }
            });
        }
        // The cached snapshot remains authoritative until the owner confirms a save.
        let saved_rules = state.configuration.rules.iter().filter(|rule| rule.display == id).count();
        crate::app::settings_view::counted_header(ui, "App rules", saved_rules).id_salt("hdr-app-rules").show(ui, |ui| {
            if pending { ui.disable(); }
            ui.label("Checks running apps every five seconds, even in the background or with radar paused. First match wins.");
            if saved_rules == 0 {
                ui.label("No app rules for this display yet.");
            } else if !enrolled.manage {
                ui.label("Rules are saved but inactive. Enable Manage HDR format on this display.");
            } else if observed_ready && next.rules.iter().any(|r| r.enabled && r.display == id) {
                match state.reasons.get(id) {
                    Some(Reason::Baseline) => { ui.label("No matching process. Check the executable path or select a running app."); }
                    Some(Reason::Unknown) => { ui.label("Waiting for a verified app or playback reading. Check the app path and local session."); }
                    _ => {}
                }
            }
            let mut swap = None;
            let mut remove = None;
            let indices = next.rules.iter().enumerate().filter(|(_, r)| r.display == id)
                .map(|(i, _)| i).collect::<Vec<_>>();
            for (row, &i) in indices.iter().enumerate() {
                let r = &mut next.rules[i];
                ui.push_id(i, |ui| {
                    changed |= ui.checkbox(&mut r.enabled, "Enable rule").changed();
                    let name = r.executable.rsplit('\\').next().unwrap_or(&r.executable);
                    ui.label(name).on_hover_text(&r.executable);
                    egui::ComboBox::from_label("Preferred format").selected_text(r.preference.label()).show_ui(ui, |ui| {
                        changed |= ui.selectable_value(&mut r.preference, Preference::Hdr10, "HDR10").changed();
                        changed |= ui.selectable_value(&mut r.preference, Preference::DolbyVision, "Dolby Vision").changed();
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(row > 0, egui::Button::new("Move up")).clicked() { swap = Some((i, indices[row-1])); }
                        if ui.add_enabled(row+1 < indices.len(), egui::Button::new("Move down")).clicked() { swap = Some((i, indices[row+1])); }
                        if ui.button("Remove").clicked() { remove = Some(i); }
                    });
                });
            }
            if let Some((a,b)) = swap { next.rules.swap(a,b); changed = true; }
            if let Some(index) = remove { next.rules.remove(index); changed = true; }
            let chosen = self.rule_preference.get_or_insert(Preference::Hdr10);
            egui::ComboBox::from_label("New rule format").selected_text(chosen.label()).show_ui(ui, |ui| {
                ui.selectable_value(chosen, Preference::Hdr10, "HDR10");
                ui.selectable_value(chosen, Preference::DolbyVision, "Dolby Vision");
            });
            let can_add = ready && next.rules.len() < MAX_RULES;
            let mut selected = None;
            if !simulated && ui.add_enabled(can_add && self.running_picker.is_none(), egui::Button::new("Choose running app")).clicked() {
                self.running_picker = RunningPicker::start(id, ctx.clone());
                self.selection_error = self.running_picker.is_none().then_some("Could not list running apps. Choose an executable instead.");
            }
            if let Some(picker) = &mut self.running_picker {
                selected = ui.add_enabled_ui(can_add, |ui| picker.show(ui)).inner;
                if selected.is_some() || ui.button("Close app list").clicked() { self.running_picker = None; }
            }
            if ui.add_enabled(can_add, egui::Button::new("Choose app executable...")).clicked() {
                self.running_picker = None;
                selected = pick.take().and_then(|choose| choose());
            }
            if let Some(executable) = selected {
                self.selection_error = next.select_executable(id, executable, Some(*chosen)).err();
                changed |= self.selection_error.is_none();
            }
        });
        if let Some(error) = self.selection_error { ui.label(error); }
        if changed { request = Some(Request::Configure(next)); }
        if let Some(request) = request { self.send(ctx, paths, request); }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(pressense_hdr_playback)]
    #[test]
    fn hdr_enrollment_requires_a_checked_managed_display_but_no_player() {
        use crate::control::{Fault, HdrChange};
        let mut owner = Manager {
            simulation: Some(crate::hdr_simulation_panel::Fixture::default()),
            review_until: Some(Instant::now() + Duration::from_secs(60)),
            nonce: Some([7;16]), ..Manager::default()
        };
        owner.operate_fixture(Request::Bootstrap);
        let key = owner.state.as_ref().unwrap().displays[0].key.clone();
        let edit = HdrChange::SetPlaybackDisplay {
            id: owner.token("display", 0, &key).unwrap(),
            revision: owner.token("revision", 0, "").unwrap(), enabled: true,
        };
        assert!(matches!(owner.resolve_change(&edit), Err(Fault::Unavailable)));
        let state = owner.state.as_mut().unwrap();
        state.configuration.displays.insert(key.clone(), DisplaySettings { manage: true, playback: false });
        let (_, Request::Configure(next)) = owner.resolve_change(&edit).unwrap() else { panic!() };
        assert!(next.displays[&key].playback && next.players.is_empty());
        let mut saved = State { configuration: next, ..State::default() };
        assert!(saved.deadline().is_none());
        saved.displays = owner.simulation.as_ref().unwrap().inspect();
        assert!(saved.deadline().is_some());
        let state = owner.state.as_mut().unwrap();
        assert!(!state.configuration.displays[&key].playback);
        state.displays[0].state = Availability::HdrOff;
        assert!(matches!(owner.resolve_change(&edit), Err(Fault::Unavailable)));
    }

    #[test]
    fn app_rules_disclosures_are_independent_across_pages() {
        use egui::accesskit::{Action, ActionRequest};
        let temp = tempfile::tempdir().unwrap();
        let paths = native::Paths::new(temp.path().join("unused"), temp.path().join("profile"), true);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.style_mut(|s| s.animation_time = 0.);
        let mut hdr = Manager::default();
        hdr.simulation = Some(crate::hdr_simulation_panel::Fixture::default());
        hdr.operate_fixture(Request::Bootstrap);
        let mut oled = crate::oled::Controller::default();
        let mut draw = |show_hdr: bool, events| {
            let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO, egui::vec2(720., 1800.))), ..Default::default() };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if show_hdr { hdr.view(ui, ctx, &paths, || None); }
                    else { oled.panel(ui, &paths, &[], &Default::default(), false); }
                });
            });
            let tree = out.platform_output.accesskit_update.unwrap();
            let id = tree.nodes.iter().find(|(_, n)| n.label() == Some("App rules (0)")).unwrap().0;
            let body = if show_hdr { "Checks running apps" } else { "Off wins." };
            let open = out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
                if t.galley.text().starts_with(body)));
            (id, open)
        };
        for page in [false, true] {
            let (id, open) = draw(page, vec![]);
            assert!(!open);
            draw(page, vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Focus, target: id, data: None })]);
            let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None,
                pressed, repeat: false, modifiers: egui::Modifiers::NONE };
            assert!(draw(page, vec![enter(true)]).1);
            assert!(!draw(!page, vec![enter(false)]).1);
            assert_eq!(draw(page, vec![]), (id, true));
            draw(page, vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Focus, target: id, data: None })]);
            assert!(!draw(page, vec![enter(true)]).1);
            draw(page, vec![enter(false)]);
        }
        assert!(!paths.root.exists());
    }

    #[test]
    fn configured_count_uses_committed_hdr_scope_and_keeps_disclosure_focus() {
        use egui::accesskit::{Action, ActionRequest};
        let temp = tempfile::tempdir().unwrap();
        let paths = native::Paths::new(temp.path().join("unused"), temp.path().join("profile"), true);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.style_mut(|s| s.animation_time = 0.);
        let mut manager = Manager::default();
        manager.simulation = Some(crate::hdr_simulation_panel::Fixture::default());
        manager.operate_fixture(Request::Bootstrap);
        let state = manager.state.as_mut().unwrap();
        let a = state.displays[0].key.clone();
        let b = state.displays[1].key.clone();
        let settings = &mut state.configuration;
        settings.displays.insert(a.clone(), DisplaySettings { manage: true, playback: false });
        let player = r"C:\PresSenseFixtures\Player.exe";
        settings.select_executable(&a, player.into(), None).unwrap();
        for display in [&a, &b] {
            settings.select_executable(display, player.into(), Some(Preference::Hdr10)).unwrap();
        }
        settings.rules[0].enabled = false;
        let summary = manager.diagnostics().unwrap();
        assert_eq!((summary.rules, summary.active_rules, summary.optional_players), (2, 1, 1));
        let draw = |m: &mut Manager, events, count, open| {
            let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO, egui::vec2(275., 1500.))), ..Default::default() };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| m.view(ui, ctx, &paths, || None));
            });
            let tree = out.platform_output.accesskit_update.unwrap();
            let title = format!("App rules ({count})");
            let id = tree.nodes.iter().find(|(_, n)| n.label() == Some(title.as_str())).unwrap().0;
            assert_eq!(out.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t)
                if t.galley.text().starts_with("Checks running apps"))), open);
            let inactive = out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
                if t.galley.text().starts_with("Rules are saved but inactive")));
            assert_eq!(inactive, open && count > 0 && m.selected.as_ref() != Some(&a));
            assert_eq!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
                if t.galley.text() == "No app rules for this display yet.")), open && count == 0);
            #[cfg(pressense_hdr_playback)]
            if m.selected.as_ref() == Some(&a) {
                let (_, players) = tree.nodes.iter().find(|(_, n)| n.label() ==
                    Some("Best-effort Dolby Vision playback (Experimental) (1)")).unwrap();
                assert!(players.bounds().unwrap().x1 <= 275.);
            }
            (id, tree.focus)
        };
        let (id, _) = draw(&mut manager, vec![], 1, false);
        let focus = egui::Event::AccessKitActionRequest(ActionRequest { action: Action::Focus, target: id, data: None });
        assert_eq!(draw(&mut manager, vec![focus], 1, false), (id, id));
        let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None,
            pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        assert_eq!(draw(&mut manager, vec![enter(true)], 1, true), (id, id));
        let mut state = manager.state.take().unwrap();
        manager.cached = Some(View::from(&state));
        let (_tx, rx) = mpsc::sync_channel(1);
        manager.inflight = Some(rx);
        state.configuration.select_executable(&a, r"C:\PresSenseFixtures\Editor.exe".into(), Some(Preference::Hdr10)).unwrap();
        assert_eq!(draw(&mut manager, vec![enter(false)], 1, true), (id, id));
        manager.inflight = None;
        manager.cached = None;
        manager.state = Some(state);
        assert_eq!(draw(&mut manager, vec![], 2, true), (id, id));
        manager.selected = Some(b);
        assert_eq!(draw(&mut manager, vec![], 1, true), (id, id));
        let state = manager.state.as_mut().unwrap();
        state.displays[1].state = Availability::Unavailable;
        state.configuration.rules.retain(|r| r.display == a);
        assert_eq!(draw(&mut manager, vec![], 0, true), (id, id));
        assert!(!paths.root.exists());
    }

    #[test]
    fn hdr_refresh_keeps_the_check_row_and_keyboard_focus_in_place() {
        use egui::accesskit::{Action, ActionRequest, Role};
        let temp = tempfile::tempdir().unwrap();
        let paths = native::Paths::new(temp.path().join("unused"), temp.path().to_owned(), true);
        for width in [275.0, 720.0] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut manager = Manager::default();
            manager.simulation = Some(crate::hdr_simulation_panel::Fixture::default());
            manager.operate_fixture(Request::Bootstrap);
            let draw = |m: &mut Manager, events| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 800.0))),
                    events, ..Default::default()
                };
                let output = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| m.view(ui, ctx, &paths, || None));
                });
                let tree = output.platform_output.accesskit_update.unwrap();
                let (id, button) = tree.nodes.iter().find(|(_, node)| node.role() == Role::Button
                    && node.label() == Some("Check display")).unwrap();
                let status = output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
                    if t.galley.text() == concat!("Checking HDR ", "format...")));
                let below = tree.nodes.iter().find(|(_, node)|
                    node.label() == Some("Manage HDR format on this display")).unwrap().1.bounds().unwrap();
                let busy = m.inflight.is_some();
                assert_eq!(status, busy);
                assert_eq!(button.is_disabled(), busy);
                assert_eq!(button.is_busy(), busy);
                assert_eq!(button.supports_action(Action::Click), !busy);
                assert!(button.supports_action(Action::Focus));
                ((*id, button.bounds().unwrap(), below), tree.focus)
            };
            let (resting, _) = draw(&mut manager, vec![]);
            let focus = egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Focus, target: resting.0, data: None,
            });
            assert_eq!(draw(&mut manager, vec![focus]), (resting, resting.0));
            let state = manager.state.take().unwrap();
            manager.cached = Some(View::from(&state));
            let (_tx, rx) = mpsc::sync_channel(1);
            manager.inflight = Some(rx);
            let enter = |pressed| egui::Event::Key {
                key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE,
            };
            assert_eq!(draw(&mut manager, vec![enter(true)]), (resting, resting.0));
            assert!(manager.state.is_none(), "Enter cannot dispatch during refresh");
            manager.inflight = None;
            manager.cached = None;
            manager.state = Some(state);
            assert_eq!(draw(&mut manager, vec![enter(false)]), (resting, resting.0));
            manager.state.as_mut().unwrap().displays[0].label.clear();
            assert_eq!(draw(&mut manager, vec![enter(true)]), (resting, resting.0));
            assert_eq!(manager.state.as_ref().unwrap().displays[0].label, "Fixture OLED A");
        }
    }

    #[test]
    fn hdr_default_enabled_first_save_and_reload_match_an_already_running_app() {
        use crate::{developer_event_wire::{EventPayload, HdrTrigger}, hdr_simulation_panel::Fixture};
        for (initial, desired) in [(Preference::Hdr10, Preference::DolbyVision), (Preference::DolbyVision, Preference::Hdr10)] {
            for background in [false, true] {
                let temp = tempfile::tempdir().unwrap();
                let paths = native::Paths::new(temp.path().join("unused"), temp.path().to_owned(), true);
                let fixture = Fixture::already_running(background, initial);
                let display = fixture.inspect()[0].key.clone();
                let path = fixture.picked_app();
                let mut settings = Settings::default();
                settings.displays.insert(display.clone(), DisplaySettings { manage: true, playback: false });
                let saved = save(&paths, &settings, &None).unwrap();
                settings.select_executable(&display, path.clone(), Some(desired)).unwrap();
                let bytes = save(&paths, &settings, &Some(saved)).unwrap();
                let (reopened, retained) = load(&paths).unwrap();
                assert_eq!(retained, Some(bytes));
                assert_eq!(reopened.rules, [Rule { enabled: true, display: display.clone(), executable: path,
                    preference: desired }]);
                for reload in [false, true] {
                    let mut owner = Manager {
                        simulation: Some(Fixture::already_running(background, initial)),
                        ..Manager::default()
                    };
                    if reload {
                        owner.state = Some(State { configuration: reopened.clone(), loaded: true, ..State::default() });
                        owner.operate_fixture(Request::Bootstrap);
                    } else {
                        owner.operate_fixture(Request::Configure(settings.clone()));
                    }
                    let state = owner.state.as_ref().unwrap();
                    assert!(state.deadline().is_some());
                    assert_eq!(state.reasons.get(&display), Some(&Reason::Application));
                    assert_eq!(state.displays[0].state, Availability::Ready(desired));
                    assert!(matches!(owner.simulation_events.as_slice(), [
                        EventPayload::HdrPreference { verified: false, trigger: HdrTrigger::AppRule, .. },
                        EventPayload::HdrPreference { verified: true, trigger: HdrTrigger::AppRule, .. },
                    ]));
                    owner.operate_fixture(Request::Tick);
                    assert_eq!(owner.simulation_events.len(), 2);
                }
            }
        }
    }

    #[test]
    fn hdr_picker_preserves_full_paths_and_avoids_shadow_rules() {
        let mut settings = Settings::default();
        let a = r"\\?\display#fixture#one";
        let b = r"\\?\display#fixture#two";
        let first = r"C:\Apps\Player.exe";
        assert!(settings.select_executable(a, "Player.exe".into(), Some(Preference::Hdr10)).is_err());
        assert!(settings.apps.is_empty() && settings.rules.is_empty());
        settings.select_executable(a, first.into(), Some(Preference::Hdr10)).unwrap();
        assert!(settings.select_executable(a, r"c:\apps\PLAYER.exe".into(), Some(Preference::DolbyVision)).is_err());
        settings.select_executable(b, r"C:\APPS\player.exe".into(), Some(Preference::DolbyVision)).unwrap();
        settings.select_executable(a, r"D:\Apps\Player.exe".into(), Some(Preference::DolbyVision)).unwrap();
        assert_eq!(settings.rules.len(), 3);
        assert_eq!(settings.rules[1].executable, first);
        assert_eq!(settings.apps.len(), 2);
        assert!(settings.players.is_empty() && settings.displays.values().all(|d| !d.manage && !d.playback));
        assert!(settings.validate());
        let temp = tempfile::tempdir().unwrap();
        let paths = native::Paths::new(temp.path().join("unused"), temp.path().to_owned(), true);
        save(&paths, &settings, &None).unwrap();
        assert_eq!(load(&paths).unwrap().0.rules, settings.rules);
    }

    #[test]
    fn settings_are_versioned_bounded_and_require_executable_and_monitor_identity() {
        let id = r"\\?\display#sample#output#guid".to_owned();
        let mut settings = Settings::default();
        assert!(settings.validate());
        settings.displays.insert(id.clone(), DisplaySettings { manage: true, playback: false });
        settings.rules.push(Rule { enabled: true, executable: "app.exe".to_owned(),
            display: id, preference: Preference::Hdr10 });
        assert!(!settings.validate());
        settings.rules[0].executable = r"C:\Apps\app.exe".to_owned();
        assert!(settings.validate());
        settings.version = 2;
        assert!(!settings.validate());
        settings.version = 1;
        settings.rules = vec![settings.rules[0].clone(); MAX_RULES + 1];
        assert!(!settings.validate());
    }

    #[test]
    fn status_is_read_only_and_omits_display_and_executable_identifiers() {
        let mut manager = Manager::default();
        assert_eq!(manager.summary()["playback_matching"], "unavailable");
        assert_eq!(manager.summary()["availability"], "unchecked");
        manager.nonce = Some([1; 16]);
        let id = r"\\?\display#private#output#guid".to_owned();
        let mut state = State::default();
        state.displays.push(DisplayInfo { key: id.clone(), label: "Private name".into(),
            state: Availability::Ready(Preference::Hdr10) });
        state.configuration.displays.insert(id.clone(), DisplaySettings { manage: true, playback: false });
        state.configuration.rules.push(Rule { enabled: true, executable: r"C:\Apps\private.exe".into(),
            display: id, preference: Preference::Hdr10 });
        manager.state = Some(state);
        let result = manager.summary();
        let shared = serde_json::to_value(manager.diagnostics().unwrap()).unwrap();
        assert_eq!(shared["managed"], 1);
        assert_eq!(shared["playback_enabled"], 0);
        assert_eq!(shared["rules"], 1);
        assert_eq!(shared["hdr10"], 1);
        assert!(!shared.to_string().to_lowercase().contains("private"));
        assert_eq!(result["displays"][0]["preference"], "hdr10");
        assert_eq!(result["displays"][0]["managed"], true);
        assert!(!result.to_string().contains("private"));
        assert!(!result.to_string().contains("Private"));
        assert!(manager.due.is_none() && manager.inflight.is_none());
    }

    #[test]
    fn armed_without_eligible_running_app_rules_has_no_census_schedule() {
        let id = r"\\?\display#sample#output#guid".to_owned();
        let mut state = State::default();
        state.configuration.displays.insert(id.clone(), DisplaySettings { manage: true, playback: false });
        state.displays.push(DisplayInfo { key: id.clone(), label: "Test display".into(), state: Availability::Ready(Preference::Hdr10) });
        assert!(!state.tick_needed());
        state.configuration.rules.push(Rule { enabled: true, executable: r"C:\Apps\example.exe".into(),
            display: id.clone(), preference: Preference::DolbyVision });
        assert!(state.tick_needed());
        assert!(state.deadline().is_some());
        state.displays[0].state = Availability::Unavailable;
        assert!(!state.tick_needed());
        assert!(state.deadline().is_none());
        state.displays[0].state = Availability::Ready(Preference::Hdr10);
        assert!(state.deadline().is_some());
        state.configuration.displays.get_mut(&id).unwrap().manage = false;
        assert!(!state.tick_needed());
        assert!(state.deadline().is_none());
    }
}

#[test]
fn hdr_profile_roundtrip_refuses_stale_write_and_replaces_under_authority() {
    let temp = tempfile::tempdir().unwrap();
    let paths = native::Paths::new(temp.path().join("unused"), temp.path().to_owned(), true);
    let (mut config, original) = load(&paths).unwrap();
    assert!(original.is_none());
    let id = r"\\?\display#fixture#output#guid".to_owned();
    config.displays.insert(id.clone(), DisplaySettings { manage: true, playback: false });
    let first = save(&paths, &config, &original).unwrap();
    assert!(load(&paths).unwrap().0.displays[&id].manage);
    config.displays.get_mut(&id).unwrap().manage = false;
    assert!(save(&paths, &config, &original).is_err());
    assert!(load(&paths).unwrap().0.displays[&id].manage);
    save(&paths, &config, &Some(first)).unwrap();
    assert!(!load(&paths).unwrap().0.displays[&id].manage);
}

#[test]
fn hdr_corrupt_future_sidecar_never_repairs_or_starts_without_explicit_recovery() {
    let temp = tempfile::tempdir().unwrap();
    let paths = native::Paths::new(temp.path().join("unused"), temp.path().to_owned(), true);
    let original = br#"{"version":88,"displays":{},"apps":[],"players":[],"rules":[]}"#;
    std::fs::write(paths.root.join(NAME), original).unwrap();
    let ctx = eframe::egui::Context::default();
    let mut manager=Manager::default();
    manager.authorize_committed_entry();
    manager.tick(&ctx,&paths,true);
    assert!(manager.state.as_ref().unwrap().configuration.displays.is_empty());
    assert!(manager.state.as_ref().unwrap().error.is_some());
    assert!(manager.inflight.is_none() && manager.due.is_none());
    assert_eq!(std::fs::read(paths.root.join(NAME)).unwrap(),original);
}

#[test]
fn hdr_unrelated_profile_writes_and_staged_failure_leave_the_opaque_bytes_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let paths = native::Paths::new(temp.path().join("unused"), temp.path().to_owned(), true);
    let persisted = br#"{"version":1,"displays":{},"apps":[],"players":[],"rules":[]}"#;
    std::fs::write(paths.root.join(NAME),persisted).unwrap();
    let staged = native::stage_file(&paths.root.join(NAME), b"not committed").unwrap();
    drop(staged);
    native::stage_file(&paths.profile,b"unrelated profile").unwrap().commit().unwrap();
    native::stage_file(&paths.prefs,b"{}").unwrap().commit().unwrap();
    assert_eq!(std::fs::read(paths.root.join(NAME)).unwrap(),persisted);
    let backup=tempfile::tempdir().unwrap();
    let backup=native::Paths::new(backup.path().join("unused"),backup.path().to_owned(),true);
    std::fs::copy(paths.root.join(NAME),backup.root.join(NAME)).unwrap();
    assert_eq!(load(&backup).unwrap().1.unwrap(),persisted);
}

#[test]
fn hdr_simulation_preview_does_not_arm_or_own_the_writer() {
    let ctx=eframe::egui::Context::default();
    let mut manager=Manager::default();
    let temp=tempfile::tempdir().unwrap();
    let paths=native::Paths::new(temp.path().join("unused"), temp.path().to_owned(), true);
    let _=ctx.run(egui::RawInput::default(),|ctx| {
        egui::CentralPanel::default().show(ctx, |ui| manager.preview(ui,ctx,&paths));
    });
    assert!(manager.state.as_ref().is_some_and(|s| s.writer.is_none() && s.census.is_none()));
    assert!(manager.inflight.is_none() && manager.due.is_none());
    assert!(!paths.root.join(NAME).exists());
}

#[test]
fn hdr_pre_ready_cannot_load_saved_management_or_start_hardware_work() {
    let temp = tempfile::tempdir().unwrap();
    let paths = native::Paths::new(temp.path().join("unused"), temp.path().to_owned(), true);
    let mut configuration = Settings::default();
    configuration.displays.insert(r"\\?\display#fixture#ready#guid".into(),DisplaySettings{manage:true,playback:false});
    save(&paths,&configuration,&None).unwrap();
    let ctx=egui::Context::default();
    let mut manager=Manager::default();
    manager.tick(&ctx,&paths,true);
    assert!(manager.state.is_none() && manager.inflight.is_none() && manager.due.is_none());
    assert!(!manager.send(&ctx,&paths,Request::Check));
    assert!(manager.state.is_none() && manager.inflight.is_none());
}

#[test]
fn hdr_visible_labels_are_safe_and_have_no_corrupt_utf8_sequences() {
    let source = include_str!("hdr_manager.rs");
    assert!(source.is_ascii());
    assert!(source.contains(concat!("Checking HDR ", "format...")));
    assert!(source.contains(concat!("Choose app ", "executable...")));
}

#[test]
fn hdr_quick_target_is_single_and_explicit_stale_selection_never_falls_back() {
    let a=r"\\?\display#a#output#guid";
    let b=r"\\?\display#b#output#guid";
    let mut config=Settings::default();
    assert_eq!(config.quick_target(),None);
    config.displays.insert(a.into(),DisplaySettings{manage:true,playback:false});
    assert_eq!(config.quick_target(),Some(a));
    config.displays.insert(b.into(),DisplaySettings{manage:true,playback:false});
    assert_eq!(config.quick_target(),None);
    config.quick_display=Some(b.into());
    assert_eq!(config.quick_target(),Some(b));
    config.displays.get_mut(b).unwrap().manage=false;
    assert_eq!(config.quick_target(),None);
    config.quick_display=None;
    assert_eq!(config.quick_target(),Some(a));
}

#[test]
fn hdr_hotkey_eligibility_excludes_unavailable_off_and_ambiguous_but_not_pending_worker() {
    let a = r"\\?\display#a#output#guid";
    let b = r"\\?\display#b#output#guid";
    let mut manager = Manager::default();
    let mut state = State::default();
    state.displays.push(DisplayInfo { key: a.into(), label: "OLED".into(), state: Availability::Ready(Preference::Hdr10) });
    manager.state = Some(state);
    assert_eq!(manager.quick_hotkey_target(), None);
    let state = manager.state.as_mut().unwrap();
    state.configuration.displays.insert(a.into(), DisplaySettings {manage:true,playback:false});
    state.configuration.displays.insert(b.into(), DisplaySettings {manage:true,playback:false});
    assert_eq!(manager.quick_hotkey_target(), None);
    let state = manager.state.as_mut().unwrap();
    state.configuration.quick_display = Some(a.into());
    state.displays[0].state = Availability::HdrOff;
    assert_eq!(manager.quick_hotkey_target(), None);
    manager.state.as_mut().unwrap().displays[0].state = Availability::Ready(Preference::Hdr10);
    assert_eq!(manager.quick_hotkey_target(), Some(a));
    manager.hotkey_topology_changed();
    assert_eq!(manager.quick_hotkey_target(), Some(a));
    assert!(!manager.quick_menu().unwrap().ready);
    manager.hotkey_topology_dirty = false;
    manager.cached = manager.state.take().as_ref().map(View::from);
    let (_tx, rx) = mpsc::sync_channel(1);
    manager.inflight = Some(rx);
    assert_eq!(manager.quick_hotkey_target(), Some(a));
    assert!(!manager.quick_menu().unwrap().ready);
    manager.cached.as_mut().unwrap().reasons.insert(a.into(), Reason::WriteUnverified);
    assert_eq!(manager.quick_hotkey_target(), None);
}

#[test]
fn hdr_simulated_quick_action_only_flips_the_named_output_and_emits_manual_events() {
    let temp = tempfile::tempdir().unwrap();
    let paths = native::Paths::new(temp.path().join("unused"), temp.path().to_owned(), true);
    let ctx = egui::Context::default();
    let mut manager = Manager::default();
    manager.simulation = Some(crate::hdr_simulation_panel::Fixture::default());
    manager.operate_fixture(Request::Bootstrap);
    let before = manager.state.as_ref().unwrap().displays.clone();
    assert_eq!(before.len(),2);
    let mut config = Settings::default();
    for display in &before {
        config.displays.insert(display.key.clone(),DisplaySettings{manage:true,playback:false});
    }
    manager.operate_fixture(Request::Configure(config.clone()));
    assert!(!manager.quick_action(&ctx,&paths,false,None)); // two managed outputs, no selected target
    config.quick_display=Some(before[0].key.clone());
    manager.operate_fixture(Request::Configure(config));
    assert!(manager.quick_action(&ctx,&paths,false,None));
    let after=&manager.state.as_ref().unwrap().displays;
    assert_ne!(after[0].state,before[0].state);
    assert_eq!(after[1].state,before[1].state);
    use crate::developer_event_wire::{EventPayload,HdrTrigger};
    assert!(matches!(manager.simulation_events.as_slice(),[
        EventPayload::HdrPreference{verified:false,trigger:HdrTrigger::Manual,..},
        EventPayload::HdrPreference{verified:true,trigger:HdrTrigger::Manual,..}
    ]));
    assert!(manager.quick_action(&ctx,&paths,true,None));
    assert_eq!(manager.state.as_ref().unwrap().displays[0].state,before[0].state);
    assert!(!paths.root.join(NAME).exists());
}

#[test]
fn hdr_transient_readback_keeps_identity_and_binding_but_never_arms_a_cached_write() {
    let id = r"\\?\display#a#output#guid";
    let panel = |state| DisplayInfo { key: id.into(), label: "OLED".into(), state };
    let ready = || panel(Availability::Ready(Preference::Hdr10));
    let mut m = Manager { selected: Some(id.into()), ..Manager::default() };
    let mut state = State { loaded: true, displays: vec![ready()], ..State::default() };
    state.configuration.displays.insert(id.into(), DisplaySettings { manage: true, playback: false });
    state.configuration.quick_display = Some(id.into());
    let settings = serde_json::to_vec(&state.configuration).unwrap();
    m.state = Some(state);
    let mut now = Instant::now();
    let receive = |m: &mut Manager, result, now| {
        let mut state = m.state.take().unwrap();
        m.cached = Some(View::from(&state));
        state.error = None;
        state.install_readback(result);
        m.received(state, now);
    };
    receive(&mut m, None, now);
    for delay in [1, 4, 15, 40] {
        assert_eq!(m.quick_hotkey_target(), Some(id));
        assert_eq!(m.quick_menu().unwrap().label, "OLED");
        assert!(!m.quick_menu().unwrap().ready && !m.state.as_ref().unwrap().ready(id));
        assert_eq!(m.selected.as_deref(), Some(id));
        now += Duration::from_secs(delay);
        assert_eq!(m.due, Some(now));
        assert!(matches!(m.scheduled_request(now), Request::Recheck));
        receive(&mut m, Some(vec![panel(Availability::Unsupported)]), now);
    }
    assert!(m.due.is_none());
    m.state.as_mut().unwrap().reasons.insert(id.into(), Reason::Unavailable);
    receive(&mut m, Some(vec![ready()]), now);
    assert!(m.quick_menu().unwrap().ready && m.due.is_none());
    assert_eq!(m.quick_hotkey_target(), Some(id));
    assert_eq!(serde_json::to_vec(&m.state.as_ref().unwrap().configuration).unwrap(), settings);

    for status in [Availability::HdrOff, Availability::Ambiguous] {
        receive(&mut m, Some(vec![panel(status)]), now);
        assert!(m.quick_hotkey_target().is_none() && m.due.is_none());
    }
    receive(&mut m, Some(vec![ready()]), now);
    receive(&mut m, None, now);
    assert!(m.due.is_some());
    receive(&mut m, Some(vec![DisplayInfo { key: "replacement".into(), ..ready() }]), now);
    assert!(m.quick_hotkey_target().is_none() && !m.quick_menu().unwrap().ready);
    assert_eq!(m.state.as_ref().unwrap().configuration.quick_target(), Some(id));
    receive(&mut m, None, now);
    assert!(m.quick_hotkey_target().is_none());
    m.state.as_mut().unwrap().reasons.insert(id.into(), Reason::WriteUnverified);
    receive(&mut m, Some(vec![ready()]), now);
    assert!(m.quick_hotkey_target().is_none() && !m.quick_menu().unwrap().ready);
}
