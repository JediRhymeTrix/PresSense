//! Non-executing extraction for an exact downloaded PresSense release archive.
//! This returns disposable staged files, never installation authority.
use flate2::bufread::GzDecoder;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, Write},
    path::Path,
};

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod macos;

const ROOT: &str = "PresSense-portable";
const MAX_COMPRESSED: u64 = 128 * 1024 * 1024;
const MAX_EXPANDED: u64 = 384 * 1024 * 1024;
const MAX_FILE: u64 = 96 * 1024 * 1024;
const MAX_NODES: usize = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArchiveLayout { MacArm64, LinuxX64 }

const GUIDES: &[&str] = &[
    "START-HERE.md", "desktop.md", "desktop-tuning.md", "FIRMWARE-START-HERE.md",
    "compatibility.md", "camera-presence.md", "display-controls.md", "display-groups.md",
    "monitor-inputs.md", "linux-plasma.md", "presence-adapters.md", "protocol.md",
    "presence-actions.md", "animation-presets.md", "validation.md", "releases.md",
    "host-handoff.md", "hardware.md", "cli.md", "oled.md",
];

const FIRMWARE: &[&str] = &[
    "bootloader/bootloader.bin", "partition_table/partition-table.bin",
    "pressense_bridge.bin", "firmware.json",
];

const MAC: &[&str] = &[
    "PresSense.app/Contents/Info.plist",
    "PresSense.app/Contents/MacOS/pressense-desktop",
    "PresSense.app/Contents/MacOS/pressense",
    "PresSense.app/Contents/MacOS/pressensectl",
    "PresSense.app/Contents/Resources/PresSense.icns",
    "PresSense.app/Contents/Resources/eframe-LICENSE-MIT.txt",
    "PresSense.app/Contents/_CodeSignature/CodeResources",
];

const LINUX: &[&str] = &[
    "pressense-desktop", "pressense", "pressensectl", "camera/pressense-camera",
    "camera/person.onnx", "camera/License-person.txt", "camera/License-onnxruntime.txt",
    "camera/ThirdPartyNotices-onnxruntime.txt", "camera/libonnxruntime.so",
    "camera/libonnxruntime_providers_shared.so",
];

const SUPPORT: &[&str] = &[
    "config.example.conf", "eframe-LICENSE-MIT.txt", "setup/files.json", "setup/uv",
    "setup/uv-LICENSE-MIT", "setup/uv-LICENSE-APACHE",
];

fn package_files(layout: ArchiveLayout) -> BTreeSet<String> {
    let platform = match layout { ArchiveLayout::MacArm64 => MAC, ArchiveLayout::LinuxX64 => LINUX };
    let mut allowed = GUIDES.iter().chain(SUPPORT).chain(platform)
        .map(|name| format!("{ROOT}/{name}")).collect::<BTreeSet<_>>();
    for chip in ["esp32s3", "esp32c3"] {
        allowed.extend(FIRMWARE.iter().map(|name| format!("{ROOT}/setup/{chip}/{name}")));
    }
    allowed
}

fn canonical_path(bytes: &[u8], dir: bool) -> io::Result<&str> {
    let name = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let name = if dir { name.strip_suffix('/').unwrap_or(name) } else { name };
    if name.is_empty() || name.len() > 180 || name.split('/').count() > 7
        || name.split('/').any(|part| part.is_empty() || part == "." || part == ".."
            || part.ends_with('.') || !part.bytes().all(|b| b.is_ascii_alphanumeric()
                || matches!(b, b'.' | b'_' | b'-'))) {
        return Err(invalid());
    }
    Ok(name)
}

fn executable(name: &str) -> bool {
    matches!(name.strip_prefix("PresSense-portable/"), Some(
        "pressense" | "pressensectl" | "pressense-desktop" | "camera/pressense-camera" |
        "PresSense.app/Contents/MacOS/pressense" | "PresSense.app/Contents/MacOS/pressensectl" |
        "PresSense.app/Contents/MacOS/pressense-desktop" |
        "PresSense.app/Contents/MacOS/pressense-tune" | "setup/uv"
    ))
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unexpected PresSense release archive")
}

fn still_live(live: &mut impl FnMut() -> bool) -> io::Result<()> {
    if live() { Ok(()) } else { Err(io::ErrorKind::Interrupted.into()) }
}

struct ExactRead {
    file: File,
    bytes: u64,
    max: u64,
    digest: Sha256,
}

impl Read for ExactRead {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let max = ((self.max - self.bytes) + 1).min(buf.len() as u64) as usize;
        let n = self.file.read(&mut buf[..max])?;
        if n as u64 > self.max - self.bytes { return Err(invalid()); }
        self.bytes += n as u64;
        self.digest.update(&buf[..n]);
        Ok(n)
    }
}

fn copy_exact(mut src: impl Read, mut dst: impl Write, size: u64,
    live: &mut impl FnMut() -> bool) -> io::Result<()> {
    let mut left = size;
    let mut buf = [0u8; 32 * 1024];
    while left != 0 {
        still_live(live)?;
        let n = left.min(buf.len() as u64) as usize;
        let got = src.read(&mut buf[..n])?;
        if got == 0 { return Err(invalid()); }
        dst.write_all(&buf[..got])?;
        left -= got as u64;
    }
    if src.read(&mut buf[..1])? != 0 { return Err(invalid()); }
    Ok(())
}

#[cfg(target_os = "linux")]
fn nofollow_directory(path: &Path) -> io::Result<File> {
    use rustix::fs::{open, openat, Mode, OFlags};
    use std::path::Component;
    if !path.is_absolute() { return Err(invalid()); }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut at = File::from(open("/", flags, Mode::empty()).map_err(io::Error::from)?);
    for component in path.components().skip(1) {
        let Component::Normal(name) = component else { return Err(invalid()) };
        at = File::from(openat(&at, name, flags, Mode::empty()).map_err(io::Error::from)?);
    }
    Ok(at)
}

#[cfg(target_os = "linux")]
fn same_dir(left: &File, right: &File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let (a, b) = (left.metadata()?, right.metadata()?);
    Ok(a.is_dir() && b.is_dir() && (a.dev(), a.ino(), a.uid()) == (b.dev(), b.ino(), b.uid()))
}

#[cfg(target_os = "linux")]
fn descriptor_path(file: &File) -> std::path::PathBuf {
    use std::os::fd::AsRawFd;
    format!("/proc/self/fd/{}", file.as_raw_fd()).into()
}

pub(crate) struct StagedArchive {
    // Drop the temporary tree before its directory descriptors so cleanup
    // stays anchored to the held parent even on abort.
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    temp: tempfile::TempDir,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    mac: macos::HeldStage,
    #[cfg(target_os = "linux")]
    parent: File,
    #[cfg(target_os = "linux")]
    stage: File,
    #[cfg(target_os = "linux")]
    visible: std::path::PathBuf,
}

#[cfg(target_os="linux")]
pub(crate) struct RetainedStage {
    parent: File,
    child: File,
    visible: std::path::PathBuf,
}

#[cfg(target_os="linux")]
impl RetainedStage {
    pub(crate) fn leaf(&self)->Option<&std::ffi::OsStr>{self.visible.file_name()}
    pub(crate) fn checked_path(&self)->io::Result<std::path::PathBuf>{
        let ancestor=self.visible.parent().ok_or_else(invalid)?;
        if !same_dir(&self.parent,&nofollow_directory(ancestor)?)?
            || !same_dir(&self.child,&nofollow_directory(&self.visible)?)? {return Err(invalid());}
        Ok(self.visible.clone())
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) struct RetainedStage(macos::HeldStage);

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl RetainedStage {
    pub(crate) fn leaf(&self) -> Option<&std::ffi::OsStr> { Some(self.0.leaf()) }
    pub(crate) fn checked_path(&self, live:&dyn Fn()->bool) -> io::Result<std::path::PathBuf> {
        self.0.checked_bundle(live)
    }
}

impl StagedArchive {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(crate) fn retain(self) -> io::Result<RetainedStage> {
        self.mac.keep().map(RetainedStage)
    }

    #[cfg(target_os="linux")]
    pub(crate) fn retain(self) -> io::Result<RetainedStage>{
        let Self{temp,parent,stage,visible}=self;
        let retained=RetainedStage{parent,child:stage,visible};
        retained.checked_path()?;
        let _ = temp.keep();
        Ok(retained)
    }
    /// Returns the original visible path only after the same held parent/child
    /// can still be reached there without following links.
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    pub(crate) fn keep(self) -> io::Result<std::path::PathBuf> {
        #[cfg(target_os = "linux")]
        {
            let ancestor = self.visible.parent().ok_or_else(invalid)?;
            if !same_dir(&self.parent, &nofollow_directory(ancestor)?)?
                || !same_dir(&self.stage, &nofollow_directory(&self.visible)?)? {
                return Err(invalid());
            }
            let _ = self.temp.keep();
            Ok(self.visible)
        }
        #[cfg(not(target_os = "linux"))]
        {
            // Compiled for parser fixtures only. The public entry point denies
            // all other native hosts before creating a directory.
            Ok(self.temp.keep())
        }
    }

    #[cfg(test)]
    fn path(&self) -> &Path {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        { self.mac.path() }
        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        { self.temp.path() }
    }
}

fn open_stage(parent: &Path) -> io::Result<StagedArchive> {
    if !parent.is_absolute() || fs::canonicalize(parent)? != parent {
        return Err(invalid());
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let held = nofollow_directory(parent)?;
        let m = held.metadata()?;
        let uid = rustix::process::geteuid().as_raw();
        if uid == 0 || m.uid() != uid || m.mode() & 0o7022 != 0 { return Err(invalid()); }
        let fd_path = descriptor_path(&held);
        // Ensure the working proc descriptor resolves to this held directory.
        if !same_dir(&held, &File::open(&fd_path)?)? { return Err(invalid()); }
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::Builder::new().prefix(".pressense-stage-")
            .permissions(fs::Permissions::from_mode(0o700)).tempdir_in(&fd_path)?;
        let name = temp.path().file_name().ok_or_else(invalid)?;
        let visible = parent.join(name);
        let stage = nofollow_directory(&visible)?;
        if !same_dir(&stage, &File::open(temp.path())?)? { return Err(invalid()); }
        let m = stage.metadata()?;
        if m.uid() != uid || m.mode() & 0o7777 != 0o700 { return Err(invalid()); }
        Ok(StagedArchive { temp, parent: held, stage, visible })
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Ok(StagedArchive { mac: macos::HeldStage::create(parent)? })
    }
    #[cfg(not(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))))]
    {
        let temp = tempfile::Builder::new().prefix(".pressense-stage-").tempdir_in(parent)?;
        Ok(StagedArchive { temp })
    }
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn create_private(path: &Path) -> io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn create_private_dir(path: &Path) -> io::Result<()> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(path)
}

/// Use a canonical owner-approved parent in a namespace controlled exclusively by
/// that owner. Distinct OS principals cannot write inside the new private child;
/// hostile same-UID processes are not independent principals. On any error the
/// TempDir is discarded. Callers must not expose or retain files on failure.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn extract_verified_tar_gz(source: File, exact_size: u64,
    expected_sha256: [u8; 32], layout: ArchiveLayout, parent: &Path,
    live: impl FnMut() -> bool) -> io::Result<StagedArchive>
{
    extract(source, exact_size, expected_sha256, layout, parent, ArchivePolicy::release(None), live)
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) fn extract_verified_mac_tar_gz(source: File, exact_size: u64,
    expected_sha256: [u8; 32], tag: &str, parent: &Path,
    live: impl FnMut() -> bool) -> io::Result<StagedArchive>
{
    // Only invoked from the exact matched Apple Silicon Candidate and asset.
    extract(source, exact_size, expected_sha256, ArchiveLayout::MacArm64, parent, ArchivePolicy::release(Some(tag)), live)
}

struct ArchivePolicy<'a> {
    mac_tag: Option<&'a str>,
    #[cfg(test)]
    audit_shape_only: bool,
}

impl<'a> ArchivePolicy<'a> {
    fn release(mac_tag: Option<&'a str>) -> Self {
        Self {
            mac_tag,
            #[cfg(test)]
            audit_shape_only: false,
        }
    }
}

fn extract(mut source: File, exact_size: u64, expected_sha256: [u8; 32],
    layout: ArchiveLayout, parent: &Path, policy: ArchivePolicy<'_>,
    mut live: impl FnMut() -> bool) -> io::Result<StagedArchive>
{
    #[cfg(test)]
    let audit_shape_only = policy.audit_shape_only;
    #[cfg(not(test))]
    let audit_shape_only = false;
    let mac_tag = policy.mac_tag;
    let allowed = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        layout == ArchiveLayout::MacArm64 && (mac_tag.is_some() || audit_shape_only)
    } else {
        mac_tag.is_none() && !cfg!(target_os = "macos")
            && (cfg!(test) || (cfg!(target_os = "linux") && layout == ArchiveLayout::LinuxX64))
    };
    if !allowed { return Err(io::ErrorKind::Unsupported.into()); }
    if exact_size == 0 || exact_size > MAX_COMPRESSED || expected_sha256 == [0; 32]
        || !source.metadata()?.is_file() || source.metadata()?.len() != exact_size {
        return Err(invalid());
    }
    still_live(&mut live)?;
    source.rewind()?;
    let exact = ExactRead { file: source, bytes: 0, max: exact_size, digest: Sha256::new() };
    let mut archive = tar::Archive::new(GzDecoder::new(BufReader::new(exact)).take(MAX_EXPANDED + 1));
    let stage = open_stage(parent)?;
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let mut stage = stage;
    #[cfg(target_os = "linux")]
    let extract_root = descriptor_path(&stage.stage);
    #[cfg(not(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))))]
    let extract_root = stage.temp.path().to_owned();
    let required = package_files(layout);
    let mut files = required.clone();
    // This advisory guide debuted after Alpha.17; its absence does not leave
    // behind an incomplete executable/runtime or firmware distribution.
    files.insert(format!("{ROOT}/developer-events.md"));
    if layout == ArchiveLayout::MacArm64 {
        files.insert(format!("{ROOT}/PresSense.app/Contents/MacOS/pressense-tune"));
    }
    let dirs = files.iter().flat_map(|name| name.match_indices('/').map(move |(i, _)| &name[..i]))
        .collect::<BTreeSet<_>>();
    let (mut seen, mut extracted, mut made) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for entry in archive.entries()?.raw(true) {
        still_live(&mut live)?;
        if seen.len() >= MAX_NODES { return Err(invalid()); }
        let entry = entry?;
        let kind = entry.header().entry_type();
        // No GNU/PAX local or global extensions, sparse, links or special nodes.
        let directory = if kind.is_dir() { true } else if kind == tar::EntryType::Regular { false }
            else { return Err(invalid()); };
        let path_bytes = entry.path_bytes().into_owned();
        let name = canonical_path(&path_bytes, directory)?;
        if !seen.insert(name.to_ascii_lowercase())
            || (directory && !dirs.contains(name)) || (!directory && !files.contains(name))
            || entry.header().link_name_bytes().is_some() {
            return Err(invalid());
        }
        let mode = entry.header().mode()?;
        if mode & !0o777 != 0 { return Err(invalid()); }
        if directory && entry.size() != 0 { return Err(invalid()); }
        if !directory && (entry.size() == 0 || entry.size() > MAX_FILE
            || (executable(name) && mode & 0o100 == 0)) {
            return Err(invalid());
        }
        // All implicit ancestors are themselves exact known directories. No
        // create_dir_all through unknown components and no overwrite.
        for (i, _) in name.match_indices('/').chain(directory.then_some((name.len(), ""))) {
            let ancestor = &name[..i];
            if !dirs.contains(ancestor) { return Err(invalid()); }
            if made.insert(ancestor.to_owned()) {
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                stage.mac.mkdir(ancestor)?;
                #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
                create_private_dir(&extract_root.join(ancestor))?;
            }
        }
        if !directory {
            let size = entry.size();
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            let mut output = stage.mac.file(name)?;
            #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
            let mut output = create_private(&extract_root.join(name))?;
            copy_exact(entry, &mut output, size, &mut live)?;
            output.flush()?;
            extracted.insert(name.to_owned());
        }
    }
    let mut expanded = archive.into_inner();
    // tar-rs stops at the first empty 512-byte header. Require another zero
    // block, zero-only padding, full gzip CRC/size verification, and no second
    // compressed member or compressed suffix.
    let mut zeroes = 0;
    let mut buf = [0u8; 8192];
    loop {
        still_live(&mut live)?;
        let n = expanded.read(&mut buf)?;
        if n == 0 { break; }
        if buf[..n].iter().any(|b| *b != 0) { return Err(invalid()); }
        zeroes += n;
    }
    if zeroes < 512 || zeroes % 512 != 0 || expanded.limit() == 0
        || !required.is_subset(&extracted) { return Err(invalid()); }
    let mut reader = expanded.into_inner().into_inner();
    if !reader.fill_buf()?.is_empty() { return Err(invalid()); }
    let exact = reader.into_inner();
    if exact.bytes != exact_size || <[u8; 32]>::from(exact.digest.finalize()) != expected_sha256 {
        return Err(invalid());
    }
    // The test-only browser archive inspection shares the production parser and
    // exact checksum, but deliberately never authorizes executing or revealing it.
    #[cfg(test)]
    if audit_shape_only {
        return Ok(stage);
    }
    // Before full archive validation every file was non-executable. Apply only
    // exact expected owner execution bits after checksum and layout acceptance.
    #[cfg(all(unix, not(all(target_os = "macos", target_arch = "aarch64"))))]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in extracted.iter().filter(|name| layout == ArchiveLayout::LinuxX64 && executable(name)) {
            still_live(&mut live)?;
            fs::set_permissions(extract_root.join(name), fs::Permissions::from_mode(0o700))?;
        }
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    stage.mac.quarantine_and_finish(mac_tag.ok_or_else(invalid)?, &mut live)?;
    still_live(&mut live)?;
    Ok(stage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::GzEncoder, Compression};

    fn fixture(layout: ArchiveLayout, extra: Option<(&str, tar::EntryType)>, missing: Option<&str>)
        -> Vec<u8>
    {
        let gzip = GzEncoder::new(Vec::new(), Compression::fast());
        let mut tar = tar::Builder::new(gzip);
        let mut append = |path: &str, kind: tar::EntryType| {
            let mut header = tar::Header::new_gnu();
            // Deliberately bypass Builder's path normalization in test fixtures.
            header.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
            header.set_entry_type(kind);
            header.set_mode(if executable(path) { 0o755 } else { 0o644 });
            let data: &[u8] = if kind == tar::EntryType::Regular { b"fixture" } else { b"" };
            header.set_size(data.len() as u64);
            header.set_cksum();
            tar.append(&header, data).unwrap();
        };
        for name in package_files(layout) {
            if Some(name.as_str()) != missing { append(&name, tar::EntryType::Regular); }
        }
        if let Some((bad, kind)) = extra { append(bad, kind); }
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn go(content: &[u8], digest: [u8;32], layout: ArchiveLayout,
        mut live: impl FnMut() -> bool) -> (tempfile::TempDir, io::Result<StagedArchive>)
    {
        let parent = tempfile::tempdir().unwrap();
        let mut compressed = tempfile::tempfile().unwrap();
        compressed.write_all(content).unwrap();
        let r = extract_verified_tar_gz(compressed, content.len() as u64, digest,
            layout, &parent.path().canonicalize().unwrap(), &mut live);
        (parent, r)
    }

    /// CI asserts that the exact compressed package (not a similar fixture)
    /// passes the production parser. Its private scratch output is dropped;
    /// nothing is revealed, launched or installed.
    #[cfg(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64")))]
    #[test]
    #[ignore = "requires the freshly assembled QA archive and its independent digest"]
    fn packaged_archive_matches_production_parser() {
        let path = std::env::var_os("PRESSENSE_QA_ARCHIVE").expect("exact packaged archive");
        let digest = std::env::var("PRESSENSE_QA_ARCHIVE_SHA256").expect("package SHA-256 receipt");
        let mut sha = [0; 32];
        hex::decode_to_slice(digest, &mut sha).expect("lowercase binary SHA-256");
        let file = File::open(path).expect("open the exact archive");
        let size = file.metadata().unwrap().len();
        let scratch = tempfile::tempdir().expect("private scratch namespace");
        let parent = scratch.path().canonicalize().unwrap();
        #[cfg(target_os = "linux")]
        let stage = extract_verified_tar_gz(file, size, sha, ArchiveLayout::LinuxX64, &parent, || true);
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let stage = extract(file, size, sha, ArchiveLayout::MacArm64, &parent,
            ArchivePolicy { mac_tag: None, audit_shape_only: true }, || true);
        let stage = stage.expect("the actual archive must pass exact shape and SHA-256 verification");
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            use std::os::unix::fs::PermissionsExt;
            let image = stage.path().join(ROOT).join("PresSense.app/Contents/MacOS/pressense-desktop");
            assert_eq!(fs::metadata(image).unwrap().permissions().mode() & 0o111, 0);
            assert!(stage.mac.checked_bundle(&||true).is_err());
        }
        drop(stage);
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn accepts_only_complete_expected_tree() {
        for layout in [ArchiveLayout::LinuxX64, ArchiveLayout::MacArm64] {
            let content = fixture(layout, None, None);
            let (_parent, result) = go(&content, Sha256::digest(&content).into(), layout, || true);
            let stage = result.unwrap();
            assert!(stage.path().join(ROOT).is_dir());
            let leaf = if layout == ArchiveLayout::LinuxX64 { "pressense-desktop" }
                else { "PresSense.app/Contents/MacOS/pressense-desktop" };
            let path = stage.path().join(ROOT).join(leaf);
            assert_eq!(fs::read(path).unwrap(), b"fixture");
        }
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn rejects_traversal_link_case_collision_pax_and_wrong_layout() {
        let l = ArchiveLayout::LinuxX64;
        for entry in [
            ("PresSense-portable/../escape", tar::EntryType::Regular),
            ("/escape", tar::EntryType::Regular),
            ("PresSense-portable/\\escape", tar::EntryType::Regular),
            ("PresSense-portable/PRESSENSE", tar::EntryType::Regular),
            ("PresSense-portable/pressense", tar::EntryType::Regular),
            ("PresSense-portable/path", tar::EntryType::Symlink),
            ("PresSense-portable/path", tar::EntryType::Link),
            ("PresSense-portable/path", tar::EntryType::XHeader),
            ("PresSense-portable/PresSense.app/Contents/Info.plist", tar::EntryType::Regular),
        ] {
            let content = fixture(l, Some(entry), None);
            let (parent, result) = go(&content, Sha256::digest(&content).into(), l, || true);
            assert!(result.is_err(), "unexpected admission of {}", entry.0);
            assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
        }
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn checksum_structure_trailer_and_cancellation_all_discard_outputs() {
        let l = ArchiveLayout::LinuxX64;
        let good = fixture(l, None, None);
        let (parent, result) = go(&good, [1;32], l, || true);
        assert!(result.is_err());
        assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);

        let mut joined = good.clone();
        joined.extend_from_slice(&good);
        for content in [
            fixture(l, None, Some("PresSense-portable/camera/libonnxruntime.so")),
            good[..good.len()-3].to_vec(),
            joined,
        ] {
            let (parent, result) = go(&content, Sha256::digest(&content).into(), l, || true);
            assert!(result.is_err());
            assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
        }
        let mut checks = 0;
        let (parent, result) = go(&good, Sha256::digest(&good).into(), l, || {
            checks += 1;
            checks < 6
        });
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn retained_stage_refuses_same_name_child_replacement() {
        if rustix::process::geteuid().is_root() { return; }
        let scratch=tempfile::tempdir().unwrap();
        let parent=scratch.path().join("exact-parent");
        create_private_dir(&parent).unwrap();
        let retained=open_stage(&parent.canonicalize().unwrap()).unwrap().retain().unwrap();
        let path=retained.checked_path().unwrap();
        fs::rename(&path,parent.join("moved-original")).unwrap();
        create_private_dir(&path).unwrap();
        assert!(retained.checked_path().is_err());
        assert!(path.is_dir());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn held_namespace_survives_rename_and_refuses_reveal_to_replacement() {
        if rustix::process::geteuid().is_root() { return; }
        let scratch = tempfile::tempdir().unwrap();
        let parent = scratch.path().join("exact-parent");
        create_private_dir(&parent).unwrap();
        let parent = parent.canonicalize().unwrap();
        let held = open_stage(&parent).unwrap();
        let fd = descriptor_path(&held.stage);
        let moved = scratch.path().join("moved-parent");
        let name = held.visible.file_name().unwrap().to_owned();
        fs::rename(&parent, &moved).unwrap();
        create_private_dir(&parent).unwrap();
        create_private_dir(&parent.join(&name)).unwrap();
        create_private(&fd.join("fixture")).unwrap();
        assert!(moved.join(&name).join("fixture").is_file());
        assert!(!parent.join(&name).join("fixture").exists());
        assert!(held.keep().is_err());
        assert!(!moved.join(&name).exists());
        assert!(parent.join(&name).exists());
    }
}
