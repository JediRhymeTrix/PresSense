//! Local regular-file and ancestor pins for owner-side settings transactions.
use std::path::{Path, PathBuf};

// Shared owner-side gate for Classic Developer Events and split Settings.
#[cfg(any(debug_assertions, pressense_transient, feature = "developer-webhooks-transport"))]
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

#[derive(Clone, Copy)]
pub(crate) enum LeafMode { Replace, ReplaceExclusive, ReadOnly }

pub(crate) struct PinnedLocalFile {
    canonical_owner: PathBuf,
    held_directories: Vec<std::fs::File>,
    parent_id: [u64; 2],
    path: PathBuf,
    held_leaf: Option<std::fs::File>,
    identity: Option<[u64; 2]>,
    leaf_mode: LeafMode,
}

impl PinnedLocalFile {
    pub fn root(&self) -> &Path { &self.canonical_owner }
    pub fn path(&self) -> &Path { &self.path }
    pub fn file_id(&self) -> Option<[u64; 2]> { self.identity }

    #[cfg(any(all(test, pressense_transient), feature = "verified-app-updates"))]
    pub(crate) fn update_image_handle(&self) -> Option<std::os::windows::io::RawHandle> {
        use std::os::windows::io::AsRawHandle;
        self.held_leaf.as_ref().map(AsRawHandle::as_raw_handle)
    }

    #[cfg(feature = "verified-app-updates")]
    pub(crate) fn update_directory_handle(&self) -> Option<std::os::windows::io::RawHandle> {
        use std::os::windows::io::AsRawHandle;
        self.held_directories.last().map(AsRawHandle::as_raw_handle)
    }
    #[cfg(feature = "verified-app-updates")]
    pub(crate) fn enrolled_parent_on_fixed_ntfs(&self) -> bool {
        use std::{os::windows::io::AsRawHandle, path::{Component, Prefix}};
        unsafe extern "C" {
            fn ps_update_verifier_plain_fixed_ntfs(handle: *mut std::ffi::c_void, letter: u16) -> bool;
        }
        let letter = match self.canonical_owner.components().next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(value) | Prefix::VerbatimDisk(value) => u16::from(value.to_ascii_uppercase()),
                _ => return false,
            },
            _ => return false,
        };
        self.held_directories.last().is_some_and(|directory|
            unsafe { ps_update_verifier_plain_fixed_ntfs(directory.as_raw_handle(), letter) })
    }

    #[cfg(feature = "verified-app-updates")]
    pub(crate) fn exact_handle_identity(file: &std::fs::File) -> Result<[u64; 2], String> {
        Self::identity(file)
    }

    #[cfg(feature = "verified-app-updates")]
    pub(crate) fn managed_exact_record<const SIZE: usize>(&self) -> Option<[u8; SIZE]> {
        use std::os::windows::fs::FileExt;
        if !(1..=4096).contains(&SIZE) { return None; }
        let file = self.held_leaf.as_ref()?;
        if file.metadata().ok()?.len() != SIZE as u64 { return None; }
        let mut bytes = [0u8; SIZE];
        let mut offset = 0;
        while offset < SIZE {
            let got = file.seek_read(&mut bytes[offset..], offset as u64).ok()?;
            if got == 0 { return None; }
            offset += got;
        }
        (file.metadata().ok()?.len() == SIZE as u64).then_some(bytes)
    }

    #[cfg(feature = "verified-app-updates")]
    pub(crate) fn managed_staged_bytes(&self, expect: u64, current: impl Fn() -> bool) -> Option<[u8; 32]> {
        use std::os::windows::fs::FileExt;
        use sha2::{Digest, Sha256};
        if !(1..=96 * 1024 * 1024).contains(&expect) { return None; }
        let file = self.held_leaf.as_ref()?;
        if file.metadata().ok()?.len() != expect { return None; }
        let mut buf = [0u8; 32 * 1024];
        let mut offset = 0;
        let mut hash = Sha256::new();
        while offset < expect {
            if !current() { return None; }
            let limit = (expect - offset).min(buf.len() as u64) as usize;
            let count = file.seek_read(&mut buf[..limit], offset).ok()?;
            if count == 0 { return None; }
            hash.update(&buf[..count]);
            offset += count as u64;
        }
        (current() && file.metadata().ok()?.len() == expect).then(|| hash.finalize().into())
    }

    #[cfg(test)]
    pub fn mismatch_identity_for_test(&mut self) {
        self.identity.as_mut().unwrap()[1] ^= 1;
    }

    pub fn release_replacement_leaf(&mut self) -> Result<(), String> {
        if !matches!(self.leaf_mode, LeafMode::Replace | LeafMode::ReplaceExclusive) {
            return Err("A read-only settings file cannot be replaced.".into());
        }
        self.held_leaf.take();
        Ok(())
    }

    fn identity(file: &std::fs::File) -> Result<[u64; 2], String> {
        use std::os::windows::io::AsRawHandle;
        unsafe extern "C" { fn ps_view_file_identity(handle: *mut std::ffi::c_void, identity: *mut u64) -> i32; }
        let mut identity = [0; 2];
        if unsafe { ps_view_file_identity(file.as_raw_handle(), identity.as_mut_ptr()) } != 1 {
            return Err("Cannot verify the settings file identity.".into());
        }
        Ok(identity)
    }

    fn plain(file: &std::fs::File, directory: bool) -> Result<(), String> {
        use std::os::windows::fs::MetadataExt;
        let m = file.metadata().map_err(|_| "Cannot inspect the settings file.")?;
        if m.file_attributes() & 0x400 != 0 || if directory { !m.is_dir() } else { !m.is_file() } {
            return Err("settings must use a regular file and directory without reparse points.".into());
        }
        Ok(())
    }

    fn open_leaf(path: &Path, mode: LeafMode) -> Result<Option<std::fs::File>, String> {
        use std::os::windows::fs::OpenOptionsExt;
        // OPEN_REPARSE_POINT and share READ | DELETE, not WRITE: retain the
        // exact existing bytes while allowing the checked atomic replacement.
        match std::fs::OpenOptions::new().read(true).share_mode(match mode { LeafMode::Replace => 1 | 4, LeafMode::ReplaceExclusive | LeafMode::ReadOnly => 1 }).custom_flags(0x00200000).open(path) {
            Ok(file) => { Self::plain(&file, false)?; Ok(Some(file)) }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("Cannot open the settings file: {error}")),
        }
    }

    pub fn open(root: &Path, filename: &std::ffi::OsStr, leaf_mode: LeafMode) -> Result<Self, String> {
        use std::os::windows::fs::OpenOptionsExt;
        use std::path::{Component, Prefix};
        if !matches!((Path::new(filename).components().next(), Path::new(filename).components().count()),
            (Some(Component::Normal(_)), 1)) {
            return Err("Settings require a plain file name.".into());
        }
        if !root.is_absolute() || root.components().any(|part| matches!(part, Component::ParentDir))
            || !matches!(root.components().next(), Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return Err("settings require an absolute local-drive directory without aliases.".into());
        }
        let mut chain: Vec<_> = root.ancestors().filter(|path| path.has_root()).collect();
        chain.reverse();
        let mut held_directories = Vec::with_capacity(chain.len());
        for directory in chain {
            // LIST_DIRECTORY | READ_ATTRIBUTES: metadata-only access does
            // not count toward Windows sharing, so list access is necessary
            // to actually fence rename with the missing FILE_SHARE_DELETE.
            let handle = std::fs::OpenOptions::new().access_mode(0x81).share_mode(1 | 2)
                .custom_flags(0x02200000).open(directory)
                .map_err(|_| "Cannot pin the local settings directory.")?;
            Self::plain(&handle, true)?;
            held_directories.push(handle);
        }
        let canonical_owner = std::fs::canonicalize(root).map_err(|_| "Cannot resolve the settings directory.")?;
        let parent_id = Self::identity(held_directories.last().ok_or("No pinned settings directory.")?)?;
        let path = canonical_owner.join(filename);
        Ok(Self { canonical_owner, held_directories, parent_id, path, held_leaf: None, identity: None, leaf_mode })
    }

    /// Private scratch input for read-only validation. Hold all ancestor
    /// identities from before create, and bridge the write-to-read handle
    /// change with a retained identity handle. A replacement in that gap
    /// cannot make the originally created file ID reusable.
    pub(crate) fn with_immutable_input<T>(filename: &std::ffi::OsStr, bytes: &[u8], max: usize,
        run: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
        Self::with_immutable_input_inner(filename, bytes, max, |_| Ok(()), run)
    }

    fn with_immutable_input_inner<T>(filename: &std::ffi::OsStr, bytes: &[u8], max: usize,
        before_read_pin: impl FnOnce(&Path) -> Result<(), String>,
        run: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
        use std::{io::Write, os::windows::fs::OpenOptionsExt};
        if bytes.is_empty() || bytes.len() > max || max > 65536 {
            return Err("Validation input exceeds its size limit.".into());
        }
        let folder = tempfile::Builder::new().prefix("presense-immutable-input-").tempdir()
            .map_err(|_| "Cannot allocate isolated validation input.")?;
        let mut pinned = Self::open(folder.path(), filename, LeafMode::ReadOnly)?;
        pinned.verify_unchanged()?;
        const OPEN_REPARSE_POINT: u32 = 0x00200000;
        let mut writer = std::fs::OpenOptions::new().write(true).create_new(true).share_mode(1)
            .custom_flags(OPEN_REPARSE_POINT).open(pinned.path())
            .map_err(|_| "Cannot create isolated validation input.")?;
        Self::plain(&writer, false)?;
        writer.write_all(bytes).and_then(|_| writer.flush())
            .map_err(|_| "Cannot write isolated validation input.")?;
        let initial = Self::identity(&writer)?;
        // READ_ATTRIBUTES is deliberately metadata-only; its only job is
        // keeping the original object alive so its native ID cannot be reused.
        // The write handle and final read handle provide the sharing fences.
        let identity = std::fs::OpenOptions::new().access_mode(0x80).share_mode(1 | 2 | 4)
            .custom_flags(OPEN_REPARSE_POINT).open(pinned.path())
            .map_err(|_| "Cannot hold the validation input identity.")?;
        Self::plain(&identity, false)?;
        if Self::identity(&identity)? != initial { return Err("The validation input was replaced.".into()); }
        drop(writer);
        before_read_pin(pinned.path())?;
        pinned.pin_leaf()?;
        if pinned.file_id() != Some(initial) || pinned.read()?.as_deref() != Some(bytes) {
            return Err("The exact validation input changed before verification.".into());
        }
        pinned.verify_unchanged()?;
        let output = run(pinned.path())?;
        pinned.verify_unchanged()?;
        // Keep the read-only file and directory pins through the entire
        // callback; the caller's callback must wait for helper exit.
        drop(identity);
        Ok(output)
    }

    pub fn pin_leaf(&mut self) -> Result<(), String> {
        self.held_leaf = Self::open_leaf(&self.path, self.leaf_mode)?;
        self.identity = self.held_leaf.as_ref().map(Self::identity).transpose()?;
        Ok(())
    }

    pub(crate) fn matches_sha256(&self, expected: Option<&str>) -> bool {
        let Some(expected) = expected else { return false; };
        expected.len() == 64 && expected.bytes().all(|b| b.is_ascii_hexdigit()) &&
            self.bounded_sha256().as_deref() == Some(expected)
    }

    pub(crate) fn bounded_sha256(&self) -> Option<String> {
        use sha2::{Digest, Sha256};
        use std::os::windows::fs::FileExt;
        const MAX_HELPER_BYTES: u64 = 64 * 1024 * 1024;
        let file = self.held_leaf.as_ref()?;
        let size = file.metadata().ok()?.len();
        if size == 0 || size > MAX_HELPER_BYTES { return None; }
        let mut bytes = [0u8; 16 * 1024];
        let mut offset = 0;
        let mut hash = Sha256::new();
        while offset < size {
            let len = (size - offset).min(bytes.len() as u64) as usize;
            // Explicit offset for every chunk; can hash the same pinned
            // handle again without inheriting a cursor left by a prior check.
            let n = file.seek_read(&mut bytes[..len], offset).ok()?;
            if n == 0 { return None; }
            offset += n as u64;
            hash.update(&bytes[..n]);
        }
        (file.metadata().ok()?.len() == size).then(|| hex::encode(hash.finalize()))
    }

    pub fn read(&self) -> Result<Option<Vec<u8>>, String> {
        use std::io::Read;
        let Some(file) = self.held_leaf.as_ref() else { return Ok(None); };
        let mut data = Vec::new();
        file.take(65537).read_to_end(&mut data).map_err(|_| "Cannot read the pinned settings.")?;
        if data.len() > 65536 { return Err("settings exceed the size limit.".into()); }
        Ok(Some(data))
    }

    pub fn verify_unchanged(&self) -> Result<(), String> {
        use std::os::windows::fs::OpenOptionsExt;
        let parent = self.held_directories.last().ok_or("No pinned settings directory.")?;
        let reopened = std::fs::OpenOptions::new().access_mode(0x81).share_mode(1 | 2)
            .custom_flags(0x02200000).open(&self.canonical_owner)
            .map_err(|_| "Cannot recheck the settings directory.")?;
        Self::plain(&reopened, true)?;
        let actual = Self::open_leaf(&self.path, self.leaf_mode)?.as_ref().map(Self::identity).transpose()?;
        if Self::identity(parent)? != self.parent_id || Self::identity(&reopened)? != self.parent_id || actual != self.identity {
            return Err("The settings location or file changed before replacement.".into());
        }
        Ok(())
    }
}


#[cfg(test)]
#[test]
fn read_only_manifest_prevents_write_or_directory_swap_until_released() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("group-home");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("display.groups");
    std::fs::write(&path, "actual manifest").unwrap();
    let mut pinned = PinnedLocalFile::open(&folder, path.file_name().unwrap(), LeafMode::ReadOnly).unwrap();
    pinned.pin_leaf().unwrap();
    assert_eq!(pinned.read().unwrap().as_deref(), Some(&b"actual manifest"[..]));
    assert!(std::fs::write(&path, "raced").is_err());
    assert!(std::fs::rename(&folder, root.path().join("moved")).is_err());
    assert!(pinned.verify_unchanged().is_ok());
    assert!(pinned.release_replacement_leaf().is_err());
    drop(pinned);
    std::fs::write(&path, "updated").unwrap();
}

#[cfg(test)]
#[test]
fn pinned_bounded_digest_is_reusable_and_rechecks_original_identity() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("fixture.bin");
    std::fs::write(&path, b"startup fixture").unwrap();
    let mut p = PinnedLocalFile::open(root.path(), path.file_name().unwrap(), LeafMode::ReadOnly).unwrap();
    p.pin_leaf().unwrap();
    let expected = p.bounded_sha256().unwrap();
    assert!(p.matches_sha256(Some(&expected)));
    assert!(p.matches_sha256(Some(&expected)));
    assert!(!p.matches_sha256(Some(&"0".repeat(64))));
    assert!(p.verify_unchanged().is_ok());
    p.mismatch_identity_for_test();
    assert!(p.verify_unchanged().is_err());
}


#[test]
fn immutable_validation_input_uses_exact_bytes_and_denies_writes_and_renames() {
    let expected = b"# exact proposed profile\r\naway_action=sleep\r\nwake_route_port=\r\n";
    let filename = std::ffi::OsStr::new("presence.conf");
    let observed = PinnedLocalFile::with_immutable_input(filename, expected, 8192, |path| {
        let root = path.parent().unwrap();
        assert!(std::fs::write(path, b"foreign").is_err());
        assert!(std::fs::rename(path, root.join("moved.conf")).is_err());
        let outside = tempfile::tempdir().unwrap();
        assert!(std::fs::rename(root, outside.path().join("moved-root")).is_err());
        // This synthetic helper reads the exact same filename passed in argv.
        std::fs::read(path).map_err(|error| error.to_string())
    }).unwrap();
    assert_eq!(observed, expected);
}

#[test]
fn immutable_validation_input_rejects_same_bytes_substituted_in_handle_transition() {
    let expected = b"away_action=sleep\n";
    let filename = std::ffi::OsStr::new("presence.conf");
    let observed = PinnedLocalFile::with_immutable_input_inner(filename, expected, 8192, |path| {
        let root = path.parent().unwrap();
        let outside = tempfile::tempdir().unwrap();
        assert!(std::fs::rename(root, outside.path().join("new-parent")).is_err());
        // Identity metadata reads intentionally share deletion. Try the
        // necessary handle-transition race; the same bytes are not enough.
        std::fs::rename(path, root.join("original.conf")).map_err(|error| error.to_string())?;
        std::fs::write(path, expected).map_err(|error| error.to_string())?;
        Ok(())
    }, |_| -> Result<(), String> { panic!("helper must not see a substituted file") });
    assert_eq!(observed, Err("The exact validation input changed before verification.".into()));
}
