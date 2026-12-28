//! Owner-only persistence for public information preferences, not installation authority.
use crate::{app_update_policy::{Channel, Settings}, native::Paths};
use serde::{Deserialize, Serialize};

const LEAF: &str = "update-information.json";
const CAP: usize = 512;
const FAILED: &str = "Cannot confirm update information preferences.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Seen { identity: Option<[u64; 2]>, bytes: Option<Vec<u8>>, pub settings: Settings }

// Public release discovery is opt-in independently of managed update policy.
// Give absent and partial public files the same default without changing the
// managed Settings defaults or the fields on disk.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct InformationSettings { channel: Channel, check_on_launch: bool }

impl From<InformationSettings> for Settings {
    fn from(value: InformationSettings) -> Self {
        Self { channel: value.channel, check_on_launch: value.check_on_launch }
    }
}
impl From<Settings> for InformationSettings {
    fn from(value: Settings) -> Self {
        Self { channel: value.channel, check_on_launch: value.check_on_launch }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Wire { schema: u8, settings: InformationSettings }

fn decode(identity: Option<[u64;2]>, bytes: Option<Vec<u8>>) -> Result<Seen, String> {
    let settings = if let Some(bytes) = &bytes {
        let wire: Wire = serde_json::from_slice(bytes).map_err(|_| FAILED)?;
        if wire.schema != 1 { return Err(FAILED.into()); }
        wire.settings.into()
    } else { InformationSettings::default().into() };
    Ok(Seen { identity, bytes, settings })
}

fn encode(settings: Settings) -> Result<Vec<u8>, String> {
    serde_json::to_vec(&Wire { schema: 1, settings: settings.into() }).map_err(|_| FAILED.into())
}

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::pinned_settings_file::{PinnedLocalFile, LeafMode};
    use std::ffi::OsStr;

    fn read(pin: &PinnedLocalFile) -> Result<Seen, String> {
        let bytes = pin.read()?;
        if bytes.as_ref().is_some_and(|bytes| bytes.len() > CAP) { return Err(FAILED.into()); }
        pin.verify_unchanged()?;
        decode(pin.file_id(), bytes)
    }

    fn root_exists(paths: &Paths, create: bool, allowed: impl Fn() -> bool) -> Result<bool, String> {
        let mut chain: Vec<_> = paths.root.ancestors().filter(|p| p.has_root()).collect();
        if !paths.root.is_absolute() || chain.is_empty() { return Err(FAILED.into()); }
        chain.reverse();
        for dir in chain {
            match std::fs::symlink_metadata(dir) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    let parent = dir.parent().ok_or(FAILED)?;
                    let _parent = PinnedLocalFile::open(parent, OsStr::new(LEAF), LeafMode::ReadOnly)?;
                    if !create { return Ok(false); }
                    if !allowed() { return Err(FAILED.into()); }
                    std::fs::create_dir(dir).map_err(|_| FAILED)?;
                }
                Err(_) => return Err(FAILED.into()),
            }
            let _verified = PinnedLocalFile::open(dir, OsStr::new(LEAF), LeafMode::ReadOnly)?;
        }
        Ok(true)
    }

    pub(crate) fn load(paths: &Paths) -> Result<Seen, String> {
        if !root_exists(paths, false, || false)? { return decode(None, None); }
        let mut pin = PinnedLocalFile::open(&paths.root, OsStr::new(LEAF), LeafMode::ReadOnly)?;
        pin.pin_leaf()?;
        read(&pin)
    }

    pub(crate) fn save(paths: &Paths, expected: &Seen, settings: Settings,
        allowed: impl Fn() -> bool) -> Result<Seen, String>
    {
        save_checked(paths, expected, settings, allowed, || {})
    }

    pub(super) fn save_checked(paths: &Paths, expected: &Seen, settings: Settings,
        allowed: impl Fn() -> bool, after_final_pins: impl FnOnce()) -> Result<Seen, String>
    {
        root_exists(paths, true, &allowed)?;
        let mut pin = PinnedLocalFile::open(&paths.root, OsStr::new(LEAF), LeafMode::ReplaceExclusive)?;
        let _writer = crate::native::profile_writer_existing_plain(paths)?;
        pin.pin_leaf()?;
        if read(&pin)? != *expected || !allowed() { return Err(FAILED.into()); }
        let bytes = encode(settings)?;
        let stage = crate::native::stage_file(pin.path(), &bytes)?;
        if !allowed() { return Err(FAILED.into()); }
        pin.verify_unchanged()?;
        after_final_pins();
        if !allowed() { return Err(FAILED.into()); }
        if expected.identity.is_some() {
            pin.release_replacement_leaf()?;
            stage.commit()?;
        } else {
            stage.commit_if_absent()?;
        }
        let saved = load(paths)?;
        if saved.bytes.as_ref() != Some(&bytes) { return Err(FAILED.into()); }
        Ok(saved)
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use rustix::fs::{self, AtFlags, Mode, OFlags};
    use std::{fs::File, io::{Read, Write}, os::fd::OwnedFd, path::{Component, Path}};
    const STAGING: &str = ".update-information-save";
    const DIRECTORY: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

    fn root(path: &Path, create: bool, allowed: impl Fn() -> bool) -> Result<Option<OwnedFd>, String> {
        if !path.is_absolute() { return Err(FAILED.into()); }
        let mut dir = fs::open("/", DIRECTORY, Mode::empty()).map_err(|_| FAILED)?;
        for component in path.components() {
            match component {
                Component::RootDir => {}
                Component::Normal(name) => {
                    dir = match fs::openat(&dir, name, DIRECTORY, Mode::empty()) {
                        Ok(next) => next,
                        Err(rustix::io::Errno::NOENT) if !create => return Ok(None),
                        Err(rustix::io::Errno::NOENT) if allowed() => {
                            fs::mkdirat(&dir, name, Mode::RUSR | Mode::WUSR | Mode::XUSR)
                                .map_err(|_| FAILED)?;
                            fs::openat(&dir, name, DIRECTORY, Mode::empty()).map_err(|_| FAILED)?
                        }
                        Err(_) => return Err(FAILED.into()),
                    };
                }
                _ => return Err(FAILED.into()),
            }
        }
        Ok(Some(dir))
    }

    fn identity(stat: &fs::Stat) -> [u64;2] { [stat.st_dev as u64, stat.st_ino as u64] }

    fn read_held(dir: &OwnedFd) -> Result<(Seen, Option<File>), String> {
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        let file: File = match fs::openat(dir, LEAF, flags, Mode::empty()) {
            Ok(value) => value.into(),
            Err(rustix::io::Errno::NOENT) => return decode(None, None).map(|seen| (seen, None)),
            Err(_) => return Err(FAILED.into()),
        };
        let stat = fs::fstat(&file).map_err(|_| FAILED)?;
        if fs::FileType::from_raw_mode(stat.st_mode) != fs::FileType::RegularFile
            || stat.st_nlink != 1 || !(1..=CAP as i64).contains(&(stat.st_size as i64))
        { return Err(FAILED.into()); }
        let mut bytes = Vec::new();
        (&file).take((CAP+1) as u64).read_to_end(&mut bytes).map_err(|_| FAILED)?;
        if bytes.len() != stat.st_size as usize { return Err(FAILED.into()); }
        decode(Some(identity(&stat)), Some(bytes)).map(|seen| (seen, Some(file)))
    }

    fn read(dir: &OwnedFd) -> Result<Seen, String> { read_held(dir).map(|(seen, _)| seen) }

    pub(crate) fn load(paths: &Paths) -> Result<Seen, String> {
        match root(&paths.root, false, || false)? {
            Some(dir) => read(&dir),
            None => decode(None, None),
        }
    }

    pub(crate) fn save(paths: &Paths, expected: &Seen, settings: Settings,
        allowed: impl Fn() -> bool) -> Result<Seen, String>
    {
        save_checked(paths, expected, settings, allowed, || {})
    }

    pub(super) fn save_checked(paths: &Paths, expected: &Seen, settings: Settings,
        allowed: impl Fn() -> bool, after_final_pins: impl FnOnce()) -> Result<Seen, String>
    {
        let dir = root(&paths.root, true, &allowed)?.ok_or(FAILED)?;
        let original = identity(&fs::fstat(&dir).map_err(|_| FAILED)?);
        let lock = fs::openat(&dir, ".profile-writer.lock", OFlags::RDWR | OFlags::CREATE |
            OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK, Mode::RUSR | Mode::WUSR)
            .map_err(|_| FAILED)?;
        let lock_stat = fs::fstat(&lock).map_err(|_| FAILED)?;
        if fs::FileType::from_raw_mode(lock_stat.st_mode) != fs::FileType::RegularFile || lock_stat.st_nlink != 1 {
            return Err(FAILED.into());
        }
        fs::flock(&lock, fs::FlockOperation::NonBlockingLockExclusive).map_err(|_| FAILED)?;
        let (seen, _held_leaf) = read_held(&dir)?;
        if seen != *expected || !allowed() { return Err(FAILED.into()); }
        let bytes = encode(settings)?;
        let mut stage = File::from(fs::openat(&dir, STAGING, OFlags::WRONLY | OFlags::CREATE |
            OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::RUSR | Mode::WUSR).map_err(|_| FAILED)?);
        let stage_id = identity(&fs::fstat(&stage).map_err(|_| FAILED)?);
        let current_stage = || fs::statat(&dir, STAGING, AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|stat| identity(&stat) == stage_id);
        let result = (|| -> Result<Seen, String> {
            stage.write_all(&bytes).and_then(|_| stage.sync_all()).map_err(|_| FAILED)?;
            if !allowed() || identity(&fs::fstat(root(&paths.root, false, || false)?.ok_or(FAILED)?).map_err(|_| FAILED)?) != original
                || read(&dir)? != *expected || !current_stage() { return Err(FAILED.into()); }
            after_final_pins();
            if !allowed() { return Err(FAILED.into()); }
            if expected.identity.is_none() {
                fs::linkat(&dir, STAGING, &dir, LEAF, AtFlags::empty()).map_err(|_| FAILED)?;
                fs::unlinkat(&dir, STAGING, AtFlags::empty()).map_err(|_| FAILED)?;
            } else {
                fs::renameat(&dir, STAGING, &dir, LEAF).map_err(|_| FAILED)?;
            }
            fs::fsync(&dir).map_err(|_| FAILED)?;
            let saved = read(&dir)?;
            if saved.identity != Some(stage_id) || saved.bytes.as_ref() != Some(&bytes) { return Err(FAILED.into()); }
            Ok(saved)
        })();
        if result.is_err() && current_stage() { let _ = fs::unlinkat(&dir, STAGING, AtFlags::empty()); }
        result
    }
}

#[cfg(any(windows, unix))]
pub(crate) use platform::{load, save};
#[cfg(not(any(windows, unix)))]
pub(crate) fn load(_: &Paths) -> Result<Seen, String> { Err(FAILED.into()) }
#[cfg(not(any(windows, unix)))]
pub(crate) fn save(_: &Paths, _: &Seen, _: Settings, _: impl Fn() -> bool) -> Result<Seen, String> { Err(FAILED.into()) }

#[cfg(all(test, any(windows, unix), feature = "informational-update-check"))]
#[test]
fn information_preferences_absent_file_is_not_clobbered_by_late_creator() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let paths = Paths::new(root.join("unused"), root.clone(), true);
    let seen = load(&paths).unwrap();
    let calls = std::cell::Cell::new(0);
    let raced = root.join(LEAF);
    assert!(save(&paths, &seen, seen.settings, || {
        calls.set(calls.get()+1);
        if calls.get() == 2 { std::fs::write(&raced, b"new owner file").unwrap(); }
        true
    }).is_err());
    assert_eq!(std::fs::read(&raced).unwrap(), b"new owner file");
}

#[cfg(all(test, any(windows, unix), feature = "informational-update-check"))]
#[test]
fn information_preferences_existing_same_bytes_replacement_never_gets_written() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let paths = Paths::new(root.join("unused"), root.clone(), true);
    let initial = load(&paths).unwrap();
    let baseline = save(&paths, &initial, initial.settings, || true).unwrap();
    let bytes = std::fs::read(root.join(LEAF)).unwrap();
    let calls = std::cell::Cell::new(0);
    let moved = root.join("previous-fixture.json");
    let replacement = root.join(LEAF);
    let swapped = std::cell::Cell::new(false);
    let next = Settings { check_on_launch: true, ..initial.settings };
    assert!(save(&paths, &baseline, next, || {
        calls.set(calls.get()+1);
        if calls.get() != 2 { return true; }
        if std::fs::rename(&replacement, &moved).is_ok() {
            std::fs::write(&replacement, &bytes).unwrap();
            swapped.set(true);
            true // physically held old inode prevents same-byte substitution from matching
        } else {
            false // Windows ordinarily denied the replacement during the consent gate
        }
    }).is_err());
    assert_eq!(calls.get(), 2);
    #[cfg(windows)]
    assert!(!swapped.get());
    #[cfg(unix)]
    assert!(swapped.get());
    assert_eq!(std::fs::read(&replacement).unwrap(), bytes);
}

#[cfg(all(test, any(windows, unix), feature = "informational-update-check"))]
#[test]
fn information_preferences_first_run_creates_no_directory_until_explicit_current_save() {
    let folder = tempfile::tempdir().unwrap();
    let upper = folder.path().canonicalize().unwrap();
    let root = upper.join("new").join("profile");
    let paths = Paths::new(root.join("unused"), root.clone(), true);
    let initial = load(&paths).unwrap();
    assert!(!root.exists() && !initial.settings.check_on_launch);
    assert!(save(&paths, &initial, initial.settings, || false).is_err());
    assert!(!upper.join("new").exists());
    assert!(save(&paths, &initial, initial.settings, || true).is_ok());
    assert!(root.join(LEAF).is_file());
}

#[cfg(all(test, any(windows, unix), feature = "informational-update-check"))]
#[test]
fn information_preferences_revoked_after_final_pinned_io_cannot_write() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let paths = Paths::new(root.join("unused"), root.clone(), true);
    let previous = load(&paths).unwrap();
    let current = std::cell::Cell::new(true);
    let next = Settings { check_on_launch: true, ..previous.settings };
    assert!(platform::save_checked(&paths, &previous, next, || current.get(), || current.set(false)).is_err());
    assert!(!current.get() && !root.join(LEAF).exists());
}

#[cfg(all(test, any(windows, unix), feature = "informational-update-check"))]
#[test]
fn information_preferences_launch_is_opt_in_for_absent_partial_and_explicit_sidecars() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let paths = Paths::new(root.join("unused"), root.clone(), true);
    let sidecar = root.join(LEAF);

    assert_eq!(load(&paths).unwrap().settings, Settings {
        channel: Channel::Stable, check_on_launch: false
    });
    assert!(!sidecar.exists());

    let fixtures: &[(&[u8], Channel, bool)] = &[
        (br#"{"schema":1,"settings":{}}"#, Channel::Stable, false),
        (br#"{"schema":1,"settings":{"channel":"beta"}}"#, Channel::Beta, false),
        (br#"{"schema":1,"settings":{"channel":"alpha","check_on_launch":false}}"#, Channel::Alpha, false),
        (br#"{"schema":1,"settings":{"channel":"alpha","check_on_launch":true}}"#, Channel::Alpha, true),
        (br#"{"schema":1,"settings":{"check_on_launch":true}}"#, Channel::Stable, true),
    ];
    for &(bytes, channel, check_on_launch) in fixtures {
        std::fs::write(&sidecar, bytes).unwrap();
        let expected = Settings { channel, check_on_launch };
        assert_eq!(load(&paths).unwrap().settings, expected);
        assert_eq!(std::fs::read(&sidecar).unwrap(), bytes);
        let encoded = encode(expected).unwrap();
        assert_eq!(decode(None, Some(encoded.clone())).unwrap().settings, expected);
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&encoded).unwrap()
            ["settings"]["check_on_launch"], check_on_launch);
    }
    let invalid: &[&[u8]] = &[
        br#"{"schema":2,"settings":{"check_on_launch":true}}"#,
        br#"{"schema":1,"settings":{"unexpected":true}}"#,
        br#"{"schema":1,"settings":{"check_on_launch":null}}"#,
    ];
    for &bytes in invalid {
        std::fs::write(&sidecar, bytes).unwrap();
        assert!(load(&paths).is_err());
        assert_eq!(std::fs::read(&sidecar).unwrap(), bytes);
    }
    assert!(Settings::default().check_on_launch); // separate managed policy unchanged
}
