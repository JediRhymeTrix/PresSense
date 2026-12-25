use std::io::Write;
use std::path::Path;
#[path = "firmware_transport.rs"]
mod transport;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::Deserialize;

use crate::setup_runtime;
use crate::updates::{Candidate, Channel};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Board {
    #[default]
    S3,
    C3,
}

impl Board {
    pub fn target(self) -> &'static str {
        match self {
            Self::S3 => "esp32s3",
            Self::C3 => "esp32c3",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::S3 => "ESP32-S3 Super Mini",
            Self::C3 => "ESP32-C3 Super Mini",
        }
    }

    pub fn from_target(target: &str) -> Option<Self> {
        match target {
            "esp32s3" => Some(Self::S3),
            "esp32c3" => Some(Self::C3),
            _ => None,
        }
    }

    pub fn verify_app(self, bytes: &[u8], version: &str) -> bool {
        let id = match self {
            Self::S3 => 9u16,
            Self::C3 => 5u16,
        };
        if !(112..=1024 * 1024).contains(&bytes.len()) {
            return false;
        }
        const APP_DESCRIPTOR: usize = 24 + 8;
        let field = |offset: usize| {
            let start = APP_DESCRIPTOR + offset;
            let data = &bytes[start..start + 32];
            let end = data.iter().position(|byte| *byte == 0)?;
            std::str::from_utf8(&data[..end]).ok()
        };
        bytes[0] == 0xe9
            && (1..=16).contains(&bytes[1])
            && bytes[12..14] == id.to_le_bytes()
            && bytes[APP_DESCRIPTOR..APP_DESCRIPTOR + 4] == 0xABCD5432u32.to_le_bytes()
            && field(48) == Some("pressense_bridge")
            && field(16) == Some(version)
    }
}

#[derive(Clone, Deserialize)]
pub struct Observed {
    pub target: Option<String>,
    pub flash_mib: Option<u8>,
    pub version: Option<String>,
    pub state: Option<String>,
    pub device: Option<String>,
    pub usb: Option<String>,
    pub diagnostic: Option<Diagnostic>,
    pub error: Option<String>,
    pub runtime: Option<String>,
    pub bridge: Option<bool>,
    pub radar_mode: Option<String>,
    pub reports: Option<u16>,
}

#[derive(Clone, Deserialize)]
pub struct Diagnostic {
    phase: String,
    reason: Option<String>,
    write_state: String,
    steps: Vec<Step>,
}

#[derive(Clone, Deserialize)]
struct Step {
    phase: String,
    ms: u64,
}

fn phase_title(phase: &str) -> &'static str {
    match phase {
        "package" => "Package and tool checks",
        "usb_select" => "Select the inspected USB interface",
        "open_port" => "Open the serial port",
        "usb_recheck" => "Verify USB interface continuity",
        "rom_auto" => "Enter and synchronize with ROM automatically",
        "rom_manual" => "Synchronize with ROM in manual BOOT mode",
        "chip_flash" => "Check chip, security and flash geometry",
        "physical_identity" => "Recheck virtual chip identity",
        "factory_recheck" => "Recheck the inspected factory image before writing",
        "factory_read" => "Read factory firmware and partitions",
        "ram_loader" => "Start the RAM loader",
        "flash_preflight" => "Validate the pending flash command",
        "flash_write" => "Erase or write the selected flash region",
        "flash_verify" => "Compare the flash checksum",
        "app_readback" => "Verify the flashed app descriptor",
        "restart" => "Restart the verified bridge",
        "restart_manual" => "Set Bridge to ready to restart the virtual bridge",
        "heartbeat" => "Request the running bridge heartbeat",
        _ => "Unrecognized setup stage",
    }
}

impl Diagnostic {
    fn failure(&self, error: &str) -> String {
        let write = match self.write_state.as_str() {
            "not_started" => "No flash write was started.",
            "may_have_started" => "A write may have started. Identify the board again before any retry.",
            "verified" => "The firmware write passed readback.",
            _ => "The write state is unknown. Identify the board again before any retry.",
        };
        let reason = self.reason.as_deref().unwrap_or("tool_error");
        format!("{} [{reason}]. {error} {write}", phase_title(&self.phase))
    }
}

#[derive(Clone)]
pub struct Inspect {
    pub board: Board,
    pub state: String,
    pub version: Option<String>,
    device: String,
    usb: String,
    auto_boot: bool,
}

impl Inspect {
    pub(crate) fn simulated() -> Self {
        Self { board: Board::S3, state: "pressense".into(), version: Some(env!("CARGO_PKG_VERSION").into()),
            device: String::new(), usb: String::new(), auto_boot: false }
    }

    pub fn recovery_eligible(&self) -> bool {
        self.state == "pressense" && self.version.as_deref() == Some(env!("CARGO_PKG_VERSION"))
    }

    pub fn installed(&self) -> Option<semver::Version> {
        self.version.as_deref().and_then(|value| semver::Version::parse(value.trim_start_matches('v')).ok())
    }
}

fn request(
    python: &Path,
    operation: &str,
    args: &[&str],
    limit: Duration,
    cancel: &AtomicBool,
    mut report: Option<&mut dyn FnMut(&str)>,
) -> Result<Observed, String> {
    if crate::native::simulation_active() { return Err("Firmware access is disabled in simulation.".into()); }
    let data = transport::exchange(python, operation, args, limit, cancel)?;
    let result: Observed = serde_json::from_slice(&data)
        .map_err(|_| "The helper stopped without a valid result. Identify the board again before another write.")?;
    if let Some(diagnostic) = &result.diagnostic {
        if let Some(emit) = report.as_mut() {
            for step in diagnostic.steps.iter().take(40) {
                (*emit)(&format!("Helper +{} ms · {}", step.ms, phase_title(&step.phase)));
            }
        }
        if let Some(error) = &result.error {
            return Err(diagnostic.failure(error));
        }
    }
    if let Some(error) = &result.error {
        return Err(error.clone());
    }
    Ok(result)
}

pub fn runtime_check(python: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let result = request(python, "runtime-check", &[], Duration::from_secs(10), cancel, None)?;
    if result.runtime.as_deref() != Some("ready") {
        return Err("The app-managed firmware helper failed its version check.".into());
    }
    Ok(())
}

pub fn inspect(
    python: &Path, port: &str, auto: bool, cancel: &AtomicBool, report: &mut dyn FnMut(&str),
) -> Result<Inspect, String> {
    // Never pass automatic names or option-shaped arguments to external processes.
    if port.is_empty() || port == "auto" || port.starts_with('-') {
        return Err("Select one virtual USB port.".into());
    }
    let mut args = vec!["--port", port];
    if auto {
        args.push("--auto-boot");
    }
    let checked = request(python, "inspect", &args, Duration::from_secs(30), cancel, Some(report))?;
    let board = checked.target.as_deref().and_then(Board::from_target).ok_or("Unsupported chip in ROM.")?;
    let state = checked.state.ok_or("The installed firmware could not be identified.")?;
    if checked.flash_mib != Some(4) || !["blank", "foreign", "pressense"].contains(&state.as_str()) {
        return Err("The ROM did not confirm the expected 4 MiB flash and factory state.".into());
    }
    Ok(Inspect { board, state, version: checked.version,
        device: checked.device.ok_or("The ROM did not confirm the virtual device identity.")?,
        usb: checked.usb.ok_or("The helper did not confirm the selected USB interface.")?,
        auto_boot: auto,
    })
}

pub struct VerifiedWrite {
    pub version: String,
    pub manual_reset: bool,
}

pub fn program(
    python: &Path,
    port: &str,
    known: &Inspect,
    package: &Path,
    signed: Option<&Candidate>,
    recovery: bool,
    cancel: &AtomicBool,
    report: &mut dyn FnMut(&str),
) -> Result<VerifiedWrite, String> {
    let mut args = vec!["--port", port, "--target", known.board.target(), "--expected-device", &known.device,
        "--expected-usb", &known.usb, "--expected-state", &known.state, "--confirm-write", "--resume-bridge"];
    if known.auto_boot {
        args.push("--auto-boot");
    }
    if let Some(installed) = &known.version {
        args.extend(["--expected-version", installed]);
    }
    if recovery && (!known.recovery_eligible() || signed.is_some()) {
        return Err("Recovery needs the identified same-version PresSense board and its bundled image.".into());
    }
    let image;
    let checksum;
    let version;
    let operation;
    if let Some(candidate) = signed {
        version = candidate.version.to_string();
        if candidate.channel != Channel::Firmware || candidate.target != known.board.target() ||
            known.state != "pressense" || !known.board.verify_app(&candidate.bytes, &version)
        {
            return Err("The signed image does not match the inspected PresSense board and version.".into());
        }
        image = Some(tempfile::NamedTempFile::new().map_err(|_| "Could not stage the signed image.")?);
        image.as_ref().ok_or("Missing signed image.")?.as_file().write_all(&candidate.bytes)
            .map_err(|_| "Could not stage the signed image.")?;
        checksum = setup_runtime::sha(&candidate.bytes);
        args.extend(["--image", image.as_ref().and_then(|file| file.path().to_str())
            .ok_or("The signed image path could not be represented.")?, "--version", &version, "--sha256", &checksum]);
        operation = "update";
    } else {
        version = env!("CARGO_PKG_VERSION").to_owned();
        args.extend(["--package", package.to_str().ok_or("Invalid firmware staging path.")?]);
        if known.state != "pressense" {
            args.push("--initial-install");
        }
        operation = if recovery { "recover" } else { "provision" };
    }
    let timeout = Duration::from_secs(if recovery { 240 } else { 175 });
    let result = request(python, operation, &args, timeout, cancel, Some(report))?;
    if result.version.as_deref() != Some(version.as_str())
        || result.target.as_deref() != Some(known.board.target()) || result.flash_mib != Some(4)
    {
        return Err("Flash readback did not return the expected board and firmware version.".into());
    }
    let manual_reset = result.diagnostic.is_some_and(|d| d.phase == "restart_manual");
    Ok(VerifiedWrite { version, manual_reset })
}

pub fn health(
    python: &Path, port: &str, cancel: &AtomicBool, report: &mut dyn FnMut(&str),
) -> Result<Observed, String> {
    request(python, "health", &["--port", port], Duration::from_secs(12), cancel, Some(report))
}

pub fn contract_test(
    python: &Path, s3: &Path, c3: &Path, cancel: &AtomicBool,
) -> Result<(), String> {
    runtime_check(python, cancel)?;
    transport::package(s3, Board::S3)?;
    transport::package(c3, Board::C3)?;
    println!("Fixture only. Verified setup resources for both boards without the Espressif runtime.");
    Ok(())
}

#[cfg(test)]
impl Inspect {
    // Synthetic output of a successful factory inspection. These opaque bindings
    // represent the chip + partition map and the selected USB interface.
    pub(crate) fn bound_fixture(board: Board) -> Self {
        Self {
            board,
            device: format!("fixture-{}-factory", board.target()),
            usb: format!("fixture-{}-usb", board.target()),
            auto_boot: true,
            ..Self::simulated()
        }
    }

    pub(crate) fn assert_fixture_binding(&self, board: Board) {
        assert_eq!(self.board, board);
        assert_eq!(self.device, format!("fixture-{}-factory", board.target()));
        assert_eq!(self.usb, format!("fixture-{}-usb", board.target()));
        assert!(self.auto_boot);
        assert_eq!(self.state, "pressense");
        assert_eq!(self.version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn recovery_requires_the_exact_bundled_presense_version() {
        let mut inspected = Inspect {
            board: Board::S3, state: "pressense".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()), device: String::new(),
            usb: String::new(), auto_boot: true,
        };
        assert!(inspected.recovery_eligible());
        inspected.version = Some(format!("v{}", env!("CARGO_PKG_VERSION")));
        assert!(!inspected.recovery_eligible());
        inspected.version = Some(env!("CARGO_PKG_VERSION").into());
        for state in ["blank", "foreign"] {
            inspected.state = state.into();
            assert!(!inspected.recovery_eligible());
        }
    }
}
