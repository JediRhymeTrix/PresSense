use std::fs;
use std::path::Path;

use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::firmware::Board;
use crate::native;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    App,
    Firmware,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u8,
    channel: Channel,
    version: VersionString,
    target: String,
    board: Option<String>,
    asset: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(transparent)]
struct VersionString(String);

pub struct Candidate {
    pub version: Version,
    pub channel: Channel,
    pub target: String,
    pub asset: String,
    pub bytes: Vec<u8>,
}

fn local_file(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !meta.is_file() || meta.len() > limit {
        return Err("Expected a regular, bounded local file.".into());
    }
    native::read(path, limit)?.ok_or("The feed file disappeared.".into())
}

pub fn verify(
    feed: &Path,
    key: &str,
    channel: Channel,
    installed: Option<&Version>,
) -> Result<Candidate, String> {
    let manifest = local_file(&feed.join("manifest.json"), 8192)?;
    let signature = local_file(&feed.join("manifest.sig"), 256)?;
    let signature = std::str::from_utf8(&signature).map_err(|_| "Invalid signature file")?;
    let signature = hex::decode(signature.trim()).map_err(|_| "Invalid signature hex")?;
    let signature =
        Signature::from_slice(&signature).map_err(|_| "Invalid Ed25519 signature length")?;
    let mut public = [0u8; 32];
    hex::decode_to_slice(key.trim(), &mut public)
        .map_err(|_| "Enter a trusted 32-byte Ed25519 public key in hex.")?;
    let public = VerifyingKey::from_bytes(&public).map_err(|_| "Invalid Ed25519 public key")?;
    public
        .verify_strict(&manifest, &signature)
        .map_err(|_| "Manifest signature mismatch")?;
    let manifest: Manifest =
        serde_json::from_slice(&manifest).map_err(|error| error.to_string())?;
    if manifest.schema != 1 || manifest.channel != channel {
        return Err("Manifest schema or update channel mismatch.".into());
    }
    let host = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let limit = match channel {
        Channel::App if manifest.target == host && manifest.board.is_none() => 64 * 1024 * 1024,
        Channel::Firmware
            if Board::from_target(&manifest.target).is_some()
                && manifest.board.as_deref() == Some("supermini-4m") =>
        {
            1024 * 1024
        }
        _ => return Err("Manifest target or board variant mismatch.".into()),
    };
    let version = Version::parse(&manifest.version.0).map_err(|_| "Invalid release version")?;
    if installed.is_some_and(|current| &version <= current) {
        return Err("The feed has no newer version.".into());
    }
    let name = &manifest.asset;
    if name.is_empty()
        || name.len() > 80
        || name.starts_with('.')
        || name.contains("..")
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte))
        || (channel == Channel::Firmware && !name.ends_with(".bin"))
    {
        return Err("Expected a safe, local artifact filename.".into());
    }
    if manifest.size == 0 || manifest.size > limit {
        return Err("Artifact size is out of range.".into());
    }
    let bytes = local_file(&feed.join(name), manifest.size)?;
    let mut hash = [0; 32];
    hex::decode_to_slice(&manifest.sha256, &mut hash).map_err(|_| "Invalid artifact SHA-256")?;
    if bytes.len() as u64 != manifest.size || Sha256::digest(&bytes)[..] != hash {
        return Err("Artifact size or checksum mismatch.".into());
    }
    if channel == Channel::Firmware
        && !Board::from_target(&manifest.target).is_some_and(|board| board.verify_app(&bytes, &version.to_string()))
    {
        return Err("Firmware image chip, project, or embedded version disagrees with the signed manifest.".into());
    }
    Ok(Candidate {
        version,
        channel,
        target: manifest.target,
        asset: manifest.asset,
        bytes,
    })
}

// The distributed desktop stages only. No executable or restart command comes
// from the feed. A failed receiver leaves a verified package for manual retry.
pub fn stage_app(candidate: &Candidate, root: &Path) -> Result<(), String> {
    stage_with(candidate, root, |_| Ok(()))
}

fn stage_with(candidate: &Candidate, root: &Path,
    receive: impl FnOnce(&mut fs::File) -> std::io::Result<()>) -> Result<(), String> {
    use std::io::{Read, Seek};
    if candidate.channel != Channel::App { return Err("Select an app update.".into()); }
    let mut dir = root.to_owned();
    fs::create_dir_all(root).map_err(|_| "Cannot create the profile folder.")?;
    for name in ["staged".to_owned(), candidate.version.to_string()] {
        dir.push(name);
        match fs::create_dir(&dir) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err("Cannot create the update folder. Check write access.".into()),
        }
        let meta = fs::symlink_metadata(&dir).map_err(|_| "Cannot inspect update folder.")?;
        if !meta.is_dir() || meta.is_symlink() { return Err("Use an ordinary local update folder.".into()); }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 { return Err("Redirected update folders are unsupported.".into()); }
        }
    }
    let path = dir.join(&candidate.asset);
    native::save_file(&path, &candidate.bytes)?;
    let mut file = fs::File::open(&path).map_err(|_| "Cannot reopen the staged update.")?;
    let check = || "Staged package verification failed. Check the signed feed and retry.".to_string();
    let mut digest = Sha256::new();
    let count = std::io::copy(&mut (&mut file).take(candidate.bytes.len() as u64 + 1), &mut digest)
        .map_err(|_| check())?;
    if count != candidate.bytes.len() as u64 || digest.finalize()[..] != Sha256::digest(&candidate.bytes)[..] {
        return Err(check());
    }
    file.rewind().map_err(|_| check())?;
    receive(&mut file).map_err(|_| "Update handoff failed. The running app is unchanged. Retry from the verified package.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn feed(channel: Channel, target: &str, bytes: &[u8]) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let firmware = channel == Channel::Firmware;
        let manifest = serde_json::to_vec(&serde_json::json!({
            "schema":1, "channel":if firmware {"firmware"} else {"app"},
            "version":"3.1.4","target":target,"board":firmware.then_some("supermini-4m"),
            "asset":"item.bin","size":bytes.len(),"sha256":hex::encode(Sha256::digest(bytes)),
        }))
        .unwrap();
        let signer = SigningKey::from_bytes(&[93u8; 32]);
        fs::write(dir.path().join("manifest.json"), &manifest).unwrap();
        fs::write(
            dir.path().join("manifest.sig"),
            hex::encode(signer.sign(&manifest).to_bytes()),
        )
        .unwrap();
        fs::write(dir.path().join("item.bin"), bytes).unwrap();
        (dir, hex::encode(signer.verifying_key().to_bytes()))
    }

    #[test]
    fn failed_handoff_keeps_the_running_install_and_allows_retry() {
        use std::io::Read;
        let target = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let (feed, key) = feed(Channel::App, &target, b"signed fixture");
        let candidate = verify(feed.path(), &key, Channel::App, Some(&Version::new(2,0,0))).unwrap();
        let root = tempfile::tempdir().unwrap();
        let working = root.path().join("running-app");
        fs::write(&working, b"working").unwrap();
        let mut calls = 0;
        let error = stage_with(&candidate, root.path(), |file| {
            calls += 1;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            assert_eq!(bytes, b"signed fixture");
            Err(std::io::ErrorKind::PermissionDenied.into())
        }).unwrap_err();
        assert!(error.contains("unchanged") && error.contains("Retry"));
        assert_eq!(calls, 1);
        assert_eq!(fs::read(&working).unwrap(), b"working");
        assert_eq!(fs::read(root.path().join("staged/3.1.4/item.bin")).unwrap(), b"signed fixture");
        stage_app(&candidate, root.path()).unwrap();
        let bad = tempfile::tempdir().unwrap();
        fs::write(bad.path().join("staged"), b"unrelated").unwrap();
        assert!(stage_with(&candidate, bad.path(), |_| panic!("must not hand off")).is_err());
    }

    #[test]
    fn validates_signature_channel_version_and_artifact_bytes() {
        let target = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let (dir, key) = feed(Channel::App, &target, b"synthetic fixture");
        let check = |channel, current: Option<&Version>| verify(dir.path(), &key, channel, current);
        assert!(check(Channel::App, Some(&Version::new(2, 0, 0))).is_ok());
        assert!(check(Channel::App, Some(&Version::new(3, 1, 4))).is_err());
        assert!(check(Channel::Firmware, None).is_err());
        assert!(verify(dir.path(), &"ab".repeat(32), Channel::App, None).is_err());
        fs::write(dir.path().join("item.bin"), b"synthetic fixturz").unwrap();
        assert!(check(Channel::App, None).is_err());
    }

    #[test]
    fn firmware_signatures_cover_both_targets_and_embedded_identity() {
        use crate::firmware::Board;
        for (target, id) in [("esp32s3", 9u16), ("esp32c3", 5u16)] {
            let mut app = vec![0u8; 256];
            app[0] = 0xe9;
            app[1] = 1;
            app[12..14].copy_from_slice(&id.to_le_bytes());
            app[32..36].copy_from_slice(&0xABCD5432u32.to_le_bytes());
            app[80..96].copy_from_slice(b"pressense_bridge");
            app[48..53].copy_from_slice(b"3.1.4");
            let board = Board::from_target(target).unwrap();
            assert!(board.verify_app(&app, "3.1.4"));
            let (dir, key) = feed(Channel::Firmware, target, &app);
            assert!(verify(dir.path(), &key, Channel::Firmware, Some(&Version::new(3, 1, 3))).is_ok());
            assert!(verify(dir.path(), &key, Channel::Firmware, Some(&Version::new(3, 1, 4))).is_err());
            let wrong_target = if id == 9 { "esp32c3" } else { "esp32s3" };
            let (dir, key) = feed(Channel::Firmware, wrong_target, &app);
            assert!(verify(dir.path(), &key, Channel::Firmware, None).is_err());
            app[48..53].copy_from_slice(b"3.1.5");
            let (dir, key) = feed(Channel::Firmware, target, &app);
            assert!(verify(dir.path(), &key, Channel::Firmware, None).is_err());
        }
    }
}
