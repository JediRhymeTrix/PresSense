use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{firmware::Board, native};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    version: String,
    files: BTreeMap<String, String>,
}

pub struct Assets {
    root: PathBuf,
    index: Index,
}

impl Assets {
    pub fn open(executable: &Path) -> Result<Self, String> {
        let base = if cfg!(target_os = "macos") &&
            executable.ancestors().nth(3).is_some_and(|path| path.ends_with("PresSense.app"))
        {
            executable.ancestors().nth(4)
        } else {
            executable.parent()
        };
        let root = base.ok_or("Could not locate the portable setup bundle.")?.join("setup");
        let expected = option_env!("PRESSENSE_SETUP_INDEX")
            .ok_or("This development build has no packaged setup resources. Use a complete PresSense release archive.")?;
        let raw = native::read(&root.join("files.json"), 8192)
            .map_err(|_| "The setup integrity index could not be read.")?
            .ok_or("The setup folder is missing. Extract the complete portable archive.")?;
        if sha(&raw) != expected {
            return Err("The setup integrity index failed verification. Replace the archive from the private release.".into());
        }
        let index: Index = serde_json::from_slice(&raw).map_err(|_| "Invalid setup index.")?;
        if index.version != env!("CARGO_PKG_VERSION") {
            return Err("The packaged firmware and desktop versions are different.".into());
        }
        Ok(Self { root, index })
    }

    fn checked(&self, name: &str, limit: u64) -> Result<Vec<u8>, String> {
        let path = self.root.join(name);
        let expected = self.index.files.get(name).ok_or("Setup resource is missing in the index.")?;
        if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() <= limit) {
            return Err("A setup resource is missing, linked or too large. Extract a fresh private archive.".into());
        }
        let data = native::read(&path, limit).ok().flatten().ok_or("Could not read a setup resource.")?;
        if sha(&data) != *expected {
            return Err("A setup resource failed its SHA-256 check. Extract a fresh private archive.".into());
        }
        Ok(data)
    }

    pub fn stage_firmware(&self, board: Board) -> Result<tempfile::TempDir, String> {
        let stage = tempfile::tempdir().map_err(|_| "Could not stage private firmware files.")?;
        for (name, cap) in [("firmware.json", 8192), ("bootloader/bootloader.bin", 32768),
            ("partition_table/partition-table.bin", 4096), ("pressense_bridge.bin", 1024 * 1024)]
        {
            let data = self.checked(&format!("{}/{name}", board.target()), cap)?;
            let path = stage.path().join(name);
            fs::create_dir_all(path.parent().ok_or("Invalid staging path.")?)
                .and_then(|()| fs::write(path, data))
                .map_err(|_| "Could not stage verified firmware files.")?;
        }
        Ok(stage)
    }

    pub fn python(&self, root: &Path, cancel: &AtomicBool, report: &mut dyn FnMut(&str)) -> Result<PathBuf, String> {
        let cache = root.join("firmware-runtime");
        let versioned = cache.join(env!("CARGO_PKG_VERSION"));
        let installed = versioned.join("runtime.marker");
        if installed.is_file() &&
            crate::firmware::runtime_check(&installed, cancel).is_ok()
        {
            report("App-managed CPython and esptool 4.9.0 are ready (cached).");
            return Ok(installed);
        }
        if versioned.exists() {
            return Err("The app-managed runtime is incomplete. Use Reset setup tools to remove the stale runtime and try again.".into());
        }
        fs::create_dir_all(&cache).map_err(|_| "The app profile is read-only. Choose a writable location for PresSense.")?;
        let stage = tempfile::tempdir_in(&cache).map_err(|_| "Could not stage the app-managed runtime.")?;
        let venv = stage.path().join("env");
        fs::create_dir(&venv).map_err(|_| "Could not stage setup tools.")?;
        for (step, ms) in [
            ("Preparing pinned CPython 3.12.16 in the app profile.", 1700),
            ("Checking pinned Python dependency hashes against PyPI.", 900),
            ("Preparing Espressif esptool 4.9.0 from its hash-pinned upstream source.", 1300),
        ] {
            report(step);
            delay(ms, cancel)?;
            if crate::lab::get("setup","normal") == "offline" {
                return Err("Could not prepare CPython. The first setup needs access to official GitHub downloads.".into());
            }
        }
        let python = venv.join("runtime.marker");
        fs::write(&python, MARKER).map_err(|_| "Could not prepare the setup tools.")?;
        crate::firmware::runtime_check(&python, cancel)?;
        fs::rename(&venv, &versioned).map_err(|_| "Could not finalize setup tools. Close any other PresSense instance and retry.")?;
        crate::firmware::runtime_check(&installed, cancel)?;
        report("Verified independent app-managed Python 3.12.16 and esptool 4.9.0.");
        Ok(installed)
    }
}

pub fn reset(root: &Path) -> Result<(), String> {
    let versioned = root.join("firmware-runtime").join(env!("CARGO_PKG_VERSION"));
    match fs::remove_dir_all(versioned) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Setup tools could not be reset. Close other PresSense instances and retry.".into()),
    }
}

pub fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub const MARKER: &[u8] = b"private offline setup fixture v1";

pub fn delay(ms: u64, cancel: &AtomicBool) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_millis(ms);
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Setup was cancelled. Start again when the board is ready.".into());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() { return Ok(()); }
        std::thread::sleep(Duration::from_millis(40).min(remaining));
    }
}
