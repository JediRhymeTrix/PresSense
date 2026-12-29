use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const SLOTS: usize = 6;
pub const BINDINGS: [(&str, &str); SLOTS * 2] = [
    ("input_1", "Switch monitor input 1"),
    ("input_2", "Switch monitor input 2"),
    ("input_3", "Switch monitor input 3"),
    ("input_4", "Switch monitor input 4"),
    ("input_5", "Switch monitor input 5"),
    ("input_6", "Switch monitor input 6"),
    ("input_cycle_1", "Cycle inputs for target 1"),
    ("input_cycle_2", "Cycle inputs for target 2"),
    ("input_cycle_3", "Cycle inputs for target 3"),
    ("input_cycle_4", "Cycle inputs for target 4"),
    ("input_cycle_5", "Cycle inputs for target 5"),
    ("input_cycle_6", "Cycle inputs for target 6"),
];

#[derive(Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Target {
    pub label: String,
    pub monitor: String,
    pub destination: String,
    pub shortcut: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cycle_shortcut: String,
}

impl Target {
    pub fn active(&self) -> bool {
        !self.label.trim().is_empty()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.label.trim().len() > 120 || self.label.chars().any(char::is_control) {
            return Err("Use a single-line menu label up to 120 bytes.".into());
        }
        for value in [&self.monitor, &self.destination, &self.shortcut, &self.cycle_shortcut] {
            if value.len() > 512 || value.chars().any(char::is_control) {
                return Err("Input settings must be single-line and at most 512 bytes.".into());
            }
        }
        if !self.active() {
            return Ok(());
        }
        if cfg!(windows) {
            if self.monitor.trim().is_empty() || !self.monitor.is_ascii() {
                return Err("Select an active monitor.".into());
            }
            let code = self.destination.trim();
            if code.len() != 2 || !code.bytes().all(|byte| byte.is_ascii_hexdigit()) || code == "00" {
                return Err("Scan inputs and select an advertised destination.".into());
            }
        }
        if cfg!(target_os = "macos") && !shortcut_name(self.destination.trim()) {
            return Err("Select a unique BetterDisplay action from Shortcuts.".into());
        }
        Ok(())
    }
}

pub type Targets = [Target; SLOTS];

pub fn group(targets: &Targets, slot: usize) -> Vec<usize> {
    let path = targets[slot].monitor.trim();
    targets.iter().enumerate().filter_map(|(index, target)| {
        (target.active() && !path.is_empty() && path.eq_ignore_ascii_case(target.monitor.trim()))
            .then_some(index)
    }).collect()
}

fn cycle_order(targets: &Targets, slot: usize) -> Result<String, String> {
    let members = group(targets, slot);
    if !members.contains(&slot) || members.len() < 2 {
        return Err("Cycle inputs needs two labeled targets on the same monitor.".into());
    }
    let mut codes = Vec::new();
    for index in members {
        let target = &targets[index];
        if index != slot && !target.cycle_shortcut.trim().is_empty() {
            return Err("Use only one cycle shortcut per monitor.".into());
        }
        let code = target.destination.trim().to_ascii_uppercase();
        if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_hexdigit()) || code == "00" || codes.contains(&code) {
            return Err("Each input in a cycle needs a distinct two-digit input code.".into());
        }
        codes.push(code);
    }
    Ok(codes.join(","))
}

/// Determine which saved hotkeys would operate a different target. The
/// scoped owner must turn over their native registration identities before
/// exposing the new routes. A label-only change does not affect a binding.
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) fn changed_input_hotkeys(before: &Targets, after: &Targets) -> [bool; SLOTS * 2] {
    fn direct(target: &Target) -> Option<(String, String)> {
        target.active().then(|| (target.monitor.trim().to_ascii_lowercase(), target.destination.trim().to_ascii_uppercase()))
    }
    fn cycle(targets: &Targets, owner: usize) -> Option<(String, String)> {
        if !targets[owner].active() { return None; }
        let monitor = targets[owner].monitor.trim().to_ascii_lowercase();
        cycle_order(targets, owner).ok().map(|order| (monitor, order))
    }
    std::array::from_fn(|binding| {
        if binding < SLOTS {
            let left = &before[binding];
            let right = &after[binding];
            (!left.shortcut.trim().is_empty() || !right.shortcut.trim().is_empty())
                && (left.shortcut.trim() != right.shortcut.trim() || direct(left) != direct(right))
        } else {
            let owner = binding - SLOTS;
            let left = before[owner].cycle_shortcut.trim();
            let right = after[owner].cycle_shortcut.trim();
            (!left.is_empty() || !right.is_empty()) && (left != right || cycle(before, owner) != cycle(after, owner))
        }
    })
}

#[cfg(all(windows, any(debug_assertions, pressense_transient), test))]
#[test]
fn only_affected_input_hotkeys_need_new_native_identity() {
    let mut saved = Targets::default();
    for (slot, (monitor, code)) in [("panel-a", "11"), ("panel-a", "12"), ("panel-b", "0F")].into_iter().enumerate() {
        saved[slot] = Target { label: format!("Input {slot}"), monitor: monitor.into(), destination: code.into(),
            shortcut: format!("Ctrl+Alt+{slot}"), cycle_shortcut: String::new() };
    }
    saved[0].cycle_shortcut = "Ctrl+Alt+F1".into();
    let mut next = saved.clone();
    next[0].label = "Console".into();
    next[2].destination = "0f".into();
    assert!(!changed_input_hotkeys(&saved, &next).into_iter().any(|changed| changed));
    next[1].destination = "10".into();
    let changed = changed_input_hotkeys(&saved, &next);
    assert_eq!(changed.iter().enumerate().filter_map(|(index, &yes)| yes.then_some(index)).collect::<Vec<_>>(),
        [1, SLOTS]);
}

pub fn validate_targets(targets: &Targets) -> Result<(), String> {
    for (slot, target) in targets.iter().enumerate() {
        target.validate()?;
        if !target.cycle_shortcut.trim().is_empty() {
            cycle_order(targets, slot)?;
        }
    }
    Ok(())
}

#[cfg(windows)]
pub fn perform_cycle(agent: &Path, targets: &Targets, slot: usize) -> Result<String, String> {
    let order = cycle_order(targets, slot)?;
    let output = command(agent, &["monitor-cycle", targets[slot].monitor.trim(), &order], true)?;
    windows_result(&output)
}

pub fn load(path: &Path) -> Result<Targets, String> {
    let Some(contents) = crate::native::read(path, 24 * 1024)? else {
        return Ok(Targets::default());
    };
    let targets: Targets = serde_json::from_slice(&contents).map_err(|error| error.to_string())?;
    validate_targets(&targets)?;
    Ok(targets)
}

pub fn save(path: &Path, targets: &Targets) -> Result<(), String> {
    validate_targets(targets)?;
    let contents = serde_json::to_vec_pretty(targets).map_err(|error| error.to_string())?;
    crate::native::save_file(path, &contents)
}

pub fn bindings(base: &BTreeMap<String, String>, targets: &Targets) -> BTreeMap<String, String> {
    let mut combined = base.clone();
    for ((key, _), target) in BINDINGS.iter().zip(targets) {
        combined.remove(*key);
        if target.active() && !target.shortcut.trim().is_empty() {
            combined.insert((*key).into(), target.shortcut.clone());
        }
    }
    for ((key, _), target) in BINDINGS[SLOTS..].iter().zip(targets) {
        combined.remove(*key);
        if cfg!(windows) && target.active() && !target.cycle_shortcut.trim().is_empty() {
            combined.insert((*key).into(), target.cycle_shortcut.clone());
        }
    }
    combined
}

pub fn cycle_owner(targets: &Targets, slot: usize) -> Option<usize> {
    let members = group(targets, slot);
    let owner = members.iter().copied().find(|&i| !targets[i].cycle_shortcut.trim().is_empty())
        .or_else(|| if members.len() == 2 { members.first().copied() } else { None })?;
    cycle_order(targets, owner).ok()?;
    Some(owner)
}

pub fn cycle_label(targets: &Targets, owner: usize) -> Option<String> {
    let _ = cycle_order(targets, owner).ok()?;
    let members = group(targets, owner);
    let labels: Vec<_> = members.iter().map(|&i| targets[i].label.trim()).collect();
    Some(if let [first, second] = labels.as_slice() {
        format!("Quick switch: {first} ↔ {second}")
    } else {
        format!("Cycle inputs: {}", labels.join(" → "))
    })
}

pub fn selected(targets: &Targets, epoch: u64, event_epoch: u64, slot: usize) -> Option<&Target> {
    if epoch != event_epoch {
        return None;
    }
    targets.get(slot).filter(|target| target.active())
}

#[cfg(any(windows, target_os = "macos", test))]
pub fn menu_action(id: &str) -> Option<(u64, usize)> {
    let (route, offset) = if let Some(route) = id.strip_prefix("pressense.input.") {
        (route, 0)
    } else if cfg!(windows) {
        (id.strip_prefix("pressense.cycle.")?, SLOTS)
    } else {
        return None;
    };
    let (epoch, slot) = route.split_once('.')?;
    let slot: usize = slot.parse().ok()?;
    (slot < SLOTS).then_some((epoch.parse().ok()?, slot + offset))
}

#[cfg(any(target_os = "macos", test))]
fn unique_shortcut(list: &str, name: &str) -> bool {
    list.lines().filter(|entry| *entry == name).count() == 1
}

fn shortcut_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-')
}

#[cfg(any(windows, target_os = "macos"))]
fn command(exe: &Path, args: &[&str], write: bool) -> Result<String, String> {
    command_checked(exe, args, write, || true, || {})
}

fn command_checked(exe: &Path, args: &[&str], write: bool, admit: impl FnOnce() -> bool,
    launched: impl FnOnce()) -> Result<String, String> {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    if crate::native::simulation_active() { return Err("Display control is disabled in simulation.".into()); }
    #[cfg(windows)]
    let _display = crate::owner::DISPLAY_READ.try_lock().map_err(|_| "Display check busy. Retry shortly.")?;
    // Keep process output bounded at read time and avoid pipe backpressure while awaiting exit.
    let stdout = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
    let stderr = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
    let capture = |file: &tempfile::NamedTempFile| {
        file.reopen().map(Stdio::from).map_err(|error| error.to_string())
    };
    let mut process = crate::native::command(exe);
    process.args(args).stdout(capture(&stdout)?).stderr(capture(&stderr)?);
    let mut child = launch_checked(&mut process, admit, launched)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                // This worker exists only for an explicit check or switch.
                std::thread::park_timeout(Duration::from_millis(40));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if write {
                    "Input request timed out. Check the monitor before retrying."
                } else {
                    "Read-only input check timed out. Check the display connection."
                }.into());
            }
        }
    };
    let output = if status.success() { &stdout } else { &stderr };
    let bytes = crate::native::read(output.path(), 64 * 1024)?.unwrap_or_default();
    let message = String::from_utf8_lossy(&bytes);
    if status.success() {
        Ok(message.trim().to_owned())
    } else {
        let detail: String = message.trim().chars().take(320).collect();
        Err(if detail.is_empty() {
            format!("Display control exited with {status}. Check the connection or action setup.")
        } else {
            detail
        })
    }
}

fn launch_checked(process: &mut std::process::Command, admit: impl FnOnce() -> bool,
    launched: impl FnOnce()) -> Result<std::process::Child, String>
{
    if !admit() { return Err("Monitor input dispatch is no longer authorized.".into()); }
    let child = process.spawn().map_err(|error| format!("Could not start display control. {error}"))?;
    launched();
    Ok(child)
}

#[cfg(all(test, windows))]
#[test]
fn monitor_dispatch_guard_is_adjacent_to_spawn_and_reports_only_actual_launch() {
    let owner = tempfile::tempdir().unwrap();
    let missing = owner.path().join("no-helper.exe");
    let mut command = std::process::Command::new(missing);
    let denied = launch_checked(&mut command, || false, || panic!("denied command cannot spawn"));
    assert_eq!(denied.unwrap_err(), "Monitor input dispatch is no longer authorized.");
    let failed = launch_checked(&mut command, || true, || panic!("failed spawn cannot acknowledge launch"));
    assert!(failed.unwrap_err().contains("Could not start display control"));
}

#[cfg(any(windows, test))]
fn windows_result(output: &str) -> Result<String, String> {
    match output {
        "unchanged" => Ok("The monitor was already on this input (read back).".into()),
        "confirmed" => Ok("The monitor reported the new input.".into()),
        "sent" => Ok("Request sent. New input could not be confirmed after handoff.".into()),
        _ => Err("Unexpected native input result. Check the monitor before retrying.".into()),
    }
}

pub fn availability(agent: &Path, target: &Target) -> Result<String, String> {
    #[cfg(windows)]
    {
        let path = target.monitor.trim();
        if path.is_empty() || !path.is_ascii() {
            return Err("Select an active monitor.".into());
        }
        command(agent, &["monitor-inputs", path], false)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = agent;
        let name = target.destination.trim();
        if !shortcut_name(name) {
            return Err("Select a unique BetterDisplay action from Shortcuts.".into());
        }
        let list = command(Path::new("/usr/bin/shortcuts"), &["list"], false)?;
        if unique_shortcut(&list, name) {
            Ok("Shortcut found. Confirm its monitor and input inside Shortcuts.".into())
        } else {
            Err("Shortcut missing or ambiguous. Use a unique, exact name.".into())
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (agent, target);
        Err("Monitor input switching is unavailable in the KDE backend.".into())
    }
}

#[derive(Default)]
pub struct Discovery {
    pub monitors: Vec<(String, String)>,
    pub scanned: String,
    pub switch_blocked: bool,
    pub choices: Vec<(String, String)>,
    pub pending: Option<String>,
    monitor_result: Option<Result<(), String>>,
}

impl Discovery {
    pub fn finish_monitors(&mut self, result: Result<String, String>) {
        self.monitors.clear();
        self.monitor_result = Some(result.map(|listing| {
            self.monitors = monitors(&listing);
        }));
    }

    pub fn blocks_switch(&self, path: &str) -> bool {
        self.switch_blocked && self.scanned.eq_ignore_ascii_case(path)
    }

    pub fn has_monitor(&self, path: &str) -> bool {
        self.monitors.iter().any(|(_, key)| key == path)
    }

    pub fn monitor_hint(&self, selected: &str) -> String {
        if self.pending.as_deref() == Some("") {
            return "Looking for active monitors…".into();
        }
        match &self.monitor_result {
            None => "Refresh monitors to find connected displays.".into(),
            Some(Err(error)) => format!("Could not list monitors. {error}"),
            Some(Ok(())) if self.monitors.is_empty() =>
                "No unique, active, non-cloned monitors found. Check the connection and refresh.".into(),
            Some(Ok(())) => {
                let count = self.monitors.len();
                let next = if self.has_monitor(selected) {
                    if self.scanned != selected {
                        "Scan inputs for the selected monitor."
                    } else if self.choices.is_empty() {
                        "Review the scan result below."
                    } else {
                        "Choose an advertised input below."
                    }
                } else if selected.is_empty() {
                    "Choose one below to enable Scan inputs."
                } else {
                    "The saved monitor is unavailable. Choose a connected monitor to scan."
                };
                let noun = if count == 1 { "monitor" } else { "monitors" };
                format!("Found {count} {noun}. {next}")
            }
        }
    }
}

#[test]
fn monitor_refresh_reports_each_result_and_requires_selection() {
    let mut discovery = Discovery::default();
    let path = r"\\?\DISPLAY#FIXTURE";
    let listing = r"Office  \\.\DISPLAY1  SDR  \\?\DISPLAY#FIXTURE";
    assert!(!discovery.has_monitor(""));
    assert!(discovery.monitor_hint("").contains("Refresh monitors"));

    discovery.pending = Some(String::new());
    assert_eq!(discovery.monitor_hint(""), "Looking for active monitors…");
    discovery.pending = None;
    discovery.finish_monitors(Ok(listing.into()));
    assert_eq!(discovery.monitor_hint(""), "Found 1 monitor. Choose one below to enable Scan inputs.");
    assert!(!discovery.has_monitor(""));
    assert!(discovery.monitor_hint(r"\\?\DISPLAY#OLD").contains("saved monitor is unavailable"));
    assert!(discovery.has_monitor(path));
    assert_eq!(discovery.monitor_hint(path), "Found 1 monitor. Scan inputs for the selected monitor.");

    discovery = Discovery::default();
    discovery.finish_monitors(Ok(String::new()));
    assert!(discovery.monitor_hint("").contains("No unique, active, non-cloned monitors"));
    assert!(!discovery.has_monitor(path));

    discovery.finish_monitors(Ok(listing.into()));
    discovery.finish_monitors(Err("Read-only input check timed out.".into()));
    assert!(discovery.monitor_hint("").contains("Could not list monitors. Read-only input check timed out."));
    assert!(!discovery.has_monitor(path));
}

pub fn monitors(text: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let Some((name, path)) = line.rsplit_once("  ") else { continue };
        if !path.starts_with(r"\\?\DISPLAY#") || !path.is_ascii() || name.ends_with("  cloned") { continue; }
        let label = name.replace(r"\\.\DISPLAY", "Display ");
        rows.push((label, path.to_owned()));
    }
    let mut seen = std::collections::HashSet::new();
    if rows.iter().any(|(_, path)| !seen.insert(path.to_ascii_lowercase())) { return vec![]; }
    rows
}

pub fn choices(text: &str, windows: bool) -> Vec<(String, String)> {
    if !windows {
        let mut names = std::collections::HashSet::new();
        let mut duplicates = std::collections::HashSet::new();
        for name in text.lines() {
            if !names.insert(name) { duplicates.insert(name); }
        }
        let mut rows: Vec<(String, String)> = names.into_iter()
            .filter(|s| shortcut_name(s) && s.trim() == *s && !duplicates.contains(s) && !s.chars().any(char::is_control))
            .map(|s| (s.into(), s.into())).collect();
        rows.sort();
        return rows;
    }
    let mut lines = text.lines().filter_map(|s| s.strip_prefix("Advertised VCP 0x60 values:"));
    let Some(list) = lines.next() else { return vec![] };
    if lines.next().is_some() { return vec![]; }
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for token in list.split_whitespace() {
        let code = token.to_ascii_uppercase();
        if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_hexdigit()) || code == "00" || !seen.insert(code.clone()) {
            return vec![];
        }
        let value = u8::from_str_radix(&code, 16).expect("validated input byte");
        rows.push((input_code_label(value), code));
    }
    rows
}

fn input_name(code: u8) -> &'static str {
    match code {
        0x0f => "DisplayPort 1", 0x10 => "DisplayPort 2", 0x11 => "HDMI 1", 0x12 => "HDMI 2",
        0x1b => "Possible USB-C", _ => "Unidentified input",
    }
}

pub(crate) fn input_code_label(code: u8) -> String {
    format!("{} ({code:02X})", input_name(code))
}

#[test]
fn discovery_keeps_identity_and_distinguishes_hints_from_readback() {
    let row = r"AW3926QW  \\.\DISPLAY13  SDR  \\?\DISPLAY#A";
    assert_eq!(monitors(row)[0].1, r"\\?\DISPLAY#A");
    assert!(monitors(&format!("{row}\n{row}")).is_empty());
    assert!(monitors(&row.replace("SDR", "SDR  cloned")).is_empty());
    let report = "Switch blocked. Invalid current input 0x0F0F. Use the monitor controls to switch inputs. When available, compare read-only scans on separate inputs.\nAdvertised VCP 0x60 values: 0f 11 12 1b";
    let matched = "Current input: 0f (raw 0x0F0F, matched twice)\nAdvertised VCP 0x60 values: 0f 11 12 1b";
    assert_eq!(choices(matched, true), choices(report, true));
    assert_eq!(choices(matched, true)[0].1, "0F");
    assert_eq!(choices(report, true)[3].0, "Possible USB-C (1B)");
    assert!(choices(&format!("{report} 0F"), true).is_empty());
    assert!(choices(&format!("{report} 0f0f"), true).is_empty());
    assert_eq!(choices("Mac\nMac\nDP\n-bad", false), vec![("DP".to_owned(), "DP".to_owned())]);
}

pub fn list_displays(agent: &Path) -> Result<String, String> {
    #[cfg(windows)]
    {
        command(agent, &["monitors"], false)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = agent;
        command(Path::new("/usr/bin/shortcuts"), &["list"], false)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = agent;
        Err("Active display paths are listed here on Windows.".into())
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) fn inspect_input_monitor_checked(agent: &Path, monitor: &str, admit: impl FnOnce() -> bool,
    launched: impl FnOnce()) -> Result<String, String>
{
    let monitor = monitor.trim();
    if monitor.is_empty() || !monitor.is_ascii() || monitor.len() > 512 || monitor.chars().any(char::is_control) {
        return Err("Select a checked monitor.".into());
    }
    command_checked(agent, &["monitor-inputs", monitor], false, admit, launched)
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) fn perform_saved_checked(agent: &Path, targets: &Targets, slot: usize, cycle: bool,
    admit: impl FnOnce() -> bool, launched: impl FnOnce()) -> Result<(String, bool), String>
{
    let target = targets.get(slot).ok_or("Invalid monitor input slot.")?;
    target.validate()?;
    if !target.active() { return Err("This monitor input target is disabled.".into()); }
    let output = if cycle {
        let order = cycle_order(targets, slot)?;
        command_checked(agent, &["monitor-cycle", target.monitor.trim(), &order], true, admit, launched)?
    } else {
        command_checked(agent, &["monitor-input", target.monitor.trim(), target.destination.trim()], true, admit, launched)?
    };
    windows_result(&output).map(|message| (message, matches!(output.as_str(), "unchanged" | "confirmed")))
}

pub fn perform(agent: &Path, target: &Target) -> Result<String, String> {
    target.validate()?;
    if !target.active() {
        return Err("This monitor input target is disabled.".into());
    }
    #[cfg(windows)]
    {
        let output = command(agent, &[
            "monitor-input", target.monitor.trim(), target.destination.trim(),
        ], true)?;
        windows_result(&output)
    }
    #[cfg(target_os = "macos")]
    {
        availability(agent, target)?;
        command(Path::new("/usr/bin/shortcuts"), &["run", target.destination.trim()], true)
            .map_err(|message| format!("Shortcut did not report success. Check the monitor. {message}"))?;
        Ok("Shortcut completed. Check the new input on the monitor.".into())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (agent, target);
        Err("Monitor input switching is unavailable in the KDE backend.".into())
    }
}

pub fn smoke(agent: &Path) -> Result<(), String> {
    let targets = Targets::default();
    if perform(agent, &targets[0]).is_ok() || selected(&targets, 1, 0, 0).is_some() {
        return Err("Disabled or stale input action was accepted.".into());
    }
    #[cfg(windows)]
    match command(agent, &["monitor-input", "", "--self-test"], false) {
        Err(error) if error.contains("two-digit hexadecimal input value") => {}
        _ => return Err("Native monitor-input entry point did not reject an invalid input.".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_filters_by_monitor_and_rejects_ambiguity() {
        let mut routes = Targets::default();
        for (i, path, code) in [(0, "A", "11"), (1, "B", "12"), (3, "a", "0f")] {
            routes[i].label = code.into();
            routes[i].monitor = path.into();
            routes[i].destination = code.into();
        }
        routes[2].monitor = "A".into();
        routes[0].cycle_shortcut = "Ctrl+Alt+F8".into();
        assert_eq!(cycle_order(&routes, 0).unwrap(), "11,0F");
        assert!(validate_targets(&routes).is_ok());
        let keys = bindings(&BTreeMap::new(), &routes);
        assert_eq!(keys.contains_key("input_cycle_1"), cfg!(windows));
        assert!(bindings(&keys, &Targets::default()).is_empty());
        routes[3].cycle_shortcut = "Ctrl+Alt+F7".into();
        assert!(validate_targets(&routes).is_err());
        routes[3].cycle_shortcut.clear();
        routes[3].destination = "11".into();
        assert!(validate_targets(&routes).is_err());
        routes[3].label.clear();
        assert!(validate_targets(&routes).is_err());
    }

    #[test]
    fn disabled_and_stale_actions_cannot_select_a_target() {
        let mut routes = Targets::default();
        routes[0].label = "Mac USB-C".into();
        routes[0].shortcut = "Ctrl+Alt+F9".into();
        routes[1].shortcut = "Ctrl+Alt+F10".into();
        assert_eq!(selected(&routes, 3, 3, 0).unwrap().label, "Mac USB-C");
        assert!(selected(&routes, 3, 2, 0).is_none());
        assert!(selected(&routes, 3, 3, 1).is_none());
        assert!(selected(&routes, 3, 3, SLOTS).is_none());
        let combined = bindings(&BTreeMap::new(), &routes);
        assert_eq!(combined.get("input_1").map(String::as_str), Some("Ctrl+Alt+F9"));
        assert!(!combined.contains_key("input_2"));
        assert_eq!(menu_action("pressense.input.3.0"), Some((3, 0)));
        assert_eq!(menu_action("pressense.input.3.7"), None);
        assert_eq!(menu_action("pressense.cycle.3.1"), cfg!(windows).then_some((3, SLOTS + 1)));
        assert_eq!(menu_action("pressense.cycle.3.7"), None);
    }

    #[test]
    fn distinguishes_sent_from_confirmed_and_rejects_ambiguous_shortcuts() {
        assert!(windows_result("sent").unwrap().contains("could not be confirmed"));
        assert!(windows_result("confirmed").unwrap().contains("reported"));
        assert!(windows_result("").is_err());
        assert!(unique_shortcut("USB-C to DP\nOther\n", "USB-C to DP"));
        assert!(!unique_shortcut("USB-C to DP\nUSB-C to DP\n", "USB-C to DP"));
        assert!(!unique_shortcut("USB-C to DP backup", "USB-C to DP"));
        assert!(!shortcut_name("--help"));
    }
}

#[cfg(test)]
#[test]
fn quick_switch_needs_two_distinct_saved_inputs_on_one_monitor() {
    let mut targets = Targets::default();
    targets[0] = Target { label: "PC".into(), monitor: "desk".into(), destination: "0F".into(), ..Default::default() };
    assert_eq!(cycle_owner(&targets, 0), None);
    targets[1] = Target { label: "Mac".into(), monitor: "desk".into(), destination: "1B".into(), ..Default::default() };
    assert_eq!(cycle_owner(&targets, 1), Some(0));
    assert_eq!(cycle_label(&targets, 0).as_deref(), Some("Quick switch: PC ↔ Mac"));
    targets[1].cycle_shortcut = "Ctrl+F8".into();
    assert_eq!(cycle_owner(&targets, 0), Some(1));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("monitor-inputs.json");
    targets[0].shortcut = "Ctrl+F7".into();
    save(&path, &targets).unwrap();
    targets[0].shortcut = "Ctrl+F6".into();
    save(&path, &targets).unwrap();
    let reloaded = load(&path).unwrap();
    let registered = bindings(&BTreeMap::new(), &reloaded);
    assert_eq!(crate::shortcuts::action_label("PC", &registered, BINDINGS[0].0), "PC · Ctrl+F6");
    assert_eq!(reloaded[1].cycle_shortcut, "Ctrl+F8");
    targets[1].destination = "0F".into();
    assert_eq!(cycle_owner(&targets, 0), None);

    let mut scan = Discovery::default();
    scan.scanned = "desk".into();
    scan.switch_blocked = true;
    assert!(scan.blocks_switch("DESK"));
    assert!(!scan.blocks_switch("other"));
}
