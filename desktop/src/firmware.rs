use std::io::{Seek, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::native;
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

#[derive(Deserialize)]
pub struct Observed {
    pub target: Option<String>,
    pub flash_mib: Option<u8>,
    pub version: Option<String>,
    pub error: Option<String>,
}

pub fn run(
    python: &Path,
    port: &str,
    board: Board,
    update: Option<&Candidate>,
) -> Result<Observed, String> {
    if !python.is_absolute() || !python.is_file() {
        return Err("Choose the absolute path to Python in your ESP-IDF 5.4 environment.".into());
    }
    if port.is_empty() || port == "auto" || port.starts_with('-') {
        return Err("Refresh and select one explicit USB data port in ROM BOOT mode.".into());
    }
    let mut helper = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
    helper
        .write_all(include_bytes!("../../tools/firmware/pressense_flash.py"))
        .map_err(|error| error.to_string())?;
    let mut output = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
    let output_handle = output.reopen().map_err(|error| error.to_string())?;
    let mut command = native::command(python);
    command.arg("-I").arg(helper.path()).stdout(Stdio::from(output_handle));
    let mut image = None;
    let limit = match update {
        None => {
            command.args(["probe", "--port", port]);
            Duration::from_secs(25)
        }
        Some(candidate) => {
            let version = candidate.version.to_string();
            if candidate.channel != Channel::Firmware
                || candidate.target != board.target()
                || !board.verify_app(&candidate.bytes, &version)
            {
                return Err("The candidate image does not match the selected board and version.".into());
            }
            let mut file = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
            file.write_all(&candidate.bytes).map_err(|error| error.to_string())?;
            command
                .args(["update", "--port", port, "--target", board.target(), "--version", &version])
                .arg("--image")
                .arg(file.path())
                .args(["--sha256", &hex::encode(Sha256::digest(&candidate.bytes)), "--confirm-write"]);
            image = Some(file);
            Duration::from_secs(150)
        }
    };
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if started.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if update.is_some() {
                "Firmware maintenance timed out. Verify the board in BOOT mode before retrying."
            } else {
                "No ROM response. Close other serial readers, hold BOOT and tap RESET, then refresh ports."
            }.into());
        }
        // The helper exists only during explicit firmware maintenance.
        std::thread::sleep(Duration::from_millis(50));
    };
    drop(image);
    output.as_file_mut().rewind().map_err(|error| error.to_string())?;
    let bytes = native::read(output.path(), 4096)?.ok_or("The firmware helper returned no result.")?;
    let observed: Observed = serde_json::from_slice(&bytes)
        .map_err(|_| "The firmware helper failed. Check the ESP-IDF Python environment and ROM port.")?;
    if let Some(error) = observed.error {
        return Err(error);
    }
    if !status.success()
        || observed.flash_mib != Some(4)
        || observed.target.as_deref().and_then(Board::from_target).is_none()
    {
        return Err("The ROM did not confirm a supported chip and flash size.".into());
    }
    if let Some(candidate) = update {
        if observed.target.as_deref() != Some(board.target())
            || observed.version.as_deref() != Some(candidate.version.to_string().as_str())
        {
            return Err("The firmware write did not return the expected target and version.".into());
        }
    }
    Ok(observed)
}
