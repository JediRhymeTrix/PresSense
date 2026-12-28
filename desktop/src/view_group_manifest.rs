//! A temporary copy is eligible only for the native global-only parser.
use crate::pinned_settings_file::{LeafMode, PinnedLocalFile};
use std::{io::Write, path::{Path, PathBuf}};

const LIMIT: usize = 32 * 1024;

pub(crate) struct Snapshot {
    source: PathBuf,
    identity: [u64; 2],
    bytes: Vec<u8>,
}

impl Snapshot {
    fn open(source: &Path) -> Result<PinnedLocalFile, String> {
        let owner = source.parent().ok_or("Display groups require a local parent directory.")?;
        let name = source.file_name().ok_or("Display groups require a file name.")?;
        let mut pin = PinnedLocalFile::open(owner, name, LeafMode::ReadOnly)?;
        pin.pin_leaf()?;
        pin.verify_unchanged()?;
        Ok(pin)
    }

    pub fn capture(source: &Path) -> Result<Self, String> {
        let pin = Self::open(source)?;
        let identity = pin.file_id().ok_or("Display groups file is missing.")?;
        let bytes = pin.read()?.ok_or("Display groups file is missing.")?;
        if bytes.len() > LIMIT || bytes.is_empty() {
            return Err("Display groups must be nonempty and at most 32 KiB.".into());
        }
        Ok(Self { source: source.to_owned(), identity, bytes })
    }

    pub(crate) fn generated_ids(&self) -> Result<Vec<String>, String> {
        let name = self.source.file_name().and_then(|name| name.to_str())
            .ok_or("The group is not an owner-generated display selection.")?;
        crate::display_group_owner::generated_ids(name, &self.bytes)
            .ok_or("Select Use All Detected in Settings before applying Tune to a display group.".into())
    }

    pub fn compiled_with<T>(&self, run: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
        let folder = tempfile::Builder::new().prefix("pressense-display-check-")
            .tempdir().map_err(|_| "Could not stage the display groups proof.")?;
        let path = folder.path().join("snapshot.groups");
        let mut seed = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)
            .map_err(|_| "Could not stage the display groups proof.")?;
        seed.write_all(&self.bytes).and_then(|_| seed.flush())
            .map_err(|_| "Could not stage the display groups proof.")?;
        drop(seed);
        let guarded = Self::open(&path)?;
        if guarded.read()?.as_deref() != Some(self.bytes.as_slice()) {
            return Err("The staged display groups copy changed.".into());
        }
        run(guarded.path())
    }

    /// The exact original is held without file write/delete sharing until CAS.
    /// No potentially slow native query runs while this returned pin is held.
    pub fn repin_for_commit(&self) -> Result<PinnedLocalFile, String> {
        let pin = Self::open(&self.source)?;
        if pin.file_id() != Some(self.identity) || pin.read()?.as_deref() != Some(self.bytes.as_slice()) {
            return Err("Display groups changed after verification. Check displays and try again.".into());
        }
        Ok(pin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_route_uses_immutable_bytes_and_rejects_even_identical_replacement() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("test.groups");
        let original = b"display \"A\" \"-\" \"-\"\ndisplay \"B\" \"-\" \"-\"\n";
        std::fs::write(&path, original).unwrap();
        let proof = Snapshot::capture(&path).unwrap();
        proof.compiled_with(|copy| {
            assert_ne!(copy, path);
            assert_eq!(std::fs::read(copy).unwrap(), original);
            assert!(std::fs::write(copy, b"swap").is_err());
            Ok(())
        }).unwrap();
        let pin = proof.repin_for_commit().unwrap();
        assert!(std::fs::write(&path, b"other topology").is_err());
        drop(pin);
        std::fs::write(&path, b"other topology").unwrap();
        assert!(proof.repin_for_commit().is_err());
        let before = root.path().join("old.groups");
        std::fs::rename(&path, before).unwrap();
        std::fs::write(&path, original).unwrap();
        assert!(proof.repin_for_commit().is_err());
    }

    #[test]
    fn missing_and_oversize_manifests_never_become_proofs() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("test.groups");
        assert!(Snapshot::capture(&path).is_err());
        std::fs::write(&path, vec![b'x'; LIMIT + 1]).unwrap();
        assert!(Snapshot::capture(&path).is_err());
    }
}
