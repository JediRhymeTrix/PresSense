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
