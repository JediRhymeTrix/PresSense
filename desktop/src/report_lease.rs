//! Only reclaim our own sealed, expired Unix snapshots. Never traverse a profile.
use rustix::fs::{self, AtFlags, Dir, FlockOperation, Mode, OFlags};
use sha2::{Digest, Sha256};
use std::{fs::File, io::{self, Read, Write}, os::unix::fs::MetadataExt, path::{Path, PathBuf}, time::{Duration, SystemTime}};

const ROOT: &str = "PresSense-transient-v1";

fn directory(base: &Path, create: bool) -> io::Result<File> {
    let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY;
    let parent = fs::open(base, flags, Mode::empty())?;
    if create {
        match fs::mkdirat(&parent, ROOT, Mode::RWXU) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => (),
            Err(e) => return Err(e.into()),
        }
    }
    let dir = File::from(fs::openat(&parent, ROOT, flags, Mode::empty())?);
    let m = dir.metadata()?;
    if m.uid() != rustix::process::geteuid().as_raw() || m.mode() & 0o777 != 0o700 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir)
}

fn identity(m: &std::fs::Metadata, bytes: &[u8]) -> String {
    format!("snapshot-{}-{}-{}.json", m.dev(), m.ino(), hex::encode(Sha256::digest(bytes)))
}

fn remove_if_owned(dir: &File, name: &str, mut file: &File, now: Option<SystemTime>) -> io::Result<()> {
    let m = file.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != rustix::process::geteuid().as_raw()
        || m.mode() & 0o777 != 0o600 || m.len() > 8192 { return Ok(()); }
    if let Some(now) = now {
        if now.duration_since(m.modified()?).unwrap_or_default() < Duration::from_secs(60) {
            return Ok(());
        }
    }
    let mut bytes = Vec::new();
    use std::io::Seek;
    file.rewind()?;
    file.take(8193).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != m.len() || identity(&m, &bytes) != name { return Ok(()); }
    let current = fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if current.st_ino as u64 == m.ino() && current.st_dev as u64 == m.dev() {
        fs::unlinkat(dir, name, AtFlags::empty())?;
    }
    Ok(())
}

pub(super) struct Lease(File, String, File);

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = remove_if_owned(&self.0, &self.1, &self.2, None);
        // A forked helper can retain the open description until exec.
        let _ = fs::flock(&self.2, FlockOperation::Unlock);
    }
}

pub(super) fn publish(base: &Path, data: &[u8]) -> io::Result<(PathBuf, Lease)> {
    let dir = directory(base, true)?;
    let root = base.join(ROOT);
    let tmp = tempfile::NamedTempFile::new_in(&root)?;
    fs::flock(tmp.as_file(), FlockOperation::NonBlockingLockExclusive)?;
    let name = identity(&tmp.as_file().metadata()?, data);
    let path = root.join(&name);
    // Assign identity while empty. An interrupted write cannot be mistaken for a complete report.
    let mut file = tmp.persist_noclobber(&path).map_err(|e| e.error)?;
    file.write_all(data)?;
    file.flush()?;
    Ok((path, Lease(dir, name, file)))
}

pub(super) fn sweep(base: &Path, now: SystemTime) -> io::Result<()> {
    let dir = directory(base, false)?;
    for entry in Dir::read_from(&dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().to_str() else { continue };
        if !name.starts_with("snapshot-") || !name.ends_with(".json") { continue; }
        let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::RDONLY;
        if entry.file_type() != fs::FileType::RegularFile { continue; }
        let Ok(fd) = fs::openat(&dir, name, flags, Mode::empty()) else { continue };
        let file = File::from(fd);
        if fs::flock(&file, FlockOperation::NonBlockingLockExclusive).is_ok() {
            let _ = remove_if_owned(&dir, name, &file, Some(now));
            let _ = fs::flock(&file, FlockOperation::Unlock);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_owner_releases_with_duplicate_descriptor() {
        let base = tempfile::tempdir().unwrap();
        let (path, mut lease) = publish(base.path(), b"{}").unwrap();
        let duplicate = lease.2.try_clone().unwrap();
        let expired = path.metadata().unwrap().modified().unwrap() + Duration::from_secs(61);
        sweep(base.path(), expired).unwrap();
        assert!(path.exists());
        lease.1.clear(); // Leave the sealed file for recovery.
        drop(lease);
        sweep(base.path(), expired).unwrap();
        assert!(!path.exists());
        drop(duplicate);
    }

    #[test]
    fn restart_requires_expiry_identity_and_exclusive_ownership() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join(ROOT);
        let (path, lease) = publish(base.path(), b"{}").unwrap();
        let at = path.metadata().unwrap().modified().unwrap();
        let future = at + Duration::from_secs(61);
        sweep(base.path(), future).unwrap();
        assert!(path.exists());
        // Leave the sealed file in place. Actual process death is tested separately.
        let mut lease = lease;
        lease.1.clear();
        drop(lease);
        let gates = root.join("keep.gates");
        std::fs::write(&gates, b"keep").unwrap();
        let fake = root.join("snapshot-other.json");
        std::fs::write(&fake, b"keep").unwrap();
        let link = root.join("snapshot-link.json");
        std::os::unix::fs::symlink(&gates, &link).unwrap();
        sweep(base.path(), at + Duration::from_secs(59)).unwrap();
        assert!(path.exists());
        sweep(base.path(), future).unwrap();
        assert!(!path.exists() && link.is_symlink() && fake.exists() && gates.exists());
        let (path, lease) = publish(base.path(), b"{}").unwrap();
        std::fs::write(&path, b"changed").unwrap();
        drop(lease);
        sweep(base.path(), future).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"changed");
    }

    #[test]
    fn abrupt_exit_releases_lease_for_restart_only_after_expiry() {
        const CHILD: &str = "PRESSENSE_TEST_REPORT_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let _lease = publish(Path::new("."), b"{}").unwrap();
            std::process::exit(77); // no Drop
        }
        let base = tempfile::tempdir().unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact").arg("diagnostics::report_lease::tests::abrupt_exit_releases_lease_for_restart_only_after_expiry")
            .current_dir(base.path()).env(CHILD, "1").output().unwrap();
        assert_eq!(result.status.code(), Some(77));
        let dir = base.path().join(ROOT);
        let file = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        let at = file.metadata().unwrap().modified().unwrap();
        sweep(base.path(), at).unwrap();
        assert!(file.exists());
        sweep(base.path(), at + Duration::from_secs(60)).unwrap();
        assert!(!file.exists());
    }
}
