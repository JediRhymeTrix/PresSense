use std::fs;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::telemetry::{self, Event, Inbox};

pub use crate::profile_fields::DEFAULT_PROFILE;

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub port: String,
    pub overlay: String,
    pub groups: String,
    pub tray: bool,
    pub paused: bool,
    pub shortcuts: std::collections::BTreeMap<String, String>,
    pub lock_grace_ms: u64,
    #[serde(skip_serializing_if = "crate::alerts::Settings::is_default")]
    pub notifications: crate::alerts::Settings,
    #[serde(alias = "start_monitoring")]
    pub start_at_login: bool,
}

#[derive(Clone)]
pub struct Paths {
    pub profile: PathBuf,
    pub prefs: PathBuf,
    pub root: PathBuf,
    pub agent: PathBuf,
    pub portable: bool,
}

impl Paths {
    pub fn new(agent: PathBuf, root: PathBuf, portable: bool) -> Self {
        Self {
            profile: root.join("presence.conf"),
            prefs: root.join("desktop.json"),
            root,
            agent,
            portable,
        }
    }
}

pub fn command(exe: &Path) -> Command {
    let mut command = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command.stdin(Stdio::null()).stderr(Stdio::null());
    command
}

// One desktop process serves one startup mode. Simulation can only tighten this guard.
static SIMULATION: AtomicBool = AtomicBool::new(false);

pub fn isolate_simulation() {
    SIMULATION.store(true, Ordering::Release);
}

pub fn simulation_active() -> bool {
    SIMULATION.load(Ordering::Acquire)
}

fn allowed_offline(command: &Command) -> bool {
    let mut args = command.get_args();
    match args.next().and_then(|s| s.to_str()) {
        Some("replay") => args.next().is_some() && args.next().is_some()
            && args.next().is_some_and(|a| a == "--telemetry") && args.next().is_none(),
        Some("validate" | "preview-strip") => args.count() == 1,
        _ => false,
    }
}

#[test]
fn simulation_command_allowlist() {
    for action in ["live", "record", "camera-test", "cameras", "monitor-input", "monitors",
        "linux-probe", "display-plan", "camera-permission", "flash"] {
        assert!(!allowed_offline(Command::new("absent").arg(action).arg("fixture")));
    }
    assert!(allowed_offline(Command::new("absent").args(["replay", "fixture", "profile", "--telemetry"])));
    assert!(!allowed_offline(Command::new("absent").args(["replay", "fixture", "profile", "--trace-power"])));
}

pub fn output(command: &mut Command) -> Result<Output, String> {
    if SIMULATION.load(Ordering::Acquire) && !allowed_offline(command) {
        return Err("This operation is unavailable in simulation.".into());
    }
    #[cfg(windows)]
    if matches!(command.get_args().next().and_then(|v|v.to_str()),
        Some("monitors" | "monitor-timings" | "display-plan" | "screensaver-status")) {
        return Err("Display queries require a background check.".into());
    }
    let result = command
        .output()
        .map_err(|error| format!("Could not launch the native agent. {error}"))?;
    if result.status.success() {
        return Ok(result);
    }
    Err(format!(
        "Native agent exited with {}. Check its path or profile.",
        result.status
    ))
}

pub fn read(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("Local file exceeds the size limit".into());
    }
    Ok(Some(bytes))
}

// Held across compare, atomic replacement and any paired rollback. All desktop
// profile writers cooperate. An external editor need not honor this lock.
pub struct ProfileWriter { _file: fs::File }

#[cfg(unix)]
impl Drop for ProfileWriter {
    fn drop(&mut self) {
        // A concurrent fork may retain the same open description until exec.
        // End the transaction here instead of waiting for its last descriptor.
        let _ = rustix::fs::flock(&self._file, rustix::fs::FlockOperation::Unlock);
    }
}

#[cfg(all(test, unix))]
#[test]
fn profile_owner_releases_with_duplicate_descriptor() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path().join("unused"), dir.path().into(), true);
    let writer = profile_writer(&paths).unwrap();
    // Model a forked child holding the same open file description until exec.
    let duplicate = writer._file.try_clone().unwrap();
    assert!(profile_writer(&paths).is_err());
    drop(writer);
    let next = profile_writer(&paths).unwrap();
    drop(duplicate);
    assert!(profile_writer(&paths).is_err());
    drop(next);
    assert!(profile_writer(&paths).is_ok());
}

pub fn profile_writer(paths: &Paths) -> Result<ProfileWriter, String> {
    fs::create_dir_all(&paths.root).map_err(|_| "Cannot create the settings directory.")?;
    let mut options = fs::OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let busy = "Settings are busy or read-only. Close other writers, check permissions and retry.";
    let file = options.open(paths.root.join(".profile-writer.lock")).map_err(|_| busy)?;
    #[cfg(unix)]
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)
        .map_err(|_| busy)?;
    Ok(ProfileWriter { _file: file })
}

pub fn save_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    replace_file(path, |file| file.write_all(bytes))
}

fn replace_file(path: &Path, write: impl FnOnce(&mut fs::File) -> std::io::Result<()>) -> Result<(), String> {
    let root = path.parent().ok_or("Invalid output path")?;
    let explain = |e: std::io::Error| format!("Could not save the file. Check free space and write access, then retry ({e}).");
    fs::create_dir_all(root).map_err(explain)?;
    let mut file = tempfile::NamedTempFile::new_in(root).map_err(explain)?;
    write(file.as_file_mut()).map_err(explain)?;
    file.as_file().sync_all().map_err(explain)?;
    file.persist(path).map_err(|e| explain(e.error))?;
    Ok(())
}

#[test]
fn interrupted_profile_write_preserves_committed_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("presence.conf");
    fs::write(&file, b"old profile").unwrap();
    for kind in [std::io::ErrorKind::Interrupted, std::io::ErrorKind::StorageFull] {
        let error = replace_file(&file, |f| {
            f.write_all(b"incomplete")?;
            Err(kind.into())
        }).unwrap_err();
        assert!(error.contains("free space") && error.contains("retry"));
        assert_eq!(fs::read(&file).unwrap(), b"old profile");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    save_file(&file, b"new profile").unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"new profile");
}

fn temporary(bytes: &[u8]) -> Result<tempfile::NamedTempFile, String> {
    let mut file = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
    file.write_all(bytes).map_err(|error| error.to_string())?;
    Ok(file)
}

pub fn with_profile<T>(
    text: &str,
    task: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let file = temporary(text.as_bytes())?;
    task(file.path())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LearnedDisplayRoute { Display(String), Groups(String) }

impl LearnedDisplayRoute {
    pub fn from_preferences(prefs: &Preferences) -> Result<Self, &'static str> {
        match (prefs.overlay.is_empty(), prefs.groups.is_empty()) {
            (false, true) => Ok(Self::Display(prefs.overlay.clone())),
            (true, false) => Ok(Self::Groups(prefs.groups.clone())),
            _ => Err("Select one display route or a display group in Settings before checking learned mode."),
        }
    }

    pub fn capture(&self) -> Result<LearnedDisplaySelection, String> {
        let manifest = match self {
            Self::Display(_) => None,
            Self::Groups(file) => {
                let path = Path::new(file);
                if !path.is_file() { return Err("Choose a regular file for the selected display group.".into()); }
                Some(read(path, 32 * 1024).ok().flatten()
                    .ok_or("The selected display group must be readable and no larger than 32 KiB.")?)
            }
        };
        Ok(LearnedDisplaySelection { route: self.clone(), manifest })
    }

    fn append(&self, command: &mut Command) {
        match self {
            Self::Display(id) => { command.arg("--display").arg(id); }
            Self::Groups(file) => { command.arg("--display-groups").arg(file); }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LearnedDisplaySelection {
    pub route: LearnedDisplayRoute,
    manifest: Option<Vec<u8>>,
}

fn learned_denial(bytes: &[u8]) -> Option<&'static str> {
    let line = std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?;
    match line.strip_suffix('\r').unwrap_or(line).strip_prefix("PS-CALIBRATION-V1 denied ")? {
        "platform" => Some("Learned monitoring is not supported by this native platform build."),
        "profile" => Some("The native monitor rejected the learned profile or its timing."),
        "display-selection" => Some("Select a supported display route or display group in Settings."),
        "display-plan" => Some("The selected display group has a missing or unsupported override."),
        "display-policy" => Some("The chosen display action is not supported with learned monitoring."),
        "camera" => Some("The configured camera policy is not supported with learned monitoring."),
        "unsupported" => Some("The native monitor cannot confirm learned mode for this route."),
        _ => None,
    }
}

// A bounded, non-actuating check of the compiled route. It reports no physical
// bridge identity, backend/session readiness, or observed display result.
pub fn learned_capability(agent: &Path, profile: &Path, port: &str,
                          selection: &LearnedDisplaySelection) -> Result<(), String> {
    let unsupported = || "The native monitor could not confirm learned mode on this route. Saved settings are unchanged.".to_string();
    let changed = || "The selected display group changed. Check learned mode support again before applying.".to_string();
    if simulation_active() { return Err(unsupported()); }
    if selection.route.capture()? != *selection { return Err(changed()); }
    let mut response = tempfile::tempfile().map_err(|_| unsupported())?;
    let output = response.try_clone().map_err(|_| unsupported())?;
    let mut diagnostics = tempfile::tempfile().map_err(|_| unsupported())?;
    let errors = diagnostics.try_clone().map_err(|_| unsupported())?;
    let mut cmd = command(agent);
    cmd.arg("validate-learned").arg(profile).arg(port);
    selection.route.append(&mut cmd);
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::from(output)).stderr(Stdio::from(errors))
        .spawn().map_err(|_| unsupported())?;
    let deadline = Instant::now() + Duration::from_secs(3);
    let success = loop {
        match child.try_wait() {
            Ok(Some(exit)) => break exit.success(),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(unsupported());
            }
        }
    };
    use std::io::Seek;
    response.rewind().map_err(|_| unsupported())?;
    let mut reply = Vec::with_capacity(32);
    response.take(64).read_to_end(&mut reply).map_err(|_| unsupported())?;
    if !success {
        diagnostics.rewind().map_err(|_| unsupported())?;
        let mut denial = Vec::with_capacity(64);
        diagnostics.take(128).read_to_end(&mut denial).map_err(|_| unsupported())?;
        if matches!(denial.as_slice(), b"PS-CALIBRATION-V1 denied wake-route\n" | b"PS-CALIBRATION-V1 denied wake-route\r\n") {
            return Err(format!("The saved USB wake route and learned model must both match {port}. Revalidate this port in Devices, check the USB route in Settings, then recapture and verify. Saved settings are unchanged."));
        }
        return Err(learned_denial(&denial).map_or_else(unsupported, |reason| format!("{reason} Saved settings are unchanged.")));
    }
    if reply != b"PS-CALIBRATION-V1 ready\n" && reply != b"PS-CALIBRATION-V1 ready\r\n" {
        return Err(unsupported());
    }
    if selection.route.capture()? != *selection { return Err(changed()); }
    Ok(())
}

#[test]
fn learned_display_selection_and_denial_are_bounded() {
    let both = Preferences { overlay: "display".into(), groups: "manifest".into(), ..Default::default() };
    assert!(LearnedDisplayRoute::from_preferences(&both).is_err());
    assert!(LearnedDisplayRoute::from_preferences(&Preferences::default()).is_err());
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("routes");
    let route = LearnedDisplayRoute::Groups(file.to_string_lossy().into_owned());
    assert!(route.capture().is_err());
    std::fs::write(&file, "first").unwrap();
    let first = route.capture().unwrap();
    std::fs::write(&file, "second").unwrap();
    assert_ne!(first, route.capture().unwrap());
    std::fs::write(&file, vec![b'X'; 32 * 1024 + 1]).unwrap();
    assert!(route.capture().is_err());
    assert_eq!(learned_denial(b"PS-CALIBRATION-V1 denied camera\r\n"),
        Some("The configured camera policy is not supported with learned monitoring."));
    assert!(learned_denial(b"PS-CALIBRATION-V1 denied unsupported\nprivate path").is_none());
}

pub fn save_profile(paths: &Paths, text: &str) -> Result<(), String> {
    let writer = profile_writer(paths)?;
    if read(&paths.profile, 8192)?.is_some() {
        return Err("A profile was created elsewhere. Reopen PresSense to use it.".into());
    }
    validate_and_write_locked(paths, text, &writer)
}

pub fn validate_and_write_locked(paths: &Paths, text: &str, _writer: &ProfileWriter) -> Result<(), String> {
    if text.len() > 8192 { return Err("Profile exceeds the size limit.".into()); }
    let original = read(&paths.profile, 8192)?;
    let saved = original.as_deref().map(std::str::from_utf8).transpose().map_err(|e| e.to_string())?;
    crate::posture_holdout::protect_ordinary_save(saved, text)?;
    let temp = temporary(text.as_bytes())?;
    output(command(&paths.agent).arg("validate").arg(temp.path()))?;
    if read(&paths.profile, 8192)? != original {
        return Err("The saved radar profile changed during validation. Retry before replacing any settings.".into());
    }
    save_file(&paths.profile, text.as_bytes())
}

pub const DEMO_PROFILE: &str = include_str!("../../tests/fixtures/fast.conf");

pub fn replay(agent: &Path) -> Result<Vec<(u64, Event)>, String> {
    recorded_replay(agent, include_bytes!("../../tests/fixtures/room.replay"),
        DEMO_PROFILE)
}

pub fn read_recording(path: &Path) -> Result<Vec<u8>, String> {
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("gates")) {
        return Err("Choose a continuous replay. A posture fit export has no continuous timeline.".into());
    }
    // Reject directories, device nodes, named pipes and symlinks before opening them.
    let metadata = std::fs::symlink_metadata(path).map_err(|_| "Recording unavailable.")?;
    if !metadata.file_type().is_file() || metadata.len() > 8_000_000 {
        return Err("Choose a regular replay file of at most 8 MB.".into());
    }
    read(path, 8_000_000)?.ok_or_else(|| "Recording unavailable.".into())
}

#[test]
fn recording_import_requires_a_bounded_regular_file() {
    let root = tempfile::tempdir().unwrap();
    let fit = root.path().join("fit.GATES");
    fs::write(&fit, b"0 tick").unwrap();
    assert!(read_recording(&fit).is_err());
    let path = root.path().join("session.replay");
    assert!(read_recording(root.path()).is_err());
    fs::write(&path, b"0 tick").unwrap();
    assert_eq!(read_recording(&path).unwrap(), b"0 tick");
    #[cfg(unix)] {
        let link = root.path().join("indirect");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(read_recording(&link).is_err());
    }
    fs::File::create(&path).unwrap().set_len(8_000_001).unwrap();
    assert!(read_recording(&path).is_err());
}

pub fn recorded_replay(agent: &Path, data: &[u8], config: &str) -> Result<Vec<(u64, Event)>, String> {
    replay_using(agent, data, config, output)
}

#[cfg(windows)]
pub fn replay_bounded(agent: &Path, run: impl FnOnce(&mut Command) -> Result<Output, String>)
    -> Result<Vec<(u64, Event)>, String> {
    replay_using(agent, include_bytes!("../../tests/fixtures/room.replay"), DEMO_PROFILE, run)
}

fn replay_using(agent: &Path, data: &[u8], config: &str,
                run: impl FnOnce(&mut Command) -> Result<Output, String>) -> Result<Vec<(u64, Event)>, String> {
    if data.is_empty() || data.len() > 8_000_000 || data.split(|b| *b == b'\n').count() > 32_768 {
        return Err("Choose a nonempty local replay of at most 8 MB and 32,768 lines.".into());
    }
    let fixture = temporary(data)?;
    // Replay needs only thresholds and timing, even when callers supply a full profile.
    let safe = crate::tuning_model::Draft::load(config).preview_profile();
    let profile = temporary(safe.as_bytes())?;
    let out = run(
        command(agent)
            .arg("replay")
            .arg(fixture.path())
            .arg(profile.path())
            .arg("--telemetry"),
    )?;
    let events: Vec<_> = out
        .stdout
        .split(|byte| *byte == b'\n')
        .filter_map(telemetry::parse)
        .filter(|record| record.0 == 1)
        .map(|(_, stamp, event)| (stamp, event))
        .collect();
    if !matches!(events.first(), Some((0, Event::Attached)))
        || events.len() > 100_000 || !events.iter().any(|(_, e)| matches!(e, Event::Sample(_)))
        || events.windows(2).any(|pair| pair[0].0 > pair[1].0)
    {
        return Err("Native replay returned an invalid event sequence".into());
    }
    Ok(events)
}

pub fn preview(agent: &Path, profile: &str) -> Result<Vec<Vec<Vec<u8>>>, String> {
    preview_using(agent,profile,output)
}

pub fn preview_using(agent:&Path,profile:&str,run:impl FnOnce(&mut Command)->Result<Output,String>) -> Result<Vec<Vec<Vec<u8>>>,String>{
    let temp = temporary(profile.as_bytes())?;
    let out = run(command(agent).arg("preview-strip").arg(temp.path()))?;
    let mut frames = Vec::new();
    for line in out.stdout.split(|byte| *byte == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        if line.first().is_some_and(u8::is_ascii_digit) {
            frames.push(Vec::new());
        } else if let Some(frame) = frames.last_mut() {
            let row = line
                .iter()
                .map(|pixel| {
                    b" .:-=+*#%@"
                        .iter()
                        .position(|level| level == pixel)
                        .map(|i| i as u8)
                })
                .collect::<Option<Vec<_>>>()
                .ok_or("Unexpected native preview sample")?;
            frame.push(row);
        }
    }
    if frames.len() != 21
        || frames
            .iter()
            .any(|frame| frame.len() != 9 || frame.iter().any(|row| row.len() != 32))
    {
        return Err("Unexpected native preview dimensions".into());
    }
    Ok(frames)
}

#[cfg(target_os = "linux")]
pub fn discover(agent: &Path) -> Result<Vec<String>, String> {
    let listing = output(command(agent).arg("serial-ports"))?;
    let text = String::from_utf8_lossy(&listing.stdout);
    Ok(text
        .lines()
        .take(32)
        .filter(|line| line.starts_with("/dev/serial/by-id/"))
        .map(str::to_owned)
        .collect())
}

#[cfg(not(target_os = "linux"))]
pub fn discover(_: &Path) -> Result<Vec<String>, String> {
    if simulation_active() { return Err("Device discovery is disabled in simulation.".into()); }
    let mut list: Vec<_> = serialport::available_ports()
        .map_err(|error| format!("USB discovery failed ({:?})", error.kind))?
        .into_iter()
        .filter_map(|port| match port.port_type {
            serialport::SerialPortType::UsbPort(usb)
                if (usb.vid, usb.pid) == (0x303a, 0x1001)
                    && (!cfg!(target_os = "macos") || port.port_name.starts_with("/dev/cu.")) =>
            {
                Some(port.port_name)
            }
            _ => None,
        })
        .collect();
    list.sort();
    list.dedup();
    Ok(list)
}

pub fn camera_devices(agent: &Path) -> Result<Vec<(String, String)>, String> {
    if simulation_active() { return Err("Device discovery is disabled in simulation.".into()); }
    let out = command(agent)
        .arg("cameras")
        .output()
        .map_err(|error| error.to_string())?;
    if !out.status.success() {
        return Err(match out.status.code() {
            Some(44) => camera_denied(),
            Some(45) => "Camera busy. Close other camera apps and try again.",
            _ if cfg!(windows) || cfg!(target_os = "linux") => "Camera helper is unavailable. Keep the camera subfolder with the extracted PresSense executables.",
            _ => "Could not list cameras. Check the native helper and system camera settings.",
        }.into());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .take(32)
        .filter_map(|line| {
            let (id, label) = line.split_once('\t')?;
            (id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .then(|| (id.into(), label.into()))
        })
        .collect())
}

fn camera_denied() -> &'static str {
    if cfg!(windows) {
        "Camera access was denied. Check Camera access and Let desktop apps access your camera in Windows Settings > Privacy & security > Camera."
    } else if cfg!(target_os = "macos") {
        "Camera access was denied. Allow PresSense in System Settings > Privacy & Security > Camera."
    } else {
        "Camera access was denied. Use an unlocked local Plasma Wayland session and check your video-device ACL or video group."
    }
}

pub fn camera_permission(agent: &Path) -> String {
    if simulation_active() { return "Camera access is disabled in simulation.".into(); }
    if cfg!(windows) {
        return match command(agent).arg("camera-permission").status() {
            Ok(status) if status.success() => {
                "Windows Camera settings opened. Return here and choose Test camera.".into()
            }
            _ => camera_denied().into(),
        };
    }
    match command(agent).arg("camera-permission").status() {
        Ok(status) if status.success() => "Camera access granted. Select the camera and run Test camera.".into(),
        _ => "Camera access has not been granted. Open System Settings > Privacy & Security > Camera, allow PresSense, and try again.".into(),
    }
}

#[cfg(any(windows, test))]
fn camera_progress(output: &str) -> (&'static str, u64, Option<i32>) {
    let mut phase = "worker launch";
    let mut ms = 0;
    let mut wake = None;
    for line in output.lines() {
        let mut words = line.split_whitespace();
        match (words.next(), words.next(), words.next(), words.next()) {
            (Some("stage"), Some(name), Some(time), None) => {
                let Ok(time) = time.parse::<u64>() else { continue };
                phase = match name {
                    "model" => "detector startup",
                    "enumeration" => "device discovery",
                    "activation" => "camera activation",
                    "format" => "video format setup",
                    "first-frame" => "waiting for the first frame",
                    "sampling" => "collecting samples",
                    "release" => "releasing camera",
                    "inference" => "detection after camera release",
                    "finished" => "worker cleanup",
                    _ => continue,
                };
                ms = time;
            }
            (Some("wake"), Some(code), None, None) => wake = code.parse().ok().filter(|n| (40..=43).contains(n)),
            _ => {}
        }
    }
    (phase, ms, wake)
}

#[test]
fn camera_progress_only_reports_known_phases() {
    assert_eq!(camera_progress(""), ("worker launch", 0, None));
    assert_eq!(camera_progress("stage model 1\nstage first-frame 765\nstage private 854\nwake 99"),
        ("waiting for the first frame", 765, None));
    assert_eq!(camera_progress("stage finished 1000\nsleep 41\nwake 40"), ("worker cleanup", 1000, Some(40)));
}

#[cfg(any(windows, test))]
fn exposure_counts(output: &str) -> Option<[u8; 4]> {
    let mut items = output.lines().take(20).find_map(|line| line.strip_prefix("exposure "))?.split_whitespace();
    let mut counts = [0; 4];
    for count in &mut counts { *count = items.next()?.parse().ok()?; }
    let [seen, dark, dim, accepted] = counts;
    if items.next().is_some() || seen > 24 || dark > seen || dim > seen - dark || accepted > 3 || accepted > seen - dark {
        return None;
    }
    Some(counts)
}

#[derive(Default, serde::Serialize)]
pub struct CameraTiming {
    elapsed_ms: u64,
    status: &'static str,
    stages: Vec<(&'static str, u64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exposure: Option<[u8; 4]>,
}

#[cfg(any(windows, test))]
fn timings(output: &str, elapsed_ms: u64, code: Option<i32>) -> CameraTiming {
    let status = match code {
        Some(40..=43) => "completed",
        Some(44) => "denied",
        Some(45) => "busy",
        Some(46) => "missing",
        Some(47) => "timeout",
        _ => "unavailable",
    };
    let mut stages = Vec::new();
    for line in output.lines().take(16) {
        let (stage, time, _) = camera_progress(line);
        if stage != "worker launch" && time <= 60000 {
            stages.push((stage, time));
        }
    }
    CameraTiming { elapsed_ms, status, stages, exposure: exposure_counts(output) }
}

#[test]
fn timing_snapshot_filters_device_text_and_outcomes() {
    assert_eq!(exposure_counts("exposure 6 3 2 3"), Some([6, 3, 2, 3]));
    assert_eq!(exposure_counts("exposure 6 3 2 4"), None);
    assert_eq!(exposure_counts("exposure private 2 3 4"), None);
    let timing = timings("stage enumeration 220\nstage sampling 1719\nstage private 12\nwake 40\ndevice private", 2063, Some(47));
    let data = serde_json::to_value(timing).unwrap();
    assert_eq!(data, serde_json::json!({"elapsed_ms":2063,"status":"timeout",
        "stages":[["device discovery",220],["collecting samples",1719]]}));
}

pub fn test_camera(agent: &Path, device: &str, sleep: u64, wake: u64, _timing: &mut CameraTiming) -> String {
    if simulation_active() { return "Camera access is disabled in simulation.".into(); }
    let start = Instant::now();
    #[cfg(not(windows))]
    let run = |level: u64| {
        command(agent)
            .args(["camera-test", device, &level.to_string()])
            .status()
            .ok()
            .and_then(|status| status.code())
    };
    let describe = |status| {
        match status {
        Some(40) => "person detected",
        Some(41) => "no person detected",
        Some(42) => "too dark. Open the shutter or improve lighting",
        Some(43) => "uncertain. Check seating, framing and sensitivity",
        Some(44) => camera_denied().trim_end_matches('.'),
        Some(45) => "busy. Close other apps using the selected camera",
        Some(46) => "camera missing. Reconnect it and choose it again",
        Some(47) => "camera timed out. Check the data connection or use another camera",
        _ if cfg!(windows) => "camera or detector unavailable. Check the connection and keep the camera subfolder with the extracted app",
        _ if cfg!(target_os = "linux") => "camera or detector unavailable. Use a USB V4L2 camera with YUYV streaming and keep the camera subfolder with the extracted app",
        _ => "camera unavailable",
    }
    };
    #[cfg(windows)]
    {
        let Ok(out) = command(agent).args(["camera-test", device, &sleep.to_string(), &wake.to_string()]).output() else {
            return "Could not start the camera test. Check the extracted app files.".into();
        };
        let status = out.status.code();
        let elapsed = start.elapsed().as_millis();
        let progress = String::from_utf8_lossy(&out.stdout);
        *_timing = timings(&progress, elapsed as u64, status);
        let (phase, ms, second) = camera_progress(&progress);
        if status == Some(47) {
            let hint = match phase {
                "collecting samples" => "The first sample arrived. The remaining burst did not finish.",
                "releasing camera" | "detection after camera release" | "worker cleanup" => "Capture ended. Processing or cleanup took too long.",
                _ => "Check the selected camera and whether another app is using it.",
            };
            return format!("Camera timeout after {elapsed} ms during {phase} (worker stage at {ms} ms). {hint} No automatic retry.");
        }
        let mut detail = "";
        if let Some([seen, dark, dim, stable]) = _timing.exposure {
            if seen == 0 {
                return format!("No video frames reached PresSense ({elapsed} ms). Check the selected device and USB connection.");
            }
            if status == Some(42) && seen == dark {
                return format!("Camera feed stayed too dark to use ({elapsed} ms). Open the shutter, check the camera angle and add light.");
            }
            if status == Some(43) && stable < 2 {
                return format!("Camera frames did not stabilize during startup ({elapsed} ms). Let the camera settle, then try again.");
            }
            if dim > 0 && stable >= 2 { detail = " Low light was usable."; }
        }
        if sleep != wake && matches!(status, Some(40..=43)) {
            return format!("One camera test ({elapsed} ms). Sleep · {}. Wake · {}.{detail}", describe(status), describe(second));
        }
        format!("Camera test ({elapsed} ms) · {}.{detail}", describe(status))
    }
    #[cfg(not(windows))]
    {
        let status = run(sleep);
        let elapsed = start.elapsed().as_millis();
        if sleep != wake && matches!(status, Some(40..=43)) {
            let start_wake = Instant::now();
            let second = run(wake);
            format!(
                "Sleep check ({elapsed} ms) — {}. Wake check ({} ms) — {}.",
                describe(status),
                start_wake.elapsed().as_millis(),
                describe(second)
            )
        } else {
            format!("Camera test ({elapsed} ms) — {}.", describe(status))
        }
    }
}

pub struct Live {
    #[cfg(test)]
    pub reject_controls: &'static str,
    pub alerts: Option<crate::alerts::Worker>,
    child: Child,
    pub inbox: Arc<Mutex<Inbox>>,
    pub finished: Arc<AtomicBool>,
    pub stale: Duration,
    launch_route: Preferences,
    pub display_policy: &'static str,
}

pub(crate) fn receive_telemetry(
    mut reader: BufReader<impl Read>,
    publish: &Mutex<Inbox>,
    mut repaint: impl FnMut(),
) {
    use std::io::BufRead;
    let mut buffer = Vec::with_capacity(256);
    while matches!(telemetry::line(&mut reader, &mut buffer), Ok(true)) {
        // Wait out all in-flight summaries, even across rapid off/on/off/on.
        if buffer == b"PSN0\n" || buffer == b"PSN0\r\n" {
            if let Ok(mut inbox) = publish.lock() {
                inbox.pending_alert_stops = inbox.pending_alert_stops.saturating_sub(1);
            }
            continue;
        }
        if let Some(sample) = crate::alerts::Sample::parse(&buffer, Instant::now()) {
            if let Ok(mut inbox) = publish.lock() {
                if inbox.pending_alert_stops == 0 { sample.enqueue(&mut inbox.alerts); }
            }
            continue;
        }
        if let Some((epoch, stamp, calibration)) = telemetry::parse_calibration(&buffer) {
            let accepted = publish.lock().is_ok_and(|mut inbox| inbox.accept_calibration(epoch, stamp, calibration));
            if accepted { repaint(); }
            continue;
        }
        let Some((epoch, stamp, event)) = telemetry::parse(&buffer) else {
            if let Ok(mut inbox) = publish.lock() { inbox.break_calibration_pair(); }
            continue;
        };
        let Ok(mut inbox) = publish.lock() else { continue };
        let now = Instant::now();
        if !inbox.accept_wire(epoch, stamp, now, event) {
            continue;
        }
        // The agent flushes frame + detail together. Never wait for more pipe data
        // or consume another epoch, timestamp, or control event as a pair.
        if matches!(event, Event::Sample(_)) {
            let bytes = reader.buffer();
            if let Some(end) = bytes.iter().take(256).position(|b| *b == b'\n') {
                if let Some((e, t, detail @ Event::Detail(_))) = telemetry::parse(&bytes[..=end]) {
                    if (e, t) == (epoch, stamp) {
                        inbox.accept_wire(epoch, stamp, now, detail);
                        reader.consume(end + 1);
                    }
                }
            }
        }
        // Native puts calibration immediately after detail. If it is already
        // buffered, publish the complete record under one lock and repaint only
        // once. A split line stays on the existing checked fallback path.
        if matches!(event, Event::Sample(_) | Event::Detail(_)) {
            let bytes = reader.buffer();
            if let Some(end) = bytes.iter().take(256).position(|b| *b == b'\n') {
                if let Some((e, t, calibration)) = telemetry::parse_calibration(&bytes[..=end]) {
                    if (e, t) == (epoch, stamp) && inbox.accept_calibration(e, t, calibration) {
                        reader.consume(end + 1);
                    }
                }
            }
        }
        drop(inbox);
        repaint();
    }
}

#[test]
fn native_calibration_is_exposed_only_after_current_frame_and_detail() {
    const FRAME: &str = "PS2 1 100 frame present 2 1 0 4 90 0 0 0 0 0 0 0 0 70 0 0 0 0 0 0\n";
    const DETAIL: &str = "PS2 1 100 detail no-evidence away 59700 none\n";
    const CALIBRATION: &str = "PS2 1 100 calibration active sit away 500\n";
    for (capacity, middle, accepted) in [
        (8192, DETAIL, true),
        (FRAME.len() + 3, DETAIL, true),
        (100, DETAIL, true), // DETAIL line crosses the buffer boundary
        (8192, "", false),
        (8192, "PS2 1 100 detail no-evidence away 59700 none\ninjected noise\n", false),
        (8192, "PS2 1 100 detail no-evidence away 59700 none\nPS2 2 100 lost\n", false),
        (8192, "PS2 1 100 detail no-evidence away 59700 none\nPS2 2 100 calibration active sit none 0\n", false),
    ] {
        let inbox = Mutex::new(Inbox::default());
        inbox.lock().unwrap().set_view(true);
        let input = format!("PS2 1 95 attached\n{FRAME}{middle}{CALIBRATION}");
        receive_telemetry(BufReader::with_capacity(capacity, input.as_bytes()), &inbox, || {});
        let actual = inbox.lock().unwrap().sensor.observation(Instant::now(), Duration::from_secs(1)).calibration;
        assert_eq!(actual.is_some(), accepted);
        if let Some((_, actual)) = actual {
            assert_eq!(actual.mode, telemetry::CalibrationMode::Active);
            assert_eq!(actual.pose, Some("sit"));
            assert_eq!(actual.pending, Some("away"));
        }
    }
}

#[test]
fn buffered_frame_detail_and_calibration_publish_in_one_tracking_wake() {
    let inbox = Mutex::new(Inbox::default());
    let now = Instant::now();
    inbox.lock().unwrap().set_view(true);
    inbox.lock().unwrap().accept(1, now, Event::Attached);
    let record = concat!(
        "PS2 1 100 frame present 2 1 0 4 90 0 0 0 0 0 0 0 0 70 0 0 0 0 0 0\n",
        "PS2 1 100 detail no-evidence away 59700 none\n",
        "PS2 1 100 calibration active sit away 500\n",
    );
    let mut wakes = 0;
    receive_telemetry(BufReader::new(record.as_bytes()), &inbox, || {
        wakes += 1;
        let observation = inbox.lock().unwrap().sensor.observation(Instant::now(), Duration::from_secs(1));
        assert!(observation.frame.is_some() && observation.detail.is_some() && observation.calibration.is_some());
    });
    assert_eq!(wakes, 1);
}

#[test]
fn buffered_detail_shares_a_wake_without_waiting_or_losing_events() {
    const FRAME: &str = "PS2 1 100 frame present 2 1 0 4 90 0 0 0 0 0 0 0 0 70 0 0 0 0 0 0\n";
    const DETAIL: &str = "PS2 1 100 detail no-evidence away 59700 none\n";
    for (tail, capacity, active, expected, detail) in [
        (DETAIL, 8192, true, 1, true),
        (DETAIL, FRAME.len() + 3, true, 2, true),
        (DETAIL, 8192, false, 0, false),
        ("PS2 2 100 detail no-evidence away 59700 none\n", 8192, true, 1, false),
        ("PS2 1 101 detail no-evidence away 59700 none\n", 8192, true, 2, true),
        ("PS2 1 100 lost\n", 8192, true, 2, false),
        ("PS2 1 100 detail", 8192, true, 1, false),
    ] {
        let inbox = Mutex::new(Inbox::default());
        inbox.lock().unwrap().set_view(active);
        inbox.lock().unwrap().accept(1, Instant::now(), Event::Attached);
        let input = format!("{FRAME}{tail}");
        let mut calls = 0;
        receive_telemetry(BufReader::with_capacity(capacity, input.as_bytes()), &inbox, || {
            assert!(inbox.try_lock().is_ok());
            calls += 1;
        });
        assert_eq!(calls, expected, "{tail}");
        assert_eq!(inbox.lock().unwrap().sensor.detail.is_some(), detail, "{tail}");
    }
}

impl Live {
    // A profile reload cannot replace the serial port or display arguments of this child.
    fn snapshot_route(prefs: &Preferences) -> Preferences {
        Preferences {
            port: prefs.port.clone(),
            overlay: prefs.overlay.clone(),
            groups: prefs.groups.clone(),
            ..Default::default()
        }
    }

    pub fn launch_route(&self) -> &Preferences {
        &self.launch_route
    }

    #[cfg(test)]
    pub fn control_fixture(prefs: &Preferences, display_policy: &'static str, log: &Path) -> Self {
        // An inert pipe sink records control bytes without running a device backend.
        #[cfg(windows)]
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "native::control_sink"]).env("PRESSENSE_TEST_SINK", log)
            .stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        #[cfg(unix)]
        let child = Command::new("/bin/cat").stdin(Stdio::piped())
            .stdout(fs::File::create(log).unwrap()).spawn().unwrap();
        Self {
            reject_controls: "",
            alerts: None,
            child,
            inbox: Arc::new(Mutex::new(Inbox::default())),
            finished: Arc::new(AtomicBool::new(false)),
            stale: Duration::from_secs(1),
            launch_route: Self::snapshot_route(prefs),
            display_policy,
        }
    }

    pub fn start(
        paths: &Paths,
        prefs: &Preferences,
        stale: Duration,
        display_policy: &'static str,
        ctx: &egui::Context,
    ) -> Result<Self, String> {
        Self::start_internal(paths, prefs, stale, display_policy, ctx, None)
    }

    pub fn start_verified_preview(paths: &Paths, prefs: &Preferences, stale: Duration, ctx: &egui::Context,
                                  board: &str, firmware: &str) -> Result<Self, String> {
        if !cfg!(windows) { return Err("Bridge-verified learned capture is unavailable on this platform build.".into()); }
        Self::start_internal(paths, prefs, stale, "Verified capture only", ctx, Some((board, firmware)))
    }

    fn start_internal(paths: &Paths, prefs: &Preferences, stale: Duration, display_policy: &'static str,
                      ctx: &egui::Context, capture_identity: Option<(&str, &str)>) -> Result<Self, String> {
        serial_ready()?;
        if SIMULATION.load(Ordering::Acquire) {
            return Err("Simulation cannot start a live agent.".into());
        }
        if !crate::platform::live_supported() {
            return Err("Live monitoring on Linux requires a KDE Plasma Wayland login. Replay is available here.".into());
        }
        if prefs.port.is_empty() {
            return Err("Select a serial data port in Devices.".into());
        }
        let alerts = prefs.notifications;
        let launch_route = Self::snapshot_route(prefs);
        let prefs = &launch_route;
        let mut agent = command(&paths.agent);
        if let Some((board, firmware)) = capture_identity {
            if !prefs.overlay.is_empty() || !prefs.groups.is_empty() {
                return Err("A verified capture may not control a display.".into());
            }
            agent.arg("record-verified").arg(&prefs.port).arg(board).arg(firmware);
        } else {
            agent.arg("live").arg(&prefs.port).arg(&paths.profile);
            if !prefs.overlay.is_empty() && !prefs.groups.is_empty() {
                return Err("Choose a single display or a group manifest in Settings.".into());
            }
            if !prefs.groups.is_empty() {
                agent.arg("--display-groups").arg(&prefs.groups);
            } else if !prefs.overlay.is_empty() {
                agent.arg("--display").arg(&prefs.overlay);
            }
        }
        let mut child = agent
            .arg("--telemetry")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| error.to_string())?;
        let pipe = child
            .stdout
            .take()
            .ok_or("Native telemetry pipe is unavailable")?;
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let finished = Arc::new(AtomicBool::new(false));
        let publish = inbox.clone();
        let exited = finished.clone();
        let repaint = ctx.clone();
        let reader = thread::Builder::new()
            .name("pressense-telemetry".into())
            .spawn(move || {
                receive_telemetry(BufReader::new(pipe), &publish, || repaint.request_repaint());
                exited.store(true, Ordering::Release);
                repaint.request_repaint();
            });
        if let Err(error) = reader {
            retire(move || finish_child(&mut child));
            return Err(error.to_string());
        }
        let mut live = Self {
            #[cfg(test)]
            reject_controls: "",
            alerts: None,
            child,
            inbox,
            finished,
            stale,
            launch_route,
            display_policy,
        };
        if capture_identity.is_none() {
            if let Err(error) = live.configure_alerts(alerts, ctx) {
                retire(move || drop(live));
                return Err(error);
            }
        }
        Ok(live)
    }

    pub fn configure_alerts(&mut self, settings: crate::alerts::Settings, ctx: &egui::Context) -> Result<(), String> {
        if !settings.enabled() {
            if let Some(worker) = self.alerts.take() {
                drop(worker);
                ctx.request_repaint();
                {
                    let mut inbox = self.inbox.lock().map_err(|_| "Telemetry state is unavailable")?;
                    inbox.alerts.clear();
                    inbox.pending_alert_stops += 1;
                }
                self.control('n')?;
            }
        } else if let Some(worker) = &self.alerts {
            worker.configure(settings);
        } else {
            let worker = crate::alerts::Worker::start(settings, self, ctx.clone())?;
            self.control('N')?;
            self.alerts = Some(worker);
        }
        Ok(())
    }

    pub fn control(&mut self, command: char) -> Result<(), String> {
        #[cfg(test)]
        if self.reject_controls.contains(command) {
            return Err(format!("Rejected {command}"));
        }
        let pipe = self
            .child
            .stdin
            .as_mut()
            .ok_or("Control pipe already closed")?;
        writeln!(pipe, "{command}").map_err(|error| error.to_string())
    }

    pub fn view(&mut self, active: bool) -> Result<(), String> {
        let epoch = self
            .inbox
            .lock()
            .map_err(|_| "Telemetry state is unavailable")?
            .set_view(active);
        if let Some(epoch) = epoch {
            let pipe = self
                .child
                .stdin
                .as_mut()
                .ok_or("Control pipe already closed")?;
            let sent = if epoch == 0 {
                writeln!(pipe, "U")
            } else {
                writeln!(pipe, "S {epoch}")
            };
            sent.map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

static RETIRING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static STALLED: AtomicBool = AtomicBool::new(false);

pub fn serial_ready() -> Result<(), String> {
    if STALLED.load(Ordering::Acquire) {
        Err("The previous helper could not close. Use your system’s process manager to close PresSense. Confirm its radar helper has exited before reopening.".into())
    } else if retiring() {
        Err("Monitoring is still stopping. Wait for the previous connection to close.".into())
    } else {
        Ok(())
    }
}

pub fn retiring() -> bool {
    RETIRING.load(Ordering::Acquire) != 0 || STALLED.load(Ordering::Acquire)
}

pub fn retire(work: impl FnOnce() + Send + 'static) {
    retire_then(work, || {});
}

pub fn retire_then(work: impl FnOnce() + Send + 'static, done: impl FnOnce() + Send + 'static) {
    RETIRING.fetch_add(1, Ordering::AcqRel);
    thread::spawn(move || {
        work();
        RETIRING.fetch_sub(1, Ordering::Release);
        done();
    });
}

pub fn finish_child(child: &mut Child) {
    drop(child.stdin.take());
    for (terminate, wait) in [(false, 600), (true, 400)] {
        if terminate { let _ = child.kill(); }
        let deadline = Instant::now() + Duration::from_millis(wait);
        while Instant::now() < deadline {
            match child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => thread::sleep(Duration::from_millis(15)),
                Err(_) => break,
            }
        }
    }
    STALLED.store(true, Ordering::Release);
}

impl Drop for Live {
    fn drop(&mut self) {
        drop(self.alerts.take());
        finish_child(&mut self.child);
    }
}


#[test]
fn process_exit_before_replace_keeps_original_profile() {
    const CHILD: &str = "PRESSENSE_TEST_PROFILE_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let paths = Paths::new("unused".into(), std::env::current_dir().unwrap(), true);
        let _guard = profile_writer(&paths).unwrap();
        let _ = replace_file(&paths.profile, |file| {
            file.write_all(b"unfinished")?;
            file.sync_all()?;
            std::process::exit(78);
        });
        panic!("interruption fixture did not run");
    }
    let root = tempfile::tempdir().unwrap();
    let paths = Paths::new("unused".into(), root.path().into(), true);
    fs::write(&paths.profile, b"previous").unwrap();
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "native::process_exit_before_replace_keeps_original_profile"])
        .current_dir(root.path()).env(CHILD, "1").output().unwrap();
    assert_eq!(result.status.code(), Some(78));
    let _guard = profile_writer(&paths).unwrap();
    assert_eq!(fs::read(&paths.profile).unwrap(), b"previous");
}

#[test]
fn review_live_unsubscribe_without_monitor_restart() {
    const KEY: &str = "PRESSENSE_TEST_CONTROL_LOG";
    if let Some(log) = std::env::var_os(KEY) {
        std::io::copy(&mut std::io::stdin(), &mut fs::File::create(log).unwrap()).unwrap();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("commands");
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "native::review_live_unsubscribe_without_monitor_restart"])
        .env(KEY, &log).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let pid = child.id();
    let mut live = Live {
        reject_controls: "", alerts: None, child, inbox: Default::default(), finished: Default::default(),
        stale: Duration::from_secs(1), launch_route: Preferences::default(), display_policy: "",
    };
    let ctx = egui::Context::default();
    let now = Instant::now();
    let mut rules = vec![serde_json::json!({}); 9];
    rules[0] = serde_json::json!({"toast": true});
    let on = serde_json::from_value(serde_json::Value::Array(rules)).unwrap();
    live.inbox.lock().unwrap().trace.begin(now);
    live.configure_alerts(Default::default(), &ctx).unwrap();
    live.configure_alerts(on, &ctx).unwrap();
    live.configure_alerts(on, &ctx).unwrap();
    live.view(false).unwrap();
    assert!(live.alerts.is_some());
    live.configure_alerts(Default::default(), &ctx).unwrap();
    assert!(live.alerts.is_none(), "idle worker is still running");
    live.configure_alerts(Default::default(), &ctx).unwrap();
    live.configure_alerts(on, &ctx).unwrap();
    assert!(live.alerts.is_some());
    assert_eq!(live.child.id(), pid);
    assert!(live.inbox.lock().unwrap().trace.recording(now));
    drop(live);
    assert_eq!(fs::read_to_string(log).unwrap(), "N\nn\nN\n");
}

#[test]
fn review_rapid_resubscribe_discards_buffered_frames() {
    let inbox = Mutex::new(Inbox::default());
    inbox.lock().unwrap().pending_alert_stops = 2;
    let stale = "PSN1 1 3 2000 0 0 0 0\n";
    let wire = format!("{stale}PSN0\r\n{stale}PSN0\nPSN1 2 1 0 0 0 0 0\n");
    receive_telemetry(BufReader::new(wire.as_bytes()), &inbox, || {});
    let data = inbox.lock().unwrap();
    assert_eq!(data.pending_alert_stops, 0);
    assert_eq!(data.alerts.len(), 1);
}

#[cfg(windows)]
#[test]
fn control_sink() {
    let Some(path) = std::env::var_os("PRESSENSE_TEST_SINK") else { return };
    let mut bytes = Vec::new();
    std::io::stdin().take(256).read_to_end(&mut bytes).unwrap();
    std::fs::write(path, bytes).unwrap();
}
