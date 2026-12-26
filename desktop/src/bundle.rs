use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};
pub const PAYLOADS: [(&str, u64); 4] = [
    ("firmware.json", 8192),
    ("bootloader/bootloader.bin", 32768),
    ("partition_table/partition-table.bin", 4096),
    ("pressense_bridge.bin", 1024 * 1024),
];
fn read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= limit) {
        return Err("Setup file missing, linked or too large.".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|_| "Could not read setup file.")?;
    if bytes.len() as u64 > limit {
        return Err("Setup resource too large.".into());
    }
    Ok(bytes)
}
pub fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    version: String,
    files: BTreeMap<String, String>,
}

pub struct Assets {
    pub(crate) root: PathBuf,
    index: Index,
}

impl Assets {
    pub(crate) fn directory(executable: &Path) -> Result<PathBuf, String> {
        let base = if cfg!(target_os = "macos")
            && executable
                .ancestors()
                .nth(3)
                .is_some_and(|path| path.ends_with("PresSense.app"))
        {
            executable.ancestors().nth(4)
        } else {
            executable.parent()
        };
        Ok(base
            .ok_or("Could not locate the portable setup bundle.")?
            .join("setup"))
    }

    pub fn open(executable: &Path) -> Result<Self, String> {
        let root = Self::directory(executable)?;
        let expected = option_env!("PRESSENSE_SETUP_INDEX")
            .ok_or("This development build has no packaged setup resources. Use a complete PresSense release archive.")?;
        if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("Missing or linked setup folder.".into());
        }
        let raw = read(&root.join("files.json"), 8192)?;
        if sha(&raw) != expected {
            return Err("The setup integrity index failed verification. Replace the archive from the private release.".into());
        }
        let index: Index = serde_json::from_slice(&raw).map_err(|_| "Invalid setup index.")?;
        if index.version != env!("CARGO_PKG_VERSION") {
            return Err("The packaged firmware and desktop versions are different.".into());
        }
        Ok(Self { root, index })
    }

    pub(crate) fn checked(&self, name: &str, limit: u64) -> Result<Vec<u8>, String> {
        if std::path::Path::new(name)
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return Err("Invalid setup resource name.".into());
        }
        let path = self.root.join(name);
        let expected = self
            .index
            .files
            .get(name)
            .ok_or("Setup resource is missing in the index.")?;
        for parent in path.ancestors().skip(1).take_while(|p| *p != self.root) {
            if !parent.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                return Err("Missing or linked setup resource directory.".into());
            }
        }
        let data = read(&path, limit)?;
        if sha(&data) != *expected {
            return Err(
                "A setup resource failed its SHA-256 check. Extract a fresh private archive."
                    .into(),
            );
        }
        Ok(data)
    }
}
