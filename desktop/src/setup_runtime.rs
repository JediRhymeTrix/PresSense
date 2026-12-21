use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{firmware::Board, native};

const PYTHON: &str = "cpython-3.12.16";
const WHEELS: &[u8] = include_bytes!("../resources/setup-wheels.txt");
const ESPTOOL: &[u8] = include_bytes!("../resources/setup-esptool.txt");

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
        let installed = python_in(&versioned);
        if installed.is_file() &&
            crate::firmware::runtime_check(&installed, cancel).is_ok()
        {
            report("App-managed CPython and esptool 4.9.0 are ready (cached).");
            return Ok(installed);
        }
        if versioned.exists() {
            return Err("The app-managed runtime is incomplete. Use Reset setup tools to remove the stale runtime and try again.".into());
        }
        let name = if cfg!(windows) { "uv.exe" } else { "uv" };
        self.checked(name, 80 * 1024 * 1024)?;
        let uv = self.root.join(name);
        fs::create_dir_all(&cache).map_err(|_| "The app profile is read-only. Choose a writable location for PresSense.")?;
        let stage = tempfile::tempdir_in(&cache).map_err(|_| "Could not stage the app-managed runtime.")?;
        let venv = stage.path().join("env");
        let lock = stage.path().join("wheels.txt");
        let tool = stage.path().join("esptool.txt");
        fs::write(&lock, WHEELS).and_then(|()| fs::write(&tool, ESPTOOL))
            .map_err(|_| "Could not stage the pinned dependency lists.")?;
        let command = || {
            let mut invocation = local_command(&uv);
            invocation.current_dir(stage.path())
                .env("UV_PYTHON_INSTALL_DIR", cache.join("python"))
                .env("UV_CACHE_DIR", cache.join("downloads"))
                .args(["--no-config", "--no-progress"]);
            invocation
        };
        report("Preparing pinned CPython 3.12.16 in the app profile.");
        run(command().args(["venv", "--managed-python", "--relocatable", "--python", PYTHON]).arg(&venv),
            Duration::from_secs(150), cancel, "Could not prepare CPython. The first setup needs access to official GitHub downloads.")?;
        let python = python_in(&venv);
        let install = || {
            let mut call = command();
            call.args(["pip", "install", "--require-hashes", "--no-deps", "--index-url",
                "https://pypi.org/simple", "--python"]).arg(&python);
            call
        };
        report("Checking pinned Python dependency hashes against PyPI.");
        run(install().args(["--only-binary", ":all:", "-r"]).arg(&lock),
            Duration::from_secs(120), cancel, "Could not install the pinned setup dependencies. Check access to PyPI and retry.")?;
        report("Preparing Espressif esptool 4.9.0 from its hash-pinned upstream source.");
        run(install().args(["--no-build-isolation", "-r"]).arg(&tool), Duration::from_secs(90),
            cancel, "The pinned esptool package could not be prepared. Check access to PyPI and retry.")?;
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

fn python_in(venv: &Path) -> PathBuf {
    venv.join(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" })
}

pub fn local_command(exe: &Path) -> Command {
    let mut command = native::command(exe);
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("UV_") || name.starts_with("PIP_") || name.starts_with("PYTHON")
            || name == "VIRTUAL_ENV"
        {
            command.env_remove(key);
        }
    }
    command.env("PYTHONDONTWRITEBYTECODE", "1");
    command
}

pub fn run(command: &mut Command, limit: Duration, cancel: &AtomicBool, failure: &str) -> Result<(), String> {
    let output = command.stdout(Stdio::null()).spawn().map_err(|_| failure.to_owned())?;
    if wait(output, limit, cancel)?.success() { Ok(()) } else { Err(failure.into()) }
}

pub fn wait(mut child: std::process::Child, limit: Duration, cancel: &AtomicBool)
    -> Result<std::process::ExitStatus, String>
{
    let deadline = Instant::now() + limit;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Ok(status);
        }
        let cancelled = cancel.load(Ordering::Acquire);
        if cancelled || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if cancelled {
                "Setup was cancelled. Start again when the board is ready."
            } else {
                "The setup step timed out. Check the connection before retrying."
            }.into());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}
