//! Local ARM64 release staging; no installation, shell, or package authority.
use super::{invalid, still_live};
use rustix::{
    fs::{fchmod, mkdirat, open, openat, statat, unlinkat, AtFlags, Mode, OFlags},
    process::{geteuid, getuid},
};
use std::{
    collections::BTreeMap,
    ffi::{c_char, c_int, c_void, OsStr},
    fs::File,
    io,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Component, Path, PathBuf},
};

const BUNDLE: &str = "PresSense-portable/PresSense.app";
const DIR: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

unsafe extern "C" {
    fn arc4random_buf(buf: *mut c_void, len: usize);
    fn ps_fallback_mac_quarantine(
        parent: c_int, item: c_int, leaf: *const c_char,
        tag: *const c_char, verify_only: c_int,
        live: unsafe extern "C" fn(*mut c_void) -> c_int, context: *mut c_void,
    ) -> c_int;
}

fn private(m: &std::fs::Metadata, dir: bool) -> bool {
    let uid = geteuid().as_raw();
    uid != 0 && getuid().as_raw() == uid && m.uid() == uid
        && m.mode() & 0o7077 == 0 && m.is_dir() == dir
        && (dir || (m.is_file() && m.nlink() == 1))
}

fn open_from_root(path: &Path) -> io::Result<File> {
    if !path.is_absolute() { return Err(invalid()); }
    let mut at = File::from(open("/", DIR, Mode::empty())?);
    for part in path.components().skip(1) {
        let Component::Normal(part) = part else { return Err(invalid()); };
        at = File::from(openat(&at, part, DIR, Mode::empty())?);
    }
    Ok(at)
}

fn same_file(a: &File, b: &File) -> io::Result<bool> {
    let (a, b) = (a.metadata()?, b.metadata()?);
    Ok((a.dev(), a.ino(), a.uid()) == (b.dev(), b.ino(), b.uid()))
}

fn exact_entry(parent: &File, leaf: &str, held: &File, dir: bool) -> io::Result<()> {
    let at = statat(parent, leaf, AtFlags::SYMLINK_NOFOLLOW)?;
    let m = held.metadata()?;
    if !private(&m, dir)
        || (at.st_dev as u64, at.st_ino as u64, at.st_uid as u32)
            != (m.dev(), m.ino(), m.uid())
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) struct HeldStage {
    parent: File,
    root: File,
    name: String,
    visible: PathBuf,
    dirs: BTreeMap<String, File>,
    files: BTreeMap<String, File>,
    quarantine: Option<(String, Vec<String>)>,
    retain: bool,
}

impl HeldStage {
    pub(super) fn create(parent_path: &Path) -> io::Result<Self> {
        let parent = open_from_root(parent_path)?;
        let m = parent.metadata()?;
        let uid = geteuid().as_raw();
        if uid == 0 || uid != getuid().as_raw() || m.uid() != uid || m.mode() & 0o7022 != 0 {
            return Err(invalid());
        }
        let mut random = [0u8; 16];
        // Darwin provides an OS-backed random name without a Cargo dependency.
        unsafe { arc4random_buf(random.as_mut_ptr().cast(), random.len()); }
        let name = format!("PresSense-{}", hex::encode(random));
        mkdirat(&parent, name.as_str(), Mode::RWXU)?;
        let root = File::from(openat(&parent, name.as_str(), DIR, Mode::empty())?);
        let visible = parent_path.join(&name);
        let stage = Self {
            parent, root, name, visible, dirs: BTreeMap::new(), files: BTreeMap::new(),
            quarantine: None, retain: false,
        };
        stage.check_root()?;
        Ok(stage)
    }

    fn check_root(&self) -> io::Result<()> {
        let parent = self.visible.parent().ok_or_else(invalid)?;
        if !same_file(&self.parent, &open_from_root(parent)?)? { return Err(invalid()); }
        exact_entry(&self.parent, self.name.as_str(), &self.root, true)
    }

    fn relative<'a>(&self, path: &'a str) -> io::Result<(&File, &'a str)> {
        if let Some((parent, leaf)) = path.rsplit_once('/') {
            Ok((self.dirs.get(parent).ok_or_else(invalid)?, leaf))
        } else {
            Ok((&self.root, path))
        }
    }

    pub(super) fn mkdir(&mut self, path: &str) -> io::Result<()> {
        let (parent, leaf) = self.relative(path)?;
        mkdirat(parent, leaf, Mode::RWXU)?;
        let child = File::from(openat(parent, leaf, DIR, Mode::empty())?);
        exact_entry(parent, leaf, &child, true)?;
        self.dirs.insert(path.to_owned(), child);
        Ok(())
    }

    pub(super) fn file(&mut self, path: &str) -> io::Result<File> {
        let (parent, leaf) = self.relative(path)?;
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mode = Mode::RUSR | Mode::WUSR;
        let child = File::from(openat(parent, leaf, flags, mode)?);
        exact_entry(parent, leaf, &child, false)?;
        self.files.insert(path.to_owned(), child.try_clone()?);
        Ok(child)
    }

    fn check_tree(&self) -> io::Result<()> {
        self.check_root()?;
        for (path, dir) in &self.dirs {
            let (parent, leaf) = self.relative(path)?;
            exact_entry(parent, leaf, dir, true)?;
        }
        for (path, file) in &self.files {
            let (parent, leaf) = self.relative(path)?;
            exact_entry(parent, leaf, file, false)?;
        }
        Ok(())
    }

    fn mark(&self, tag: &str, path: &str, verify: bool, live: &mut dyn FnMut() -> bool) -> io::Result<()> {
        unsafe extern "C" fn still_current(context: *mut c_void) -> c_int {
            let callback = unsafe { &mut *context.cast::<&mut dyn FnMut() -> bool>() };
            i32::from(callback())
        }
        let mut live = live;
        let (parent, leaf) = self.relative(path)?;
        let (item, dir) = if path == BUNDLE {
            (self.dirs.get(path).ok_or_else(invalid)?, true)
        } else {
            (self.files.get(path).ok_or_else(invalid)?, false)
        };
        exact_entry(parent, leaf, item, dir)?;
        let leaf = std::ffi::CString::new(leaf).map_err(|_| invalid())?;
        let tag = std::ffi::CString::new(tag).map_err(|_| invalid())?;
        let confirmed = unsafe { ps_fallback_mac_quarantine(
            parent.as_raw_fd(), item.as_raw_fd(), leaf.as_ptr(), tag.as_ptr(), i32::from(verify),
            still_current, (&mut live as *mut &mut dyn FnMut() -> bool).cast(),
        ) };
        if confirmed != 1 {
            #[cfg(test)]
            {
                let role = if path == BUNDLE { "bundle" } else if path.ends_with("/setup/uv") {
                    "setup-helper"
                } else {
                    "app-executable"
                };
                eprintln!("Mac fallback native quarantine refused ({role}, verify={verify}, code={confirmed})");
            }
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn quarantine_and_finish(&mut self, tag: &str, mut live: impl FnMut() -> bool)
        -> io::Result<()> {
        self.check_tree()?;
        let mut marked = self.files.keys().filter(|path| super::executable(path)).cloned()
            .collect::<Vec<_>>();
        marked.push(BUNDLE.to_owned());
        // Nothing gets executable permissions until every readback has passed.
        for path in &marked {
            still_live(&mut live)?;
            self.mark(tag, path, false, &mut live)?;
        }
        for path in &marked {
            still_live(&mut live)?;
            self.mark(tag, path, true, &mut live)?;
        }
        self.check_tree()?;
        for path in marked.iter().filter(|path| path.as_str() != BUNDLE) {
            still_live(&mut live)?;
            fchmod(self.files.get(path).ok_or_else(invalid)?, Mode::RWXU)?;
        }
        still_live(&mut live)?;
        self.quarantine = Some((tag.to_owned(), marked));
        Ok(())
    }

    pub(super) fn keep(mut self) -> io::Result<Self> {
        if self.quarantine.is_none() { return Err(invalid()); }
        self.check_tree()?;
        self.retain = true;
        Ok(self)
    }

    pub(super) fn leaf(&self) -> &OsStr { OsStr::new(&self.name) }

    pub(super) fn checked_bundle(&self, live:&dyn Fn()->bool) -> io::Result<PathBuf> {
        let (tag, paths) = self.quarantine.as_ref().ok_or_else(invalid)?;
        let mut current=||live();
        still_live(&mut current)?;
        self.check_tree()?;
        for path in paths {
            still_live(&mut current)?;
            self.mark(tag,path,true,&mut current)?;
        }
        self.check_tree()?;
        still_live(&mut current)?;
        Ok(self.visible.join(BUNDLE))
    }

    #[cfg(test)]
    pub(super) fn path(&self) -> &Path { &self.visible }
}

impl Drop for HeldStage {
    fn drop(&mut self) {
        if self.retain { return; }
        for (path, file) in &self.files {
            if let Ok((parent, leaf)) = self.relative(path) {
                if exact_entry(parent, leaf, file, false).is_ok() {
                    let _ = unlinkat(parent, leaf, AtFlags::empty());
                }
            }
        }
        for (path, dir) in self.dirs.iter().rev() {
            if let Ok((parent, leaf)) = self.relative(path) {
                if exact_entry(parent, leaf, dir, true).is_ok() {
                    let _ = unlinkat(parent, leaf, AtFlags::REMOVEDIR);
                }
            }
        }
        if exact_entry(&self.parent, self.name.as_str(), &self.root, true).is_ok() {
            let _ = unlinkat(&self.parent, self.name.as_str(), AtFlags::REMOVEDIR);
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "Apple Silicon diagnostic for hosted quarantine capabilities"]
fn quarantines_held_synthetic_files_without_changing_executability() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    const FILE: &str = "PresSense-portable/PresSense.app/Contents/MacOS/pressense";
    const UV: &str = "PresSense-portable/setup/uv";
    let scratch = tempfile::tempdir().unwrap();
    let parent = scratch.path().canonicalize().unwrap();
    let mut stage = HeldStage::create(&parent).expect("hold the exclusive test namespace");
    for directory in [
        "PresSense-portable", BUNDLE, "PresSense-portable/PresSense.app/Contents",
        "PresSense-portable/PresSense.app/Contents/MacOS", "PresSense-portable/setup",
    ] {
        stage.mkdir(directory).unwrap();
    }
    for name in [FILE, UV] {
        stage.file(name).unwrap().write_all(b"QA metadata only\n").unwrap();
    }

    let tag = concat!("v", env!("CARGO_PKG_VERSION"));
    let mut verified = true;
    for path in [FILE, UV, BUNDLE] {
        let accepted = stage.mark(tag, path, false, &mut || true)
            .and_then(|()| stage.mark(tag, path, true, &mut || true));
        verified &= accepted.is_ok();
    }
    for name in [FILE, UV] {
        assert_eq!(stage.files[name].metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    drop(stage);
    assert_eq!(std::fs::read_dir(parent).unwrap().count(), 0);
    assert!(verified, "the OS did not persist full metadata for the held scratch objects");
}
