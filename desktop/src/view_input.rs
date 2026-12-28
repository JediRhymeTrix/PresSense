//! Scoped monitor operations. A reviewed renderer selects a saved slot only.
use crate::{inputs::{self, Targets}, pinned_settings_file::{LeafMode, PinnedLocalFile}};
use std::{path::Path, sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant}};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Select {
    pub epoch: u64,
    pub slot: u8,
    pub cycle: bool,
}

impl Select {
    pub fn binding(self) -> Option<usize> {
        let index = usize::from(self.slot);
        (index < inputs::SLOTS).then_some(index + if self.cycle { inputs::SLOTS } else { 0 })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Row {
    pub label: String,
    pub slot: u8,
    pub can_cycle: bool,
    pub can_remove: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Projection {
    pub recovery: Option<Outcome>,
    pub epoch: u64,
    pub rows: Vec<Row>,
    pub ready: bool,
    pub read_ready: bool,
    pub add_ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitors: Option<MonitorOffers>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<CatalogView>,
}

impl Projection {
    pub fn from_owner(epoch: u64, targets: &Targets, ready: bool) -> Self {
        Self { recovery: None, epoch, ready, read_ready: false, add_ready: false, monitors: None, catalog: None, rows: targets.iter().enumerate().filter(|(_, target)| target.active())
            .map(|(slot, target)| Row {
                // Generic label if a profile used a device path or invisible
                // controls as its hand-edited menu caption.
                label: if target.label.contains(['\\', '/']) || target.label.chars().any(|ch|
                    ch.is_control() || matches!(ch as u32, 0x061c | 0x200e..=0x200f | 0x202a..=0x202e | 0x2066..=0x2069))
                { format!("Input {}", slot + 1) } else { crate::view_process::bounded_label(target.label.trim(), 48) },
                slot: slot as u8, can_cycle: inputs::cycle_owner(targets, slot) == Some(slot),
                can_remove: removal_candidate(targets, slot).is_ok(),
            }).collect() }
    }
}

/// Remove a saved destination, not a display. Existing shortcut
/// definitions must stay intact; affected cycle bindings still use the
/// shared grouped native turnover through the durable input transaction.
fn removal_candidate(current: &Targets, slot: usize) -> Result<Targets, String> {
    let target = current.get(slot).filter(|target| target.active()).ok_or("This monitor target changed.")?;
    if !target.shortcut.trim().is_empty() || !target.cycle_shortcut.trim().is_empty() {
        return Err("Clear this target's shortcuts before removing it.".into());
    }
    let mut next = current.clone();
    next[slot] = inputs::Target::default();
    inputs::validate_targets(&next)?;
    Ok(next)
}

pub(crate) fn pinned_helper(agent: &Path, desktop: &Path, digest: Option<&str>) -> Result<PinnedLocalFile, String> {
    let expected = desktop.with_file_name("pressense.exe");
    if agent != expected || digest.is_none() {
        return Err("This action needs the verified bundled PresSense helper.".into());
    }
    let directory = expected.parent().ok_or("Could not resolve the PresSense bundle.")?;
    let mut pin = PinnedLocalFile::open(directory, std::ffi::OsStr::new("pressense.exe"), LeafMode::ReadOnly)?;
    pin.pin_leaf()?;
    if !pin.matches_sha256(digest) { return Err("The PresSense helper does not match this build.".into()); }
    Ok(pin)
}

#[derive(Clone)]
pub(crate) struct Scope {
    pub select: Select,
    targets: Targets,
    discovered: Option<(DiscoveredMonitor, Instant)>,
}

#[derive(Clone)]
pub(crate) struct DiscoveredMonitor {
    id: String,
    label: String,
}

pub(crate) fn first_unused(targets: &Targets) -> Option<u8> {
    targets.iter().position(|target| target == &inputs::Target::default()).map(|index| index as u8)
}

impl Scope {
    pub fn admit(select: Select, epoch: u64, targets: &Targets) -> Option<Self> {
        select.binding()?;
        let slot = usize::from(select.slot);
        if select.epoch != epoch || inputs::validate_targets(targets).is_err()
            || !targets[slot].active() || select.cycle && inputs::cycle_owner(targets, slot) != Some(slot)
        {
            return None;
        }
        Some(Self { select, targets: targets.clone(), discovered: None })
    }

    pub fn matches(&self, epoch: u64, targets: &Targets) -> bool {
        epoch == self.select.epoch && targets == &self.targets
    }

    pub fn admit_discovered(epoch: u64, targets: &Targets, monitor: DiscoveredMonitor, deadline: Instant) -> Option<Self> {
        if epoch == 0 || inputs::validate_targets(targets).is_err() || monitor.id.is_empty()
            || !monitor.id.is_ascii() || monitor.id.len() > 512 || monitor.id.chars().any(char::is_control) { return None; }
        let slot = first_unused(targets)?;
        Some(Self { select: Select { epoch, slot, cycle: false }, targets: targets.clone(), discovered: Some((monitor, deadline)) })
    }

    pub fn destination_display(&self) -> &str {
        self.discovered.as_ref().map_or_else(|| self.targets[usize::from(self.select.slot)].monitor.trim(),
            |(display, _)| display.id.as_str())
    }

    fn checked_file(&self, root: &Path) -> Result<PinnedLocalFile, String> {
        let mut pin = PinnedLocalFile::open(root, std::ffi::OsStr::new("monitor-inputs.json"), LeafMode::ReadOnly)?;
        pin.pin_leaf()?;
        let targets: Targets = match pin.read()? {
            Some(raw) => serde_json::from_slice(&raw).map_err(|_| "Monitor input settings are invalid.")?,
            None if self.discovered.is_some() => Targets::default(),
            None => return Err("Monitor input settings are missing.".into()),
        };
        if !self.matches(self.select.epoch, &targets) { return Err("Saved monitor inputs changed.".into()); }
        Ok(pin)
    }

    fn dispatch(
        &self, until: Instant, stop: &AtomicBool,
        restored: impl FnOnce() -> bool,
        verified_route: impl FnOnce() -> bool,
        final_owner_receipt: impl FnOnce() -> bool,
        current_foreground: impl FnOnce() -> bool,
        effect: impl FnOnce() -> Result<String, String>,
    ) -> Result<String, String> {
        let allowed = || !stop.load(Ordering::Acquire) && Instant::now() < until;
        if !allowed() || !restored() {
            return Err("Monitor inputs are unavailable while brightness restoration is pending.".into());
        }
        if !allowed() || !verified_route() {
            return Err("The selected display is no longer available.".into());
        }
        if !allowed() || !final_owner_receipt() || !allowed() || !current_foreground() || !allowed() {
            return Err("Input switch canceled because Settings is no longer active.".into());
        }
        effect()
    }

    fn with_dispatch<T>(
        &self, agent: &Path, root: &Path, permit: WorkerPermit,
        launch: impl FnOnce(&Path, &mut dyn FnMut() -> bool, &mut dyn FnMut()) -> Result<T, String>,
    ) -> Result<T, String> {
        let WorkerPermit { until, stop, checkpoint, repaint, foreground, launched } = permit;
        let receipt = move || {
            let (allow, answer) = mpsc::sync_channel(1);
            if checkpoint.try_send(allow).is_err() { return false; }
            repaint.request_repaint();
            answer.recv_timeout(until.saturating_duration_since(Instant::now()).min(Duration::from_millis(500))) == Ok(true)
        };
        let desktop = std::env::current_exe().map_err(|_| "Could not resolve the PresSense bundle.")?;
        let helper = pinned_helper(agent, &desktop, option_env!("PRESSENSE_HELPER_SHA256"))?;
        let pin = self.checked_file(root)?;
        // The shared command invokes these callbacks at most once. Keep the
        // guards, pinned files and exact settings alive through command spawn.
        let mut receipt = Some(receipt);
        let mut admit = || self.dispatch(until, &stop, || true,
            || crate::view_topology::bounded_capture(until.min(Instant::now() + Duration::from_millis(250)))
                .is_some_and(|topology| topology.covers_target_uniquely(self.destination_display())),
            || receipt.take().is_some_and(|once| once()),
            || pin.verify_unchanged().is_ok() && helper.verify_unchanged().is_ok() && foreground(), || Ok(String::new())).is_ok();
        let mut observed = || launched.store(true, Ordering::Release);
        launch(helper.path(), &mut admit, &mut observed)
    }

    pub fn run(self, agent: &Path, root: &Path, permit: WorkerPermit) -> Result<(String, bool), String> {
        if self.discovered.is_some() { return Err("Save a verified target before switching it.".into()); }
        self.with_dispatch(agent, root, permit, |helper, admit, launched| {
            inputs::perform_saved_checked(helper, &self.targets, usize::from(self.select.slot), self.select.cycle, admit, launched)
        })
    }

    // Uses the passive read scheduler, not the switch restoration barrier.
    // The owner admits only an already-settled, verified display and reads
    // advertised inputs into an expiring owner-only catalog.
    pub fn read_catalog(self, agent: &Path, root: &Path, listing: u64, permit: WorkerPermit) -> Result<InputCatalog, String> {
        if self.select.cycle { return Err("Choose one saved monitor target to check its inputs.".into()); }
        let report = self.with_dispatch(agent, root, permit, |helper, admit, launched| {
            inputs::inspect_input_monitor_checked(helper, self.destination_display(), admit, launched)
        })?;
        self.catalog_from_report(listing, &report, Instant::now())
    }

    fn catalog_from_report(&self, listing: u64, report: &str, now: Instant) -> Result<InputCatalog, String> {
        if self.discovered.as_ref().is_some_and(|(_, until)| now >= *until) {
            return Err("Find the monitor again before checking its inputs.".into());
        }
        let mut catalog = InputCatalog::from_native(listing, self.destination_display().into(), report,
            self.select.epoch, &self.targets, now).ok_or("The monitor did not advertise a usable input list.")?;
        if let Some((display, until)) = self.discovered.as_ref() {
            catalog.new_target = Some((self.select.slot, display.label.clone()));
            catalog.until = catalog.until.min(*until);
        }
        Ok(catalog)
    }
}

static PASSIVE_READ_ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn passive_read_active() -> bool { PASSIVE_READ_ACTIVE.load(Ordering::Acquire) }

struct PassiveRead(eframe::egui::Context);
impl PassiveRead {
    fn claim(repaint: eframe::egui::Context) -> Option<Self> {
        PASSIVE_READ_ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok()
            .map(|_| Self(repaint))
    }
}
impl Drop for PassiveRead {
    fn drop(&mut self) {
        PASSIVE_READ_ACTIVE.store(false, Ordering::Release);
        self.0.request_repaint();
    }
}

pub(crate) fn passive_ready(controller: &crate::oled::Controller, input_busy: bool) -> bool {
    !input_busy && controller.scoped_rules_available()
}

pub(crate) fn run_passive_read(controller: &crate::oled::Controller, input_busy: bool,
    repaint: eframe::egui::Context, read: impl FnOnce() + Send + 'static,
) -> bool {
    if !passive_ready(controller, input_busy) { return false; }
    let Some(permit) = PassiveRead::claim(repaint) else { return false; };
    std::thread::Builder::new().name("read-only monitor inputs".into()).spawn(move || {
        let _flight = permit;
        read();
    }).is_ok()
}

pub(crate) fn cooldown_until(last: Option<Instant>, now: Instant) -> Option<Instant> {
    last.and_then(|time| time.checked_add(Duration::from_millis(700))).filter(|until| *until > now)
}

pub(crate) struct WorkerPermit {
    pub until: Instant,
    pub stop: Arc<AtomicBool>,
    pub checkpoint: mpsc::SyncSender<mpsc::SyncSender<bool>>,
    pub repaint: eframe::egui::Context,
    pub foreground: crate::alerts::PreviewGuard,
    pub launched: Arc<AtomicBool>,
}

pub(crate) fn remember_reply(slot: &mut Option<(u64, Reply)>, generation: u64, reply: Reply) {
    if slot.is_none_or(|(before, previous)| (generation, reply.epoch, reply.request) >= (before, previous.epoch, previous.request)) {
        *slot = Some((generation, reply));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    pub request: u64,
    pub epoch: u64,
    pub outcome: Outcome,
}

impl Reply {
    pub fn feedback(self) -> &'static str {
        match self.outcome {
            Outcome::Confirmed => "The monitor confirmed its input.",
            Outcome::SpawnedUnknown => "Check the monitor to confirm its input.",
            Outcome::NotLaunched => "Input switch canceled or unavailable. Try again.",
            Outcome::InputsRead => "The monitor advertised these inputs.",
            Outcome::InputReadUnavailable => "Couldn't check this monitor's inputs. Try again.",
            Outcome::InputSaved => "Saved monitor targets updated without switching the display.",
            Outcome::InputWriteUnknown => "Could not confirm the saved target. Quit and relaunch PresSense before using its shortcuts.",
            Outcome::InputSavedKeysUnavailable => "Target saved. Some shortcuts could not be confirmed. Quit and relaunch to repair them.",
            Outcome::InputNotSavedKeysUnavailable => "Target unchanged. Shortcut recovery could not be confirmed. Quit and relaunch if a shortcut is unavailable.",
            Outcome::InputNotSaved => "Input selection wasn't saved. Check the inputs and try again.",
            Outcome::MonitorsFound => "Connected monitors checked.",
            Outcome::MonitorsNotFound => "Couldn't check connected monitors. Try again.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Outcome { NotLaunched, SpawnedUnknown, Confirmed, InputsRead, InputReadUnavailable, InputSaved, InputNotSaved, InputWriteUnknown, InputSavedKeysUnavailable, InputNotSavedKeysUnavailable, MonitorsFound, MonitorsNotFound }

impl Outcome {
    pub fn from_worker(launched: bool, confirmed: bool) -> Self {
        if !launched { Self::NotLaunched }
        else if confirmed { Self::Confirmed }
        else { Self::SpawnedUnknown }
    }
}

#[derive(Default)]
pub(crate) struct Recovery {
    confirmed_warning: Option<Outcome>,
    pending: Option<(u64, u64, u64)>,
}

impl Recovery {
    pub fn observe(&mut self, request: (u64, u64, u64), outcome: Outcome, terminal: bool) {
        if !terminal {
            if outcome == Outcome::InputNotSavedKeysUnavailable { self.pending = Some(request); }
            return;
        }
        if self.pending == Some(request) { self.pending = None; }
        match outcome {
            Outcome::InputWriteUnknown => self.confirmed_warning = Some(outcome),
            Outcome::InputSavedKeysUnavailable | Outcome::InputNotSavedKeysUnavailable => {
                if self.confirmed_warning.is_none() { self.confirmed_warning = Some(outcome); }
            }
            _ => {}
        }
    }

    pub fn warning(&self) -> Option<Outcome> {
        self.confirmed_warning.or_else(|| self.pending.map(|_| Outcome::InputNotSavedKeysUnavailable))
    }
}

pub(crate) fn settled_assignment(outcome: Outcome,
    status: Result<(usize, usize), &'static str>) -> Outcome
{
    match (outcome, status) {
        (outcome, Ok((_, 0))) => outcome,
        (Outcome::InputSaved, _) => Outcome::InputSavedKeysUnavailable,
        _ => Outcome::InputNotSavedKeysUnavailable,
    }
}

pub(crate) struct Job {
    pub request: crate::view_settings::Request,
    pub scope: Scope,
    pub foreground: crate::view_process::FocusProof,
    pub topology_epoch: u64,
    pub exit_epoch: u64,
    pub until: Instant,
    pub checkpoint: mpsc::Receiver<mpsc::SyncSender<bool>>,
    pub result: mpsc::Receiver<JobResult>,
    pub read_only: bool,
    pub stop: Arc<AtomicBool>,
    pub launched: Arc<AtomicBool>,
    pub receipt_granted: bool,
}

pub(crate) enum JobResult { Switch(Outcome), Read(Option<InputCatalog>) }
impl Drop for Job {
    fn drop(&mut self) { self.stop.store(true, Ordering::Release); }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SelectMonitor {
    pub listing: u64,
    pub slot: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MonitorOffers {
    pub listing: u64,
    pub labels: Vec<String>,
}

pub(crate) struct MonitorCatalog {
    listing: u64,
    epoch: u64,
    baseline: Targets,
    until: Instant,
    choices: Vec<DiscoveredMonitor>,
}

impl MonitorCatalog {
    pub fn from_read(listing: u64, epoch: u64, targets: &Targets,
        scanned: &[crate::view_topology::ScreenReading], now: Instant) -> Option<Self>
    {
        if listing == 0 || epoch == 0 { return None; }
        first_unused(targets)?;
        let choices = scanned.iter().filter_map(|record| {
            if scanned.iter().filter(|other| other.id.eq_ignore_ascii_case(&record.id)).count() != 1 { return None; }
            Some(DiscoveredMonitor { id: record.id.clone(), label: record.label.clone()? })
        }).take(8).collect();
        Some(Self { listing, epoch, baseline: targets.clone(), choices, until: now + Duration::from_secs(30) })
    }

    pub fn expires(&self) -> Instant { self.until }

    pub fn matches(&self, epoch: u64, targets: &Targets, now: Instant) -> bool {
        now < self.until && epoch == self.epoch && targets == &self.baseline
    }

    pub fn project(&self) -> MonitorOffers {
        MonitorOffers { listing: self.listing, labels: self.choices.iter().map(|choice| choice.label.clone()).collect() }
    }

    pub fn select(&self, pick: SelectMonitor, epoch: u64, targets: &Targets, now: Instant) -> Option<Scope> {
        if pick.listing != self.listing || !self.matches(epoch, targets, now) { return None; }
        Scope::admit_discovered(epoch, targets, self.choices.get(usize::from(pick.slot))?.clone(), self.until)
    }
}

pub(crate) struct MonitorDiscovery {
    pub request: crate::view_settings::Request,
    pub foreground: crate::view_process::FocusProof,
    pub topology_epoch: u64,
    pub input_epoch: u64,
    pub until: Instant,
    pub result: mpsc::Receiver<Option<Vec<crate::view_topology::ScreenReading>>>,
}

/// Read-only, owner-owned result from one monitor input scan. The child
/// never supplies a connector identity or arbitrary VCP destination.
#[derive(Clone)]
pub(crate) struct InputCatalog {
    id: u64,
    monitor: String,
    input_epoch: u64,
    baseline: Targets,
    choices: Vec<(String, String)>,
    until: Instant,
    new_target: Option<(u8, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogView {
    pub id: u64,
    pub slot: u8,
    pub inputs: Vec<u8>,
    pub assignable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_target: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Configure {
    pub listing: u64,
    pub input: u8,
    pub target: u8,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AssignInput {
    pub listing: u64,
    pub choice: u8,
}

impl InputCatalog {
    pub fn from_native(id: u64, monitor: String, report: &str, input_epoch: u64,
        baseline: &Targets, now: Instant) -> Option<Self> {
        if id == 0 || input_epoch == 0 || inputs::validate_targets(baseline).is_err() || monitor.is_empty() || !monitor.is_ascii() || monitor.len() > 512
            || monitor.chars().any(char::is_control) || report.len() > 16_384 { return None; }
        let choices = inputs::choices(report, true);
        if choices.is_empty() || choices.len() > 32 { return None; }
        Some(Self { id, monitor, input_epoch, baseline: baseline.clone(), choices, until: now + Duration::from_secs(30), new_target: None })
    }

    pub fn choices(&self, now: Instant) -> Option<Vec<&str>> {
        (now < self.until).then(|| self.choices.iter().map(|(name, _)| name.as_str()).collect())
    }

    pub fn expires(&self) -> Instant { self.until }

    pub fn available_for(&self, epoch: u64, targets: &Targets, now: Instant) -> bool {
        now < self.until && epoch == self.input_epoch && targets == &self.baseline
    }

    pub fn project(&self, slot: u8, epoch: u64, targets: &Targets, now: Instant) -> Option<CatalogView> {
        let row = targets.get(usize::from(slot))?;
        if !self.available_for(epoch, targets, now) { return None; }
        let new_target = match self.new_target.as_ref() {
            Some((unused, label)) if *unused == slot && row == &inputs::Target::default() => Some(label.clone()),
            None if row.active() && row.monitor.trim().eq_ignore_ascii_case(&self.monitor) => None,
            _ => return None,
        };
        let inputs: Option<Vec<_>> = self.choices.iter().map(|(_, code)| u8::from_str_radix(code, 16).ok()).collect();
        Some(CatalogView { id: self.id, slot, inputs: inputs?, assignable: false, new_target })
    }

    fn apply_assignment(&self, slot: u8, pick: AssignInput, now: Instant) -> Result<Targets, String> {
        if pick.listing != self.id || now >= self.until {
            return Err("Check this monitor again to select its input.".into());
        }
        let (input_name, code) = self.choices.get(usize::from(pick.choice)).ok_or("The advertised input list changed.")?;
        let mut next = self.baseline.clone();
        let target = next.get_mut(usize::from(slot)).ok_or("This input target changed.")?;
        match self.new_target.as_ref() {
            Some((unused, label)) if *unused == slot && target == &inputs::Target::default() => {
                target.label = format!("{label}: {input_name}");
                target.monitor.clone_from(&self.monitor);
                target.destination.clone_from(code);
            }
            None if target.active() && target.monitor.trim().eq_ignore_ascii_case(&self.monitor) => {
                if !target.destination.trim().eq_ignore_ascii_case(code) { target.destination.clone_from(code); }
            }
            _ => return Err("The checked display no longer matches this input target.".into()),
        }
        inputs::validate_targets(&next)?;
        Ok(next)
    }

    pub fn apply(&self, epoch: u64, saved: &Targets, edit: &Configure, now: Instant) -> Result<Targets, String> {
        if now >= self.until || edit.listing != self.id || epoch != self.input_epoch || saved != &self.baseline { return Err("Check this monitor again to select its input.".into()); }
        let label = edit.label.trim();
        if label.is_empty() || label.len() > 48 || label.chars().any(|ch|
            ch.is_control() || matches!(ch as u32, 0x061c | 0x200e..=0x200f | 0x202a..=0x202e | 0x2066..=0x2069))
        {
            return Err("Enter a short single-line name for the input.".into());
        }
        let (_, code) = self.choices.get(usize::from(edit.input)).ok_or("The input list changed.")?;
        let mut next = saved.clone();
        let target = next.get_mut(usize::from(edit.target)).ok_or("This input target changed.")?;
        target.label = label.to_owned();
        target.monitor = self.monitor.clone();
        target.destination = code.clone();
        inputs::validate_targets(&next)?;
        Ok(next)
    }
}

#[cfg(test)]
pub(crate) fn has_active_input_shortcuts(active_keys: &std::collections::BTreeMap<String, String>) -> bool {
    inputs::BINDINGS.iter().any(|(key, _)| active_keys.get(*key).is_some_and(|binding| !binding.trim().is_empty()))
}

/// A saved target write may only preserve key definitions. Changing target
/// routing invalidates the affected direct/cycle registration identities,
/// not any unrelated feature or monitor shortcuts.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BindingPlan {
    affected: Vec<usize>,
}

impl BindingPlan {
    pub fn verify(before: &Targets, after: &Targets,
        active_keys: &std::collections::BTreeMap<String, String>) -> Result<Self, String>
    {
        inputs::validate_targets(before)?;
        inputs::validate_targets(after)?;
        let baseline = inputs::bindings(&Default::default(), before);
        if inputs::BINDINGS.iter().any(|(name, _)| active_keys.get(*name).is_some_and(|active|
            !baseline.get(*name).is_some_and(|saved| saved.trim() == active.trim())))
        {
            return Err("A monitor shortcut doesn't match saved settings. Repair it before changing targets.".into());
        }
        if inputs::bindings(&Default::default(), after) != baseline {
            return Err("This change would edit a shortcut. Use the shortcut editor instead.".into());
        }
        let mut affected = Vec::new();
        for (slot, changed) in inputs::changed_input_hotkeys(before, after).into_iter().enumerate() {
            if !changed { continue; }
            let name = inputs::BINDINGS[slot].0;
            if !baseline.get(name).is_some_and(|saved|
                active_keys.get(name).is_some_and(|active| saved.trim() == active.trim()))
            {
                return Err("An affected monitor shortcut isn't active. Repair it before changing this input.".into());
            }
            affected.push(crate::shortcuts::FEATURES.len() + slot);
        }
        Ok(Self { affected })
    }

    pub fn actions(&self) -> &[usize] { &self.affected }
}

/// Result of crossing the final replacement boundary. Only NotAttempted
/// certifies the previously saved route; a failed replacement may have
/// changed the leaf and must not revive a reservation for the old route.
#[derive(Debug, PartialEq, Eq)]
enum ReplacementResult<T, E> {
    NotAttempted,
    Uncertain(E),
    Published(T),
}

fn replace_while_reserved<T, E>(
    allow_write: impl FnOnce() -> bool,
    replace: impl FnOnce() -> Result<T, E>,
    publish: impl FnOnce(&T),
) -> ReplacementResult<T, E> {
    if !allow_write() {
        return ReplacementResult::NotAttempted;
    }
    match replace() {
        Ok(replaced) => {
            publish(&replaced);
            ReplacementResult::Published(replaced)
        }
        Err(err) => ReplacementResult::Uncertain(err),
    }
}

#[cfg(test)]
#[test]
fn input_reservation_recovery_distinguishes_refusal_from_ambiguous_replace() {
    let events = std::cell::RefCell::new(Vec::new());
    let attempt = |allowed, succeeds| replace_while_reserved(
        || { events.borrow_mut().push("final owner fence"); allowed },
        || {
            events.borrow_mut().push("replace");
            if succeeds { Ok(8) } else { Err("disk outcome unknown") }
        },
        |revision| {
            assert_eq!(*revision, 8);
            events.borrow_mut().push("publish route");
        },
    );
    assert_eq!(attempt(false, true), ReplacementResult::NotAttempted);
    assert_eq!(events.take(), ["final owner fence"]);
    assert_eq!(attempt(true, false), ReplacementResult::Uncertain("disk outcome unknown"));
    assert_eq!(events.take(), ["final owner fence", "replace"]);
    assert_eq!(attempt(true, true), ReplacementResult::Published(8));
    assert_eq!(events.take(), ["final owner fence", "replace", "publish route"]);
}

pub(crate) trait InputReservation: Sized {
    type Receipt;
    fn actor(&self) -> u64;
    fn begin_write(&self, now: Instant) -> bool;
    fn publish(self, now: Instant) -> Option<Self::Receipt>;
    fn cancel(self, now: Instant) -> Option<Self::Receipt>;
}

impl InputReservation for crate::shortcuts::MonitorReservation {
    type Receipt = crate::shortcuts::MonitorReceipt;
    fn actor(&self) -> u64 { self.actor() }
    fn begin_write(&self, now: Instant) -> bool { self.begin_write(now) }
    fn publish(self, now: Instant) -> Option<Self::Receipt> { self.publish(now) }
    fn cancel(self, now: Instant) -> Option<Self::Receipt> { self.cancel(now) }
}

struct InputRevision {
    epoch: u64,
    baseline: Targets,
    until: Instant,
}

impl From<InputCatalog> for InputRevision {
    fn from(catalog: InputCatalog) -> Self {
        Self { epoch: catalog.input_epoch, baseline: catalog.baseline, until: catalog.until }
    }
}

/// Prepared from one exact disk/controller revision and original intent
/// deadline. Changed shortcut routes require a grouped native reservation.
pub(crate) struct PreparedConfig {
    replacement: Option<crate::native::StagedFile>,
    pinned: PinnedLocalFile,
    _writer: crate::native::ProfileWriter,
    revision: InputRevision,
    candidate: Targets,
}

impl PreparedConfig {
    #[cfg(test)]
    pub fn stage(paths: &crate::native::Paths, catalog: InputCatalog, pick: &Configure) -> Result<Self, String> {
        let candidate = catalog.apply(catalog.input_epoch, &catalog.baseline, pick, Instant::now())?;
        Self::stage_candidate(paths, catalog.into(), candidate)
    }

    pub fn stage_assignment(paths: &crate::native::Paths, catalog: InputCatalog, slot: u8, pick: AssignInput) -> Result<Self, String> {
        let candidate = catalog.apply_assignment(slot, pick, Instant::now())?;
        Self::stage_candidate(paths, catalog.into(), candidate)
    }

    fn stage_removal(paths: &crate::native::Paths, revision: InputRevision, slot: u8) -> Result<Self, String> {
        let candidate = removal_candidate(&revision.baseline, usize::from(slot))?;
        Self::stage_candidate(paths, revision, candidate)
    }

    fn stage_candidate(paths: &crate::native::Paths, revision: InputRevision, candidate: Targets) -> Result<Self, String> {
        let mut pinned = PinnedLocalFile::open(&paths.root, std::ffi::OsStr::new("monitor-inputs.json"), LeafMode::Replace)?;
        let scoped = crate::native::Paths::new(paths.agent.clone(), pinned.root().to_owned(), paths.portable);
        let writer = crate::native::profile_writer_existing_plain(&scoped)?;
        pinned.pin_leaf()?;
        let disk: Targets = pinned.read()?.map_or_else(|| Ok(Targets::default()), |raw|
            serde_json::from_slice(&raw).map_err(|_| "Could not read monitor input settings."))?;
        if disk != revision.baseline { return Err("Monitor input targets changed. Open Settings again.".into()); }
        let replacement = if disk == candidate { None } else {
            let bytes = serde_json::to_vec_pretty(&candidate).map_err(|err| err.to_string())?;
            Some(crate::native::stage_file(pinned.path(), &bytes)?)
        };
        Ok(Self { replacement, pinned, _writer: writer, revision, candidate })
    }

    #[cfg(test)]
    pub fn commit(self, epoch: u64, current: &Targets,
        active_keys: &std::collections::BTreeMap<String, String>, allowed: impl FnOnce() -> bool)
        -> Result<Option<Targets>, String>
    {
        self.commit_with_clock(epoch, current, active_keys, Instant::now, allowed)
    }

    #[cfg(test)]
    fn commit_with_clock(mut self, epoch: u64, current: &Targets,
        active_keys: &std::collections::BTreeMap<String, String>, clock: impl FnOnce() -> Instant,
        allowed: impl FnOnce() -> bool) -> Result<Option<Targets>, String>
    {
        self.pinned.verify_unchanged()?;
        let has_active_input = has_active_input_shortcuts(active_keys);
        if epoch != self.revision.epoch || current != &self.revision.baseline || has_active_input
            || !allowed() || clock() >= self.revision.until
        {
            return Err("The input settings changed or this check expired.".into());
        }
        if let Some(replacement) = self.replacement.take() {
            self.pinned.release_replacement_leaf()?;
            replacement.commit()?;
            Ok(Some(self.candidate))
        } else { Ok(None) }
    }

    pub fn commit_reserved<R: InputReservation>(mut self, epoch: u64, current: &Targets,
        active_keys: &std::collections::BTreeMap<String, String>, actor: Option<u64>,
        plan: &BindingPlan, reservation: Option<R>,
        allowed: impl FnOnce() -> bool, publish: impl FnOnce(Targets),
    ) -> (Outcome, Option<R::Receipt>) {
        let valid = self.pinned.verify_unchanged().is_ok()
            && epoch == self.revision.epoch && current == &self.revision.baseline
            && BindingPlan::verify(current, &self.candidate, active_keys).as_ref().ok() == Some(plan)
            && if plan.actions().is_empty() { reservation.is_none() }
                else { reservation.as_ref().is_some_and(|held| actor == Some(held.actor())) };
        let result = replace_while_reserved(
            || valid && allowed() && Instant::now() < self.revision.until
                && reservation.as_ref().is_none_or(|held| held.begin_write(Instant::now())),
            || -> Result<bool, String> {
                if let Some(replacement) = self.replacement.take() {
                    self.pinned.release_replacement_leaf()?;
                    replacement.commit()?;
                    Ok(true)
                } else { Ok(false) }
            },
            |changed| { if *changed { publish(self.candidate); } },
        );
        match result {
            ReplacementResult::NotAttempted => (Outcome::InputNotSaved, reservation.and_then(|r| r.cancel(Instant::now()))),
            // Drop abandons a writing fence without restoring any old chord.
            ReplacementResult::Uncertain(_) => (Outcome::InputWriteUnknown, None),
            ReplacementResult::Published(_) => (Outcome::InputSaved, reservation.and_then(|r| r.publish(Instant::now()))),
        }
    }

}

pub(crate) struct StagedAssignment {
    pub file: PreparedConfig,
    pub plan: BindingPlan,
    pub reservation: Option<crate::shortcuts::MonitorReservation>,
}

pub(crate) struct PendingAssignment {
    pub request: crate::view_settings::Request,
    pub foreground: crate::view_process::FocusProof,
    pub topology_epoch: u64,
    pub exit_epoch: u64,
    pub until: Instant,
    pub staged: mpsc::Receiver<Result<StagedAssignment, Outcome>>,
    pub possibly_reserved: Arc<AtomicBool>,
    pub stop: Arc<AtomicBool>,
    pub reported: bool,
}

impl PendingAssignment {
    pub fn arm_deadline(&self, current: Option<Instant>) -> Option<Instant> {
        if self.reported { current } else { Some(current.map_or(self.until, |earlier| earlier.min(self.until))) }
    }

    pub fn start(request: crate::view_settings::Request, foreground: crate::view_process::FocusProof,
        topology_epoch: u64, exit_epoch: u64, paths: crate::native::Paths, catalog: InputCatalog,
        slot: u8, pick: AssignInput, active_keys: std::collections::BTreeMap<String, String>,
        registrar: Option<crate::shortcuts::Registrar>, repaint: eframe::egui::Context,
    ) -> Option<Self> {
        let until = catalog.expires().min(Instant::now() + Duration::from_secs(4));
        Self::prepare(request, foreground, topology_epoch, exit_epoch, until, active_keys, registrar, repaint,
            move || PreparedConfig::stage_assignment(&paths, catalog, slot, pick))
    }

    pub fn remove(request: crate::view_settings::Request, foreground: crate::view_process::FocusProof,
        topology_epoch: u64, exit_epoch: u64, paths: crate::native::Paths, before: Targets,
        pick: Select, active_keys: std::collections::BTreeMap<String, String>,
        registrar: Option<crate::shortcuts::Registrar>, repaint: eframe::egui::Context,
    ) -> Option<Self> {
        if pick.cycle || removal_candidate(&before, usize::from(pick.slot)).is_err() { return None; }
        let until = Instant::now() + Duration::from_secs(4);
        let revision = InputRevision { epoch: pick.epoch, baseline: before, until };
        Self::prepare(request, foreground, topology_epoch, exit_epoch, until, active_keys, registrar, repaint,
            move || PreparedConfig::stage_removal(&paths, revision, pick.slot))
    }

    fn prepare(request: crate::view_settings::Request, foreground: crate::view_process::FocusProof,
        topology_epoch: u64, exit_epoch: u64, until: Instant, active_keys: std::collections::BTreeMap<String, String>,
        registrar: Option<crate::shortcuts::Registrar>, repaint: eframe::egui::Context,
        stage_file: impl FnOnce() -> Result<PreparedConfig, String> + Send + 'static,
    ) -> Option<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let worker = stop.clone();
        let possibly_reserved = Arc::new(AtomicBool::new(false));
        let reservation_started = possibly_reserved.clone();
        let (output, staged) = mpsc::sync_channel(1);
        crate::owner::enqueue(move || {
            let stage = (|| {
                let allowed = || !worker.load(Ordering::Acquire) && Instant::now() < until;
                if !allowed() { return Err(Outcome::InputNotSaved); }
                let file = stage_file().map_err(|_| Outcome::InputNotSaved)?;
                let plan = BindingPlan::verify(&file.revision.baseline, &file.candidate, &active_keys)
                    .map_err(|_| Outcome::InputNotSaved)?;
                if !allowed() { return Err(Outcome::InputNotSaved); }
                let reservation = if plan.actions().is_empty() { None } else {
                    let wake = repaint.clone();
                    let registrar = registrar.ok_or(Outcome::InputNotSaved)?;
                    reservation_started.store(true, Ordering::Release);
                    if !allowed() { return Err(Outcome::InputNotSaved); }
                    Some(registrar.reserve_monitor_group(
                        plan.actions(), until, move || wake.request_repaint(),
                    ).map_err(|_| Outcome::InputNotSavedKeysUnavailable)?)
                };
                Ok(StagedAssignment { file, plan, reservation })
            })();
            let _ = output.try_send(stage);
            repaint.request_repaint();
        }).ok()?;
        Some(Self { request, foreground, topology_epoch, exit_epoch, until, staged, possibly_reserved, stop, reported: false })
    }
}

impl Drop for PendingAssignment {
    fn drop(&mut self) { self.stop.store(true, Ordering::Release); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_admission_arms_quiet_staging_timeout_once() {
        let admitted = Instant::now();
        let until = admitted + Duration::from_secs(4);
        let (_worker, staged) = mpsc::sync_channel(1);
        let mut pending = PendingAssignment {
            request: crate::view_settings::Request { generation: 1, focus_epoch: 2, id: 3,
                expected_revision: [0; 32], edit: crate::view_settings::Edit::RemoveInput(Select {
                    epoch: 4, slot: 1, cycle: false,
                }) },
            foreground: crate::view_process::FocusProof::fixture((1, 2), 3),
            topology_epoch: 4, exit_epoch: 5, until, staged,
            possibly_reserved: Arc::new(AtomicBool::new(false)), stop: Arc::new(AtomicBool::new(false)),
            reported: false,
        };
        assert!(matches!(pending.staged.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert_eq!(pending.arm_deadline(None), Some(until));
        assert_eq!(pending.arm_deadline(Some(admitted)), Some(admitted));
        pending.reported = true;
        assert_eq!(pending.arm_deadline(None), None);
    }

    #[test]
    fn input_cooldown_rearms_once_then_yields_ready_at_exact_boundary() {
        let sent = Instant::now();
        let ready = cooldown_until(Some(sent), sent).unwrap();
        assert_eq!(ready, sent + Duration::from_millis(700));
        assert_eq!(cooldown_until(Some(sent), ready - Duration::from_nanos(1)), Some(ready));
        assert_eq!(cooldown_until(Some(sent), ready), None);
        assert_eq!(cooldown_until(None, sent), None);
    }

    fn targets() -> Targets {
        let mut targets = Targets::default();
        targets[1].label = "Fixture".into();
        targets[1].monitor = "fake-id".into();
        targets[1].destination = "11".into();
        targets
    }

    #[test]
    fn input_config_transaction_holds_original_disk_and_rejects_scope_or_shortcut_changes() {
        let root = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new("inert".into(), root.path().into(), true);
        let target_file = paths.root.join("monitor-inputs.json");
        let saved = targets();
        let raw = serde_json::to_vec_pretty(&saved).unwrap();
        std::fs::write(&target_file, &raw).unwrap();
        let from = |baseline: &Targets| InputCatalog::from_native(3, "fixture-id".into(),
            "Advertised VCP 0x60 values: 12", 2, baseline, Instant::now()).unwrap();
        let pick = Configure { listing: 3, input: 0, target: 1, label: "Fixture 2".into() };
        let mut newer = saved.clone();
        newer[1].label = "Newer edit".into();
        assert!(PreparedConfig::stage(&paths, from(&saved), &pick).unwrap()
            .commit(2, &newer, &Default::default(), || true).is_err());
        assert!(PreparedConfig::stage(&paths, from(&saved), &pick).unwrap()
            .commit(2, &saved, &Default::default(), || false).is_err());
        assert_eq!(std::fs::read(&target_file).unwrap(), raw);
        let mut active_keys = std::collections::BTreeMap::from([(inputs::BINDINGS[0].0.to_owned(), "Ctrl+Alt+A".into())]);
        assert!(PreparedConfig::stage(&paths, from(&saved), &pick).unwrap()
            .commit(2, &saved, &active_keys, || true).is_err());
        assert_eq!(std::fs::read(&target_file).unwrap(), raw);
        active_keys.remove(inputs::BINDINGS[0].0);
        active_keys.insert(crate::shortcuts::FEATURES[0].0.to_owned(), "Ctrl+Alt+B".into());
        let unrelated = active_keys.clone();
        let accepted = PreparedConfig::stage(&paths, from(&saved), &pick).unwrap()
            .commit(2, &saved, &active_keys, || true).unwrap().unwrap();
        assert_eq!(active_keys, unrelated);
        assert_eq!(inputs::load(&target_file).unwrap().get(1).unwrap().destination, "12");
        assert_eq!(accepted[1].label, "Fixture 2");
        let noncanonical = format!("\n{}\n", serde_json::to_string(&accepted).unwrap());
        std::fs::write(&target_file, &noncanonical).unwrap();
        let noop = PreparedConfig::stage(&paths, from(&accepted), &pick).unwrap()
            .commit(2, &accepted, &active_keys, || true).unwrap();
        assert!(noop.is_none());
        assert_eq!(std::fs::read_to_string(&target_file).unwrap(), noncanonical);
        newer[1].shortcut = "Ctrl+Alt+A".into();
        assert!(PreparedConfig::stage(&paths, from(&newer), &pick).is_err());
        assert!(!paths.root.join("presence.conf").exists());
    }

    #[test]
    fn input_removal_persists_only_exact_saved_row_and_never_switches_display() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new("inert-helper".into(), dir.path().into(), true);
        let file = paths.root.join("monitor-inputs.json");
        let mut saved = targets();
        saved[0] = inputs::Target { label: "Another target".into(), monitor: "different-id".into(),
            destination: "12".into(), ..Default::default() };
        let raw = serde_json::to_vec_pretty(&saved).unwrap();
        std::fs::write(&file, &raw).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        let stage = || PreparedConfig::stage_removal(&paths, InputRevision { epoch: 2, baseline: saved.clone(), until }, 1).unwrap();
        assert!(stage().commit(3, &saved, &Default::default(), || true).is_err());
        assert!(stage().commit_with_clock(2, &saved, &Default::default(), || until, || true).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), raw);
        let accepted = stage().commit(2, &saved, &Default::default(), || true).unwrap().unwrap();
        assert!(accepted[0] == saved[0] && accepted[1] == inputs::Target::default());
        assert!(inputs::load(&file).unwrap() == accepted);
        assert!(!paths.root.join("presence.conf").exists());
    }

    #[test]
    fn input_removal_rejects_bound_target_but_rotates_the_unchanged_group_owners_key() {
        let mut saved = targets();
        saved[0] = inputs::Target { label: "Group owner".into(), monitor: "fake-id".into(), destination: "12".into(),
            cycle_shortcut: "Ctrl+Alt+F2".into(), ..Default::default() };
        saved[2] = inputs::Target { label: "Third source".into(), monitor: "fake-id".into(), destination: "0F".into(),
            ..Default::default() };
        assert!(removal_candidate(&saved, 0).is_err());
        let after = removal_candidate(&saved, 1).unwrap();
        let before_keys = inputs::bindings(&Default::default(), &saved);
        assert_eq!(inputs::bindings(&Default::default(), &after), before_keys);
        assert_eq!(BindingPlan::verify(&saved, &after, &before_keys).unwrap().actions(),
            [crate::shortcuts::FEATURES.len() + inputs::SLOTS]);
    }

    #[test]
    fn input_binding_plan_keeps_unrelated_keys_and_requires_both_affected_routes() {
        let mut before = targets();
        before[0] = inputs::Target { label: "Other source".into(), monitor: "fake-id".into(), destination: "12".into(),
            shortcut: "Ctrl+Alt+A".into(), cycle_shortcut: "Ctrl+Alt+F2".into() };
        before[1].shortcut = "Ctrl+Alt+B".into();
        let mut after = before.clone();
        after[1].destination = "0F".into();
        let mut keys = inputs::bindings(&Default::default(), &before);
        keys.insert(crate::shortcuts::FEATURES[0].0.into(), "Ctrl+Alt+C".into());
        let proof = BindingPlan::verify(&before, &after, &keys).unwrap();
        assert_eq!(proof.actions(), [crate::shortcuts::FEATURES.len() + 1,
            crate::shortcuts::FEATURES.len() + inputs::SLOTS]);
        keys.insert(inputs::BINDINGS[2].0.to_owned(), "Ctrl+Alt+F3".into());
        assert!(BindingPlan::verify(&before, &after, &keys).is_err());
        keys.remove(inputs::BINDINGS[2].0);
        keys.remove(inputs::BINDINGS[1].0);
        assert!(BindingPlan::verify(&before, &after, &keys).is_err());
        after = before.clone();
        after[1].label = "Only renamed".into();
        assert!(BindingPlan::verify(&before, &after, &keys).unwrap().actions().is_empty());
        after[1].shortcut = "Ctrl+Alt+D".into();
        assert!(BindingPlan::verify(&before, &after, &keys).is_err());
    }

    #[test]
    fn input_settlement_clears_only_its_own_provisional_warning() {
        let (old, pending, unrelated) = ((3, 2, 8), (4, 3, 9), (4, 3, 10));
        let mut state = Recovery::default();
        state.observe(pending, Outcome::InputNotSavedKeysUnavailable, false);
        state.observe(unrelated, Outcome::InputNotSaved, true);
        assert_eq!(state.warning(), Some(Outcome::InputNotSavedKeysUnavailable));
        state.observe(pending, Outcome::InputNotSaved, true);
        assert_eq!(state.warning(), None);
        state.observe(old, Outcome::InputSavedKeysUnavailable, true);
        state.observe(pending, Outcome::InputNotSavedKeysUnavailable, false);
        state.observe(pending, Outcome::InputNotSaved, true);
        assert_eq!(state.warning(), Some(Outcome::InputSavedKeysUnavailable));
    }

    #[test]
    fn input_settlement_projects_owner_failure_after_renderer_reopen() {
        let saved = targets();
        let failed = settled_assignment(Outcome::InputSaved, Ok((1, 1)));
        assert_eq!(failed, Outcome::InputSavedKeysUnavailable);
        assert_eq!(settled_assignment(Outcome::InputNotSaved, Ok((2, 0))), Outcome::InputNotSaved);
        let mut pending_for_old_child = None;
        remember_reply(&mut pending_for_old_child, 3, Reply { request: 8, epoch: 2, outcome: failed });
        assert!(pending_for_old_child.filter(|(generation, _)| *generation == 4).is_none());
        let mut reopened = Projection::from_owner(2, &saved, true);
        reopened.recovery = Some(failed);
        let wire = serde_json::to_vec(&reopened).unwrap();
        let read: Projection = serde_json::from_slice(&wire).unwrap();
        assert_eq!(read.recovery, Some(Outcome::InputSavedKeysUnavailable));
    }

    #[test]
    fn input_reserved_assignment_rejects_wrong_actor_and_publishes_owner_before_keys() {
        struct Fake<'a>(&'a std::cell::Cell<u8>);
        impl InputReservation for Fake<'_> {
            type Receipt = bool;
            fn actor(&self) -> u64 { 19 }
            fn begin_write(&self, _: Instant) -> bool { self.0.set(1); true }
            fn publish(self, _: Instant) -> Option<bool> { assert_eq!(self.0.get(), 2); Some(true) }
            fn cancel(self, _: Instant) -> Option<bool> { assert_eq!(self.0.get(), 0); Some(false) }
        }
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new("inert-helper".into(), dir.path().into(), true);
        let file = paths.root.join("monitor-inputs.json");
        let mut saved = targets();
        saved[1].shortcut = "Ctrl+Alt+B".into();
        let original = serde_json::to_vec(&saved).unwrap();
        std::fs::write(&file, &original).unwrap();
        let keys = inputs::bindings(&Default::default(), &saved);
        let pick = AssignInput { listing: 9, choice: 0 };
        let stage = || {
            let catalog = InputCatalog::from_native(9, saved[1].monitor.clone(),
                "Advertised VCP 0x60 values: 12", 2, &saved, Instant::now()).unwrap();
            PreparedConfig::stage_assignment(&paths, catalog, 1, pick).unwrap()
        };
        let progress = std::cell::Cell::new(0);
        let file_stage = stage();
        let plan = BindingPlan::verify(&saved, &file_stage.candidate, &keys).unwrap();
        assert_eq!(file_stage.commit_reserved(2, &saved, &keys, Some(20), &plan, Some(Fake(&progress)),
            || true, |_| panic!("wrong actor published owner route")), (Outcome::InputNotSaved, Some(false)));
        assert_eq!(std::fs::read(&file).unwrap(), original);
        assert_eq!(stage().commit_reserved(2, &saved, &keys, Some(19), &plan, Some(Fake(&progress)),
            || false, |_| panic!("revoked foreground published owner route")), (Outcome::InputNotSaved, Some(false)));
        assert_eq!(std::fs::read(&file).unwrap(), original);
        let mut owner = saved.clone();
        assert_eq!(stage().commit_reserved(2, &saved, &keys, Some(19), &plan, Some(Fake(&progress)),
            || true, |published| {
                assert_eq!(progress.get(), 1);
                assert!(inputs::load(&file).unwrap() == published);
                owner = published;
                progress.set(2);
            }), (Outcome::InputSaved, Some(true)));
        assert_eq!(owner[1].destination, "12");
        assert_eq!(inputs::bindings(&Default::default(), &owner), keys);
        assert!(!paths.root.join("presence.conf").exists());
    }

    #[test]
    fn first_monitor_target_starts_from_no_file_and_keeps_discovery_identity_in_owner() {
        use crate::view_topology::ScreenReading;
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new("inert-helper".into(), dir.path().into(), true);
        let file = paths.root.join("monitor-inputs.json");
        let saved = Targets::default();
        let now = Instant::now();
        let read = [
            ScreenReading { id: "owner-secret-only".into(), label: Some("Display 2".into()), blackout: false },
            ScreenReading { id: "ambiguous".into(), label: Some("Display 1".into()), blackout: false },
            ScreenReading { id: "AMBIGUOUS".into(), label: Some("Display 3".into()), blackout: false },
        ];
        let listing = MonitorCatalog::from_read(7, 2, &saved, &read, now).unwrap();
        assert_eq!(listing.project().labels, ["Display 2"]);
        assert!(!serde_json::to_string(&listing.project()).unwrap().contains("owner-secret-only"));
        let pick = SelectMonitor { listing: 7, slot: 0 };
        assert!(listing.select(pick, 3, &saved, now).is_none());
        assert!(listing.select(pick, 2, &saved, listing.expires()).is_none());
        let current = listing.select(pick, 2, &saved, now).unwrap();
        assert_eq!(current.destination_display(), "owner-secret-only");
        assert_eq!(current.select.slot, 0);
        assert!(current.checked_file(&paths.root).is_ok());

        let report = "Advertised VCP 0x60 values: 12";
        assert!(current.catalog_from_report(10, report, listing.expires()).is_err());
        let catalog = || current.catalog_from_report(10, report, listing.expires() - Duration::from_millis(1)).unwrap();
        assert_eq!(catalog().expires(), listing.expires());
        assert!(catalog().project(0, 2, &saved, listing.expires()).is_none());
        let assignment = AssignInput { listing: 10, choice: 0 };
        assert!(!file.exists());
        let preview = catalog().project(0, 2, &saved, Instant::now()).unwrap();
        assert_eq!(preview.new_target.as_deref(), Some("Display 2"));
        assert!(!serde_json::to_string(&preview).unwrap().contains("owner-secret-only"));
        let pending = PreparedConfig::stage_assignment(&paths, catalog(), 0, assignment).unwrap();
        assert!(pending.commit(2, &saved, &Default::default(), || false).is_err());
        assert!(!file.exists());
        let expired = PreparedConfig::stage_assignment(&paths, catalog(), 0, assignment).unwrap();
        let logical = std::cell::Cell::new(listing.expires() - Duration::from_nanos(1));
        assert!(expired.commit_with_clock(2, &saved, &Default::default(), || logical.get(), || {
            logical.set(listing.expires());
            true
        }).is_err());
        assert!(!file.exists());
        let pending = PreparedConfig::stage_assignment(&paths, catalog(), 0, assignment).unwrap();
        let accepted = pending.commit(2, &saved, &Default::default(), || true).unwrap().unwrap();
        assert_eq!(accepted[0].monitor, current.destination_display());
        assert_eq!(accepted[0].label, "Display 2: HDMI 2 (12)");
        assert_eq!(accepted[0].destination, "12");
        assert!(accepted[1..].iter().all(|target| target == &inputs::Target::default()));
    }

    #[test]
    fn saved_assignment_revokes_before_disk_and_never_changes_unrelated_files_or_chords() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new("inert-helper".into(), dir.path().into(), true);
        let file = paths.root.join("monitor-inputs.json");
        let profile = paths.root.join("presence.conf");
        std::fs::write(&profile, "untouched").unwrap();
        let saved = targets();
        let bytes = serde_json::to_vec_pretty(&saved).unwrap();
        std::fs::write(&file, &bytes).unwrap();
        let listing = || InputCatalog::from_native(7, "fake-id".into(),
            "Advertised VCP 0x60 values: 11 12", 2, &saved, Instant::now()).unwrap();
        let pick = AssignInput { listing: 7, choice: 1 };
        let active = std::collections::BTreeMap::from([(crate::shortcuts::FEATURES[0].0.into(), "Ctrl+Alt+A".into())]);
        let rejected = PreparedConfig::stage_assignment(&paths, listing(), 1, pick).unwrap();
        assert!(rejected.commit(2, &saved, &active, || false).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), bytes);

        let staged = PreparedConfig::stage_assignment(&paths, listing(), 1, pick).unwrap();
        let result = staged.commit(2, &saved, &active, || true).unwrap().unwrap();
        assert_eq!(result[1].label, saved[1].label);
        assert_eq!(result[1].shortcut, saved[1].shortcut);
        assert_eq!(inputs::load(&file).unwrap()[1].destination, "12");
        assert_eq!(std::fs::read_to_string(&profile).unwrap(), "untouched");
    }

    #[test]
    fn input_assignment_changes_only_a_listed_destination_and_keeps_saved_label() {
        let mut saved = targets();
        saved[1].label = "Existing".repeat(11);
        let now = Instant::now();
        let catalog = InputCatalog::from_native(3, "fake-id".into(),
            "Advertised VCP 0x60 values: 11 12", 2, &saved, now).unwrap();
        let selected = catalog.apply_assignment(1, AssignInput { listing: 3, choice: 1 }, now).unwrap();
        assert_eq!(selected[1].label, saved[1].label);
        assert_eq!(selected[1].monitor, saved[1].monitor);
        assert_eq!(selected[1].destination, "12");
        assert!(catalog.apply_assignment(0, AssignInput { listing: 3, choice: 1 }, now).is_err());
        assert!(catalog.apply_assignment(1, AssignInput { listing: 3, choice: 2 }, now).is_err());
        assert!(catalog.apply_assignment(1, AssignInput { listing: 2, choice: 1 }, now).is_err());
    }

    #[test]
    fn configuration_catalog_preserves_shortcuts_and_rejects_stale_unadvertised_codes() {
        let now = Instant::now();
        let mut saved = targets();
        saved[1].shortcut = "Ctrl+Alt+1".into();
        let listing = InputCatalog::from_native(3, "owner-only-monitor".into(),
            "Advertised VCP 0x60 values: 11 0F", 2, &saved, now).unwrap();
        assert_eq!(listing.choices(now).unwrap(), ["HDMI 1 (11)", "DisplayPort 1 (0F)"]);
        let mut edit = Configure { listing: 3, input: 1, target: 1, label: " Console ".into() };
        let edited = listing.apply(2, &saved, &edit, now).unwrap();
        assert_eq!(edited[1].shortcut, saved[1].shortcut);
        assert_eq!(edited[1].destination, "0F");
        assert_eq!(edited[1].label, "Console");
        assert_eq!(edited[1].monitor, "owner-only-monitor");
        assert!(edited.iter().enumerate().all(|(idx, target)| idx == 1 || target == &saved[idx]));
        assert!(listing.apply(2, &saved, &edit, now + Duration::from_secs(30)).is_err());
        assert!(listing.apply(3, &saved, &edit, now).is_err());
        let mut moved = saved.clone();
        moved[1].destination = "12".into();
        assert!(listing.apply(2, &moved, &edit, now).is_err());
        edit.input = 2;
        assert!(listing.apply(2, &saved, &edit, now).is_err());
        assert!(InputCatalog::from_native(3, "owner".into(), "Advertised VCP 0x60 values: 11 11", 2, &saved, now).is_none());
    }

    #[test]
    fn monitor_switch_helper_requires_exact_digest_and_stays_pinned_against_replacement() {
        use sha2::{Digest, Sha256};
        let root = tempfile::tempdir().unwrap();
        let agent = root.path().join("pressense.exe");
        let replacement = root.path().join("replacement");
        let desktop = root.path().join("pressense-desktop.exe");
        let bytes = b"inert fixture data, not an executable";
        std::fs::write(&agent, bytes).unwrap();
        assert!(pinned_helper(&agent, &desktop, None).is_err());
        assert!(pinned_helper(&agent, &desktop, Some(&"0".repeat(64))).is_err());
        let digest = hex::encode(Sha256::digest(bytes));
        assert!(pinned_helper(&replacement, &desktop, Some(&digest)).is_err());
        let mut held = pinned_helper(&agent, &desktop, Some(&digest)).unwrap();
        assert!(std::fs::rename(&agent, &replacement).is_err());
        assert!(std::fs::write(&agent, b"replaced").is_err());
        assert!(held.verify_unchanged().is_ok());
        held.mismatch_identity_for_test();
        assert!(held.verify_unchanged().is_err());
        drop(held);
        std::fs::write(&agent, b"replaced").unwrap();
        assert!(pinned_helper(&agent, &desktop, Some(&digest)).is_err());
    }

    #[test]
    fn scoped_input_action_requires_restore_route_owner_receipt_and_current_focus() {
        let scope = Scope::admit(Select { epoch: 2, slot: 1, cycle: false }, 2, &targets()).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        let stop = AtomicBool::new(false);
        for denied in 0..=4 {
            let result = scope.dispatch(until, &stop, || denied != 0, || denied != 1, || denied != 2,
                || denied != 3, || Ok("changed".into()));
            assert_eq!(result.is_ok(), denied == 4);
        }
        assert!(scope.dispatch(until, &stop, || true, || true, || {
            stop.store(true, Ordering::Release);
            true
        }, || true, || panic!("revoked between receipt and native action")).is_err());
    }

    #[test]
    fn old_input_completion_never_overwrites_the_newer_focused_result() {
        let mut reply = None;
        let newer = Reply { request: 2, epoch: 4, outcome: Outcome::InputNotSaved };
        remember_reply(&mut reply, 5, newer);
        remember_reply(&mut reply, 5, Reply { request: 1, epoch: 3, outcome: Outcome::InputSaved });
        remember_reply(&mut reply, 4, Reply { request: 9, epoch: 9, outcome: Outcome::Confirmed });
        assert_eq!(reply, Some((5, newer)));
    }

    #[test]
    fn input_outcome_distinguishes_receipt_from_observed_process_spawn() {
        assert_eq!(Outcome::from_worker(false, false), Outcome::NotLaunched);
        assert_eq!(Outcome::from_worker(true, false), Outcome::SpawnedUnknown);
        assert_eq!(Outcome::from_worker(true, true), Outcome::Confirmed);
    }

    #[test]
    fn input_wire_only_carries_a_typed_saved_slot() {
        use crate::view_settings::{Edit, Request};
        let request = Request { generation: 7, focus_epoch: 13, id: 21, expected_revision: [0; 32],
            edit: Edit::SwitchInput(Select { epoch: 3, slot: 1, cycle: false }) };
        let mut wire = vec![];
        request.write(&mut wire).unwrap();
        assert_eq!(Request::read(wire.as_slice()).unwrap(), request);
        let json = r#"{"switch_input":{"epoch":3,"slot":1,"cycle":false,"path":"not-authorized"}}"#;
        assert!(serde_json::from_str::<Edit>(json).is_err());
        assert_eq!(Reply { request: 1, epoch: 2, outcome: Outcome::SpawnedUnknown }.feedback(),
            "Check the monitor to confirm its input.");
    }

    #[test]
    fn scoped_input_selection_rejects_stale_and_redacts_identifier_shaped_labels() {
        let mut targets = targets();
        let scope = Scope::admit(Select { epoch: 2, slot: 1, cycle: false }, 2, &targets).unwrap();
        assert!(!scope.matches(3, &targets));
        targets[1].destination = "12".into();
        assert!(!scope.matches(2, &targets));
        targets[1].label = "path/fake-id".into();
        let view = Projection::from_owner(3, &targets, false);
        assert_eq!(view.rows[0].label, "Input 2");
        assert!(!serde_json::to_string(&view).unwrap().contains("fake-id"));
    }
}
