use std::fs;
use std::path::Path;

use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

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
            if manifest.target == "esp32c3"
                && manifest.board.as_deref() == Some("supermini-4m") =>
        {
            4 * 1024 * 1024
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
    Ok(Candidate {
        version,
        channel,
        target: manifest.target,
        asset: manifest.asset,
        bytes,
    })
}

// The prototype exercises this contract with an injected backend. The live
// desktop never wraps an unverified flasher or guesses a board from its VID/PID.
#[cfg(test)]
mod flash {
    use super::*;

    pub struct Target {
        pub bootloader: bool,
        pub esp32_c3: bool,
        pub flash_mib: u8,
    }

    pub trait Device {
        fn verify_selected_identity(&mut self) -> Result<(), String>;
        fn probe(&mut self) -> Result<Target, String>;
        fn write(&mut self, image: &[u8], progress: &mut dyn FnMut(u8)) -> Result<(), String>;
        fn fresh_version(&mut self) -> Result<Version, String>;
    }

    pub fn write_verified(
        device: &mut impl Device,
        artifact: &Candidate,
        released: bool,
        board_confirmed: bool,
        user_confirmed: bool,
        progress: &mut dyn FnMut(u8),
    ) -> Result<(), String> {
        if !released
            || !board_confirmed
            || !user_confirmed
            || artifact.channel != Channel::Firmware
            || artifact.target != "esp32c3"
        {
            return Err("Release the port and confirm the board and exact write.".into());
        }
        device.verify_selected_identity()?;
        let target = device.probe()?;
        if !target.bootloader {
            return Err("Hold BOOT, tap RESET, then select the re-enumerated device.".into());
        }
        if !target.esp32_c3 || target.flash_mib != 4 {
            return Err("Probed chip or flash size mismatch.".into());
        }
        device.write(&artifact.bytes, progress)?;
        if device.fresh_version()? != artifact.version {
            return Err("Post-reset firmware version mismatch.".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn feed(channel: Channel) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let bytes = b"synthetic fixture";
        let firmware = channel == Channel::Firmware;
        let target = if firmware {
            "esp32c3".into()
        } else {
            format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
        };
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
    fn validates_signature_channel_version_and_artifact_bytes() {
        let (dir, key) = feed(Channel::App);
        let check = |channel, current: Option<&Version>| verify(dir.path(), &key, channel, current);
        assert!(check(Channel::App, Some(&Version::new(2, 0, 0))).is_ok());
        assert!(check(Channel::App, Some(&Version::new(3, 1, 4))).is_err());
        assert!(check(Channel::Firmware, None).is_err());
        assert!(verify(dir.path(), &"ab".repeat(32), Channel::App, None).is_err());
        fs::write(dir.path().join("item.bin"), b"synthetic fixturz").unwrap();
        assert!(check(Channel::App, None).is_err());
    }

    struct Mock {
        seen: bool,
        bootloader: bool,
        capacity: u8,
        writes: u8,
        version: Option<Version>,
    }

    impl flash::Device for Mock {
        fn verify_selected_identity(&mut self) -> Result<(), String> {
            self.seen
                .then_some(())
                .ok_or("Selected USB identity disappeared".into())
        }
        fn probe(&mut self) -> Result<flash::Target, String> {
            Ok(flash::Target {
                bootloader: self.bootloader,
                esp32_c3: true,
                flash_mib: self.capacity,
            })
        }
        fn write(&mut self, _: &[u8], progress: &mut dyn FnMut(u8)) -> Result<(), String> {
            self.writes += 1;
            progress(76);
            Ok(())
        }
        fn fresh_version(&mut self) -> Result<Version, String> {
            self.version
                .clone()
                .ok_or("The bridge did not return".into())
        }
    }

    #[test]
    fn flash_requires_confirmation_identity_rom_target_and_return_version() {
        let (dir, key) = feed(Channel::Firmware);
        let candidate = verify(dir.path(), &key, Channel::Firmware, None).unwrap();
        let mut device = Mock {
            seen: true,
            bootloader: false,
            capacity: 4,
            writes: 0,
            version: None,
        };
        let run = |device: &mut Mock, released, board, confirmed| {
            flash::write_verified(device, &candidate, released, board, confirmed, &mut |_| {})
        };
        assert!(run(&mut device, false, true, true).is_err());
        assert!(run(&mut device, true, false, true).is_err());
        assert!(run(&mut device, true, true, false).is_err());
        assert!(run(&mut device, true, true, true).is_err());
        device.bootloader = true;
        device.capacity = 8;
        assert!(run(&mut device, true, true, true).is_err());
        device.capacity = 4;
        device.seen = false;
        assert!(run(&mut device, true, true, true).is_err());
        assert_eq!(device.writes, 0);
        device.seen = true;
        assert!(run(&mut device, true, true, true).is_err());
        device.version = Some(Version::new(2, 0, 0));
        assert!(run(&mut device, true, true, true).is_err());
        device.version = Some(candidate.version.clone());
        let mut progress = 0;
        assert!(
            flash::write_verified(&mut device, &candidate, true, true, true, &mut |value| {
                progress = value
            })
            .is_ok()
        );
        assert_eq!(progress, 76);
    }
}
