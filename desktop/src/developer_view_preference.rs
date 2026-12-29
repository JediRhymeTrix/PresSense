//! View-only Developer preference in an independently versioned sidecar.
//! Never parse endpoint credentials or use the native/desktop profile parser.
use crate::native::{self, Paths};
use serde::{Deserialize, Serialize};
use std::{fs::File, io::{self, Read}, path::Path};

const NAME: &str = "developer-view.json";
const LIMIT: u64 = 128;
const UNAVAILABLE: &str = "The Developer Settings preference could not be verified.";

#[derive(Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct ViewPreference { schema: u8, show_overview_debug: bool }

#[derive(Clone, Default, Eq, PartialEq)]
pub(super) struct Saved {
    original: Option<Vec<u8>>,
    pub visible: bool,
}

impl Saved {
    pub(super) fn load(paths: &Paths) -> Result<Self, &'static str> {
        let original = read(&paths.root.join(NAME))?;
        let visible = if let Some(bytes) = &original {
            let parsed: ViewPreference = serde_json::from_slice(bytes).map_err(|_| UNAVAILABLE)?;
            if parsed.schema != 1 { return Err(UNAVAILABLE); }
            parsed.show_overview_debug
        } else { false };
        Ok(Self { original, visible })
    }

    pub(super) fn source(&self) -> &[u8] { self.original.as_deref().unwrap_or_default() }

    pub(super) fn stage(&self, paths: &Paths, visible: bool) -> Result<Stage, String> {
        let writer = native::profile_writer(paths).map_err(|_| UNAVAILABLE)?;
        let current = Self::load(paths)?;
        if &current != self { return Err("Developer Settings changed elsewhere. Reopen PresSense.".into()); }
        let (file, next) = if self.visible == visible {
            (None, current)
        } else {
            let bytes = serde_json::to_vec(&ViewPreference { schema: 1, show_overview_debug: visible })
                .map_err(|_| UNAVAILABLE)?;
            let staged = native::stage_file(&paths.root.join(NAME), &bytes).map_err(|_| UNAVAILABLE)?;
            (Some(staged), Self { original: Some(bytes), visible })
        };
        Ok(Stage { paths: paths.clone(), original: self.original.clone(), next, file, _writer: writer })
    }
}

/// File and external-edit checks remain separate from the current owner's
/// focus/close lease. No operation here changes a native helper, capture,
/// notification, network worker, startup registration, or settings profile.
pub(super) struct Stage {
    paths: Paths,
    original: Option<Vec<u8>>,
    next: Saved,
    file: Option<native::StagedFile>,
    _writer: native::ProfileWriter,
}
impl Stage {
    pub(super) fn commit(self, still_allowed: impl FnOnce() -> bool) -> Result<Saved, String> {
        if read(&self.paths.root.join(NAME))? != self.original {
            return Err("Developer Settings changed elsewhere. Reopen PresSense.".into());
        }
        if !still_allowed() { return Err("Developer Settings were not saved. Reopen Settings and try again.".into()); }
        if let Some(file) = self.file { file.commit().map_err(|_| UNAVAILABLE)?; }
        if Self::readback(&self.paths)? != self.next { return Err(UNAVAILABLE.into()); }
        Ok(self.next)
    }

    fn readback(paths: &Paths) -> Result<Saved, String> { Saved::load(paths).map_err(str::to_owned) }
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, &'static str> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if plain_file(&metadata) && metadata.len() <= LIMIT => (),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(UNAVAILABLE),
    }
    let file = match no_follow_file(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(UNAVAILABLE),
    };
    let metadata = file.metadata().map_err(|_| UNAVAILABLE)?;
    if !plain_file(&metadata) || metadata.len() > LIMIT { return Err(UNAVAILABLE); }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).map_err(|_| UNAVAILABLE)?;
    if bytes.len() as u64 > LIMIT { return Err(UNAVAILABLE); }
    Ok(Some(bytes))
}

#[cfg(windows)]
fn no_follow_file(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_FLAG_OPEN_REPARSE_POINT: validate the opened object, not its target.
    std::fs::OpenOptions::new().read(true).custom_flags(0x0020_0000).open(path)
}
#[cfg(unix)]
fn no_follow_file(path: &Path) -> io::Result<File> {
    use rustix::fs::{open, Mode, OFlags};
    open(path, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK, Mode::empty())
        .map(File::from).map_err(io::Error::from)
}
#[cfg(not(any(windows, unix)))]
fn no_follow_file(_: &Path) -> io::Result<File> { Err(io::ErrorKind::Unsupported.into()) }

fn plain_file(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return false; } // FILE_ATTRIBUTE_REPARSE_POINT
    }
    meta.is_file()
}

#[test]
fn overview_debug_sidecar_is_closed_bounded_and_conflict_checked() {
    let dir=tempfile::tempdir().unwrap();
    let paths=Paths::new(dir.path().join("absent"),dir.path().into(),true);
    let original=Saved::load(&paths).unwrap();
    assert!(!original.visible && !paths.root.join(NAME).exists());
    let denied=original.stage(&paths,true).unwrap();
    assert!(denied.commit(|| false).is_err());
    assert!(!paths.root.join(NAME).exists());
    let stale=original.stage(&paths,true).unwrap();
    std::fs::write(paths.root.join(NAME),br#"{"schema":2,"show_overview_debug":false}"#).unwrap();
    assert!(stale.commit(|| true).is_err());
    assert!(Saved::load(&paths).is_err());
    assert!(!paths.prefs.exists() && !paths.profile.exists());
}

#[test]
fn overview_debug_sidecar_refuses_a_directory_and_does_not_create_legacy_prefs() {
    let dir=tempfile::tempdir().unwrap();
    let paths=Paths::new(dir.path().join("absent"),dir.path().into(),true);
    let original=Saved::load(&paths).unwrap();
    std::fs::create_dir(paths.root.join(NAME)).unwrap();
    assert!(Saved::load(&paths).is_err());
    assert!(original.stage(&paths,true).is_err());
    assert!(paths.root.join(NAME).is_dir());
    assert!(!paths.prefs.exists() && !paths.profile.exists());
}

#[cfg(unix)]
#[test]
fn overview_debug_sidecar_rejects_a_symbolic_link_without_touching_its_target() {
    let dir=tempfile::tempdir().unwrap();
    let paths=Paths::new(dir.path().join("absent"),dir.path().into(),true);
    let original=Saved::load(&paths).unwrap();
    let outside=dir.path().join("unrelated");
    std::fs::write(&outside,b"untouched").unwrap();
    std::os::unix::fs::symlink(&outside,paths.root.join(NAME)).unwrap();
    assert!(Saved::load(&paths).is_err());
    assert!(original.stage(&paths,true).is_err());
    assert_eq!(std::fs::read(outside).unwrap(),b"untouched");
}
