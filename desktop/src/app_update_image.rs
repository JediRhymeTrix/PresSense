//! Candidate Windows verifier identity enrollment, never a process launcher.
use crate::pinned_settings_file::{LeafMode, PinnedLocalFile};
use std::{ffi::OsStr, path::{Path, PathBuf}};

const VERIFIER: &str = "pressense-update-verifier.exe";
const METADATA: &str = "pressense-update-metadata.exe";
const ARTIFACT: &str = "pressense-update-artifact.exe";

#[derive(Clone, Copy, Eq, PartialEq)]
#[repr(u32)]
pub(crate) enum Role { Verify = 1, Metadata = 2, Artifact = 3, Distribution = 5 }

impl Role {
    fn leaf(self) -> &'static str { match self { Self::Verify | Self::Distribution => VERIFIER, Self::Metadata => METADATA, Self::Artifact => ARTIFACT } }
    fn digest(self) -> Option<&'static str> {
        match self {
            Self::Verify | Self::Distribution => option_env!("PRESSENSE_UPDATE_VERIFIER_SHA256"),
            Self::Metadata => option_env!("PRESSENSE_UPDATE_METADATA_SHA256"),
            Self::Artifact => option_env!("PRESSENSE_UPDATE_ARTIFACT_SHA256"),
        }
    }
}

// Moves only from the existing authenticated/native enrollment caller.
// The production Check receiver never chooses these paths from argv,
// environment, current_exe siblings, a release bundle, or caller text.
#[cfg(feature = "verified-app-updates")]
pub(crate) struct NativeCompanionFiles {
    pub(crate) owner_image: std::os::windows::io::OwnedHandle,
    pub(crate) tools_directory: std::os::windows::io::OwnedHandle,
    pub(crate) staging_directory: std::os::windows::io::OwnedHandle,
    pub(crate) by_role: [std::os::windows::io::OwnedHandle; 3],
}

#[cfg(feature = "verified-app-updates")]
mod managed_pins {
    use super::*;
    use std::{
        ffi::{c_void, OsString}, os::windows::{ffi::OsStringExt, io::{AsRawHandle, RawHandle}},
    };

    #[repr(C)]
    #[derive(Clone, Copy, Default, Eq, PartialEq)]
    struct FileIdentity { volume: u64, bytes: [u8; 16] }

    unsafe extern "system" {
        fn GetFileInformationByHandleEx(file: RawHandle, class: i32, output: *mut c_void, bytes: u32) -> i32;
        fn GetFinalPathNameByHandleW(file: RawHandle, out: *mut u16, count: u32, flags: u32) -> u32;
    }

    fn native_identity(file: RawHandle) -> Option<FileIdentity> {
        let mut result = FileIdentity::default();
        let same = unsafe { GetFileInformationByHandleEx(file, 18,
            (&mut result as *mut FileIdentity).cast(), std::mem::size_of::<FileIdentity>() as u32) };
        (same != 0 && result.volume != 0 && result.bytes != [0; 16]).then_some(result)
    }

    fn same_file(a: RawHandle, b: RawHandle) -> bool {
        native_identity(a).is_some_and(|id| native_identity(b) == Some(id))
    }

    fn fixed_letter(path: &Path) -> Option<u8> {
        use std::path::{Component, Prefix};
        match path.components().next()? {
            Component::Prefix(prefix) => match prefix.kind() {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(letter.to_ascii_uppercase()),
                _ => None,
            },
            _ => None,
        }
    }

    fn held_path(file: RawHandle) -> Option<PathBuf> {
        let mut wide = vec![0; 32768];
        let size = unsafe { GetFinalPathNameByHandleW(file, wide.as_mut_ptr(), wide.len() as u32, 0) };
        let n = usize::try_from(size).ok()?;
        if n == 0 || wide.get(n) != Some(&0) || wide[..n].contains(&0) { return None; }
        let value = PathBuf::from(OsString::from_wide(&wide[..n]));
        value.is_absolute().then_some(value)
    }

    #[test]
    fn held_external_companion_handles_are_compared_by_native_identity() {
        use std::{fs::File, os::windows::fs::OpenOptionsExt};
        let root = tempfile::tempdir().unwrap();
        let dir = File::options().access_mode(0x81).share_mode(3)
            .custom_flags(0x02200000).open(root.path()).unwrap();
        let pinned = pin_dir(dir.as_raw_handle(), "unused-check-probe").unwrap();
        assert!(same_file(dir.as_raw_handle(), pinned.update_directory_handle().unwrap()));
        assert!(held_path(dir.as_raw_handle()).unwrap().is_absolute());
        let a = root.path().join("a");
        let other = root.path().join("b");
        std::fs::write(&a, b"same bytes").unwrap();
        std::fs::write(&other, b"same bytes").unwrap();
        let a = File::open(a).unwrap();
        let copy = a.try_clone().unwrap();
        let other = File::open(other).unwrap();
        assert!(same_file(a.as_raw_handle(), copy.as_raw_handle()));
        assert!(!same_file(a.as_raw_handle(), other.as_raw_handle()));
    }

    fn pin_dir(file: RawHandle, leaf: &str) -> Option<PinnedLocalFile> {
        let path = held_path(file)?;
        let pinned = PinnedLocalFile::open(&path, OsStr::new(leaf), LeafMode::ReadOnly).ok()?;
        (same_file(pinned.update_directory_handle()?, file) && pinned.enrolled_parent_on_fixed_ntfs())
            .then_some(pinned)
    }

    pub(crate) struct ManagedCompanionPins {
        files: NativeCompanionFiles,
        tools: PinnedLocalFile,
        staging: PinnedLocalFile,
        witness: [VerifierImage; 3],
    }

    impl ManagedCompanionPins {
        const ROLES: [Role; 3] = [Role::Metadata, Role::Artifact, Role::Verify];

        pub(crate) fn capture(files: NativeCompanionFiles) -> Option<Self> {
            let tools = pin_dir(files.tools_directory.as_raw_handle(), "pressense-update-verifier.exe")?;
            let staging = pin_dir(files.staging_directory.as_raw_handle(), "managed-stage-hold")?;
            if same_file(files.tools_directory.as_raw_handle(), files.staging_directory.as_raw_handle())
                || files.by_role.iter().enumerate().any(|(i, file)|
                    same_file(file.as_raw_handle(), files.owner_image.as_raw_handle())
                    || files.by_role[..i].iter().any(|other| same_file(file.as_raw_handle(), other.as_raw_handle()))) {
                return None;
            }
            let owner = held_path(files.owner_image.as_raw_handle())?;
            let installed = owner.parent()?;
            let volume = fixed_letter(installed)?;
            if fixed_letter(tools.root()) != Some(volume) || fixed_letter(staging.root()) != Some(volume)
                || installed.starts_with(tools.root()) || tools.root().starts_with(installed)
                || staging.root().starts_with(installed) || installed.starts_with(staging.root())
                || staging.root().starts_with(tools.root()) || tools.root().starts_with(staging.root()) { return None; }
            let pins = Self::ROLES.into_iter().zip(files.by_role.iter()).map(|(role, file)|
                Self::pin(&files, &tools, role, file.as_raw_handle())).collect::<Option<Vec<_>>>()?;
            let witness = pins.try_into().ok()?;
            let data = Self { files, tools, staging, witness };
            data.current().then_some(data)
        }

        fn pin(files: &NativeCompanionFiles, tools: &PinnedLocalFile, role: Role, native: RawHandle)
            -> Option<VerifierImage> {
            let owner = held_path(files.owner_image.as_raw_handle())?;
            let mut desktop = PinnedLocalFile::open(owner.parent()?, owner.file_name()?, LeafMode::ReadOnly).ok()?;
            desktop.pin_leaf().ok()?;
            let mut verifier = PinnedLocalFile::open(tools.root(), OsStr::new(role.leaf()), LeafMode::ReadOnly).ok()?;
            verifier.pin_leaf().ok()?;
            if !desktop.enrolled_parent_on_fixed_ntfs() || !verifier.enrolled_parent_on_fixed_ntfs()
                || !same_file(desktop.update_image_handle()?, files.owner_image.as_raw_handle())
                || !same_file(verifier.update_image_handle()?, native)
                || verifier.bounded_sha256().as_deref() != Some(role.digest()?) { return None; }
            let image = VerifierImage { role, desktop, verifier };
            image.current_path()?;
            Some(image)
        }

        pub(crate) fn current(&self) -> bool {
            self.tools.verify_unchanged().is_ok() && self.staging.verify_unchanged().is_ok()
                && self.tools.update_directory_handle().is_some_and(|p| same_file(p, self.files.tools_directory.as_raw_handle()))
                && self.staging.update_directory_handle().is_some_and(|p| same_file(p, self.files.staging_directory.as_raw_handle()))
                && self.witness.iter().zip(self.files.by_role.iter()).all(|(image,file)| {
                    image.current_path().is_some()
                        && image.launch_pins().is_some_and(|(_, owner, role)|
                            same_file(owner, self.files.owner_image.as_raw_handle()) && same_file(role, file.as_raw_handle()))
                })
        }

        pub(crate) fn stage(&self) -> Option<&Path> { self.current().then(|| self.staging.root()) }

        pub(crate) fn repin(&self, role: Role) -> Option<VerifierImage> {
            let idx = Self::ROLES.into_iter().position(|candidate| candidate == role)?;
            if !self.current() { return None; }
            let image = Self::pin(&self.files, &self.tools, role, self.files.by_role[idx].as_raw_handle())?;
            self.current().then_some(image)
        }
    }
}

#[cfg(feature = "verified-app-updates")]
pub(crate) use managed_pins::ManagedCompanionPins;

pub(crate) struct VerifierImage {
    role: Role,
    desktop: PinnedLocalFile,
    verifier: PinnedLocalFile,
}

impl VerifierImage {
    pub(super) fn role(&self) -> Role { self.role }

    pub(crate) fn current(role: Role) -> Option<Self> {
        let owner = std::env::current_exe().ok()?;
        Self::pin(&owner, role, role.digest()?)
    }

    pub(super) fn pin(owner: &Path, role: Role, expected: &str) -> Option<Self> {
        if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return None;
        }
        let dir = owner.parent()?;
        let mut desktop = PinnedLocalFile::open(dir, owner.file_name()?, LeafMode::ReadOnly).ok()?;
        desktop.pin_leaf().ok()?;
        desktop.file_id()?;
        let mut verifier = PinnedLocalFile::open(dir, OsStr::new(role.leaf()), LeafMode::ReadOnly).ok()?;
        verifier.pin_leaf().ok()?;
        if verifier.bounded_sha256().as_deref() != Some(expected) { return None; }
        let image = Self { role, desktop, verifier };
        image.current_path()?;
        Some(image)
    }

    // Only a reviewed owner launcher may consume this fixed adjacent path
    // while retaining both identity pins through exact child retirement.
    #[cfg(any(pressense_transient, feature = "verified-app-updates"))]
    pub(crate) fn launch_pins(&self) -> Option<(Role, std::os::windows::io::RawHandle, std::os::windows::io::RawHandle)> {
        self.current_path()?;
        Some((self.role, self.desktop.update_image_handle()?, self.verifier.update_image_handle()?))
    }

    pub(crate) fn current_path(&self) -> Option<PathBuf> {
        self.desktop.verify_unchanged().ok()?;
        self.verifier.verify_unchanged().ok()?;
        Some(self.verifier.path().to_owned())
    }
}

#[test]
fn app_update_requires_pin_for_exact_bundled_verifier_image() {
    use sha2::{Digest, Sha256};
    let folder = tempfile::tempdir().unwrap();
    let owner = folder.path().join("pressense-desktop.exe");
    std::fs::write(&owner, b"fake owner").unwrap();
    let proof = hex::encode(Sha256::digest(b"expected verifier"));
    assert!(VerifierImage::pin(&owner, Role::Verify, &proof).is_none());
    let target = folder.path().join(VERIFIER);
    std::fs::write(&target, b"wrong verifier").unwrap();
    assert!(VerifierImage::pin(&owner, Role::Verify, &proof).is_none());
    std::fs::write(&target, b"expected verifier").unwrap();
    assert!(VerifierImage::pin(&owner, Role::Verify, "").is_none());
    assert!(VerifierImage::pin(&owner, Role::Metadata, &proof).is_none());
    let pin = VerifierImage::pin(&owner, Role::Verify, &proof).unwrap();
    assert_eq!(pin.current_path(), Some(std::fs::canonicalize(&target).unwrap()));
    assert!(std::fs::write(&target, b"replacement").is_err());
    assert!(std::fs::rename(&target, folder.path().join("renamed")).is_err());
}
