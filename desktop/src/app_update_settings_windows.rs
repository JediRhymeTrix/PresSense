//! Disposable owner preference-store fixture. Separate file keeps older
//! desktop prefs and strict native presence.conf backward-compatible.
use super::Settings;
use crate::{native, pinned_settings_file::{LeafMode, PinnedLocalFile}};
use serde::{Deserialize, Serialize};
use std::{ffi::OsStr, path::Path};

const LEAF: &str = "app-update-preferences.json";

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Stored { schema: u8, settings: Settings }

struct Snapshot {
    bytes: Option<Vec<u8>>,
    id: Option<[u64; 2]>,
    settings: Settings,
}

fn read(root: &Path) -> Result<Snapshot, String> {
    let mut pin = PinnedLocalFile::open(root, OsStr::new(LEAF), LeafMode::ReadOnly)?;
    pin.pin_leaf()?;
    let bytes = pin.read()?;
    let settings = match bytes.as_deref() {
        None => Settings::default(),
        Some(raw) if raw.len() <= 1024 => {
            let s: Stored = serde_json::from_slice(raw).map_err(|_| "Cannot read update preferences.")?;
            if s.schema != 1 { return Err("Unsupported update preference schema.".into()); }
            s.settings
        }
        _ => return Err("Update preferences are too large.".into()),
    };
    pin.verify_unchanged()?;
    Ok(Snapshot { bytes, id: pin.file_id(), settings })
}

fn save(paths: &native::Paths, seen: Snapshot, edit: Settings, allowed: impl Fn() -> bool) -> Result<(), String> {
    let mut pin = PinnedLocalFile::open(&paths.root, OsStr::new(LEAF), LeafMode::ReplaceExclusive)?;
    let _writer = native::profile_writer_existing_plain(paths)?;
    pin.pin_leaf()?;
    if pin.file_id() != seen.id || pin.read()? != seen.bytes || !allowed() {
        return Err("Update preferences changed or this request is no longer current.".into());
    }
    let bytes = serde_json::to_vec(&Stored { schema: 1, settings: edit }).map_err(|_| "Cannot encode update preferences.")?;
    let staged = native::stage_file(pin.path(), &bytes)?;
    if !allowed() { return Err("Update preferences are no longer current.".into()); }
    pin.verify_unchanged()?;
    if seen.id.is_some() { pin.release_replacement_leaf()?; staged.commit()?; }
    else { staged.commit_if_absent()?; }
    // If readback is unknown, do not act on new preferences or auto-check.
    if read(&paths.root)?.bytes.as_deref() != Some(bytes.as_slice()) {
        return Err("Could not confirm the update preference save. No check was started.".into());
    }
    Ok(())
}

#[test]
fn app_update_preferences_are_separate_and_corrupt_or_stale_state_does_not_authorize_launch() {
    use super::Channel;
    let folder = tempfile::tempdir().unwrap();
    let paths = native::Paths::new(folder.path().join("unused-agent.exe"), folder.path().to_owned(), true);
    let leaf = folder.path().join(LEAF);
    let initial = read(folder.path()).unwrap();
    let disabled = Settings { channel: Channel::Beta, check_on_launch: false };
    save(&paths, initial, disabled, || true).unwrap();
    assert_eq!(read(folder.path()).unwrap().settings, disabled);
    let old = read(folder.path()).unwrap();
    assert!(save(&paths, read(folder.path()).unwrap(), Settings::default(), || false).is_err());
    assert_eq!(read(folder.path()).unwrap().settings, disabled);
    std::fs::write(&leaf, b"{bad}").unwrap();
    assert!(read(folder.path()).is_err());
    assert!(save(&paths, old, Settings::default(), || true).is_err());
    assert_eq!(std::fs::read(leaf).unwrap(), b"{bad}");
    assert!(!paths.profile.exists());
    assert!(!paths.prefs.exists());
}
