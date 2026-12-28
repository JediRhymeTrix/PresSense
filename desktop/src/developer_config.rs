//! Account-bound endpoint storage. This file is not a GUI or native profile
//! key and must never be read/exported by a diagnostics or renderer process.
use crate::{
    developer_settings::Settings,
    native::{self, Paths},
    pinned_settings_file::{LeafMode, PinnedLocalFile},
};
use std::{ffi::OsStr, path::Path};

const NAME: &str = "developer-events.v1.dat";
const MAGIC: &[u8] = b"PSDE1\0";
const MAX_PROTECTED: usize = 8192;
const UNAVAILABLE: &str = "PresSense couldn't verify the private Developer Settings.";

trait Seal {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, String>;
    fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, String>;
}

struct CurrentUser;

impl Seal for CurrentUser {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, String> { dpapi(plain, true) }
    fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, String> { dpapi(sealed, false) }
}

fn dpapi(input: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB},
    };
    if input.is_empty() || input.len() > MAX_PROTECTED { return Err(UNAVAILABLE.into()); }
    let data = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr().cast_mut() };
    // Stable domain label, not a secret. No machine-wide or UI fallback.
    const DOMAIN: &[u8] = b"PresSense Developer Settings V1";
    let entropy = CRYPT_INTEGER_BLOB { cbData: DOMAIN.len() as u32, pbData: DOMAIN.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: the input blobs borrow bounded valid slices; null arguments are
    // documented optional fields; DPAPI returns its local allocation to us.
    let status = unsafe {
        if protect {
            CryptProtectData(&data, null(), &entropy, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&data, null_mut(), &entropy, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        }
    };
    if output.pbData.is_null() { return Err(UNAVAILABLE.into()); }
    let count = output.cbData as usize;
    let result = if status != 0 && count != 0 && count <= MAX_PROTECTED {
        // SAFETY: DPAPI returned count readable bytes owned by this call.
        Ok(unsafe { std::slice::from_raw_parts(output.pbData, count) }.to_vec())
    } else { Err(UNAVAILABLE.into()) };
    // Minimize the lifetime of this particular DPAPI plaintext allocation;
    // in-memory settings themselves still hold the configured endpoint.
    unsafe {
        if !protect && status != 0 && count <= MAX_PROTECTED {
            for i in 0..count { std::ptr::write_volatile(output.pbData.add(i), 0); }
        }
        LocalFree(output.pbData.cast());
    }
    result
}

fn read(root: &Path, mode: LeafMode) -> Result<(PinnedLocalFile, Option<Vec<u8>>), String> {
    let mut pin = PinnedLocalFile::open(root, OsStr::new(NAME), mode).map_err(|_| UNAVAILABLE)?;
    pin.pin_leaf().map_err(|_| UNAVAILABLE)?;
    let bytes = pin.read().map_err(|_| UNAVAILABLE)?;
    pin.verify_unchanged().map_err(|_| UNAVAILABLE)?;
    if bytes.as_ref().is_some_and(|b| b.len() <= MAGIC.len() || b.len() > MAX_PROTECTED) {
        return Err(UNAVAILABLE.into());
    }
    Ok((pin, bytes))
}

pub(crate) struct Saved {
    sealed: Option<Vec<u8>>,
    pub(crate) settings: Settings,
}

impl Saved {
    pub(crate) fn load(paths: &Paths) -> Result<Self, String> { Self::load_with(paths, &CurrentUser) }

    pub(crate) fn pin_for_launch(paths: &Paths) -> Result<(PinnedLocalFile, Self), String> {
        let (pin, sealed) = read(&paths.root, LeafMode::ReadOnly)?;
        Ok((pin, Self::decode(sealed, &CurrentUser)?))
    }

    fn load_with(paths: &Paths, seal: &impl Seal) -> Result<Self, String> {
        let (_, sealed) = read(&paths.root, LeafMode::ReadOnly)?;
        Self::decode(sealed, seal)
    }

    fn decode(sealed: Option<Vec<u8>>, seal: &impl Seal) -> Result<Self, String> {
        let settings = if let Some(bytes) = sealed.as_deref() {
            let payload = bytes.strip_prefix(MAGIC).ok_or(UNAVAILABLE)?;
            let plain = seal.unprotect(payload)?;
            Settings::parse(&plain).map_err(|_| UNAVAILABLE)?
        } else { Settings::default() };
        Ok(Self { sealed, settings })
    }

    pub(crate) fn stage(&self, paths: &Paths, next: Settings) -> Result<Stage, String> {
        self.stage_with(paths, next, &CurrentUser)
    }

    fn stage_with(&self, paths: &Paths, next: Settings, seal: &impl Seal) -> Result<Stage, String> {
        let (before, current) = read(&paths.root, LeafMode::ReplaceExclusive)?;
        let writer = native::profile_writer_existing_plain(paths).map_err(|_| UNAVAILABLE)?;
        if current != self.sealed { return Err("Developer Settings changed elsewhere. Reopen PresSense.".into()); }
        let file = if self.settings == next {
            None
        } else {
            let mut bytes = MAGIC.to_vec();
            let plain = next.serialize_for_save().map_err(|_| UNAVAILABLE)?;
            bytes.extend(seal.protect(&plain)?);
            if bytes.len() > MAX_PROTECTED { return Err(UNAVAILABLE.into()); }
            let file = native::stage_file(before.path(), &bytes).map_err(|_| UNAVAILABLE)?;
            Some((file, bytes))
        };
        Ok(Stage { paths: paths.clone(), before, original: current, next, file, _writer: writer })
    }
}

pub(crate) struct Stage {
    paths: Paths,
    before: PinnedLocalFile,
    original: Option<Vec<u8>>,
    next: Settings,
    file: Option<(native::StagedFile, Vec<u8>)>,
    _writer: native::ProfileWriter,
}

impl Stage {
    /// Exact owner confirmation immediately before one write. Retire the
    /// previous event lease in the admitted call, not when merely editing.
    pub(crate) fn commit(self, admit: impl FnMut() -> bool) -> Result<Saved, String> {
        self.commit_with(admit, &CurrentUser)
    }

    fn commit_with(self, admit: impl FnMut() -> bool, seal: &impl Seal) -> Result<Saved, String> {
        self.commit_after_check(admit, seal, PinnedLocalFile::verify_unchanged)
    }

    fn commit_after_check(mut self, mut admit: impl FnMut() -> bool, seal: &impl Seal,
        recheck: impl FnOnce(&PinnedLocalFile) -> Result<(), String>,
    ) -> Result<Saved, String> {
        self.before.verify_unchanged().map_err(|_| UNAVAILABLE)?;
        if !admit() { return Err("Developer Settings were not changed.".into()); }
        recheck(&self.before).map_err(|_| UNAVAILABLE)?;
        // Handle/ancestor revalidation can block independently of the owner
        // continuation. Authorize again after it, immediately before replacing.
        if !admit() { return Err("Developer Settings were not changed.".into()); }
        let expected = if let Some((file, bytes)) = self.file {
            if self.original.is_none() {
                file.commit_if_absent().map_err(|_| UNAVAILABLE)?;
            } else {
                // Windows replacement cannot retain the old data handle.
                // Keep ancestor pins and the cooperative writer lease held.
                self.before.release_replacement_leaf().map_err(|_| UNAVAILABLE)?;
                file.commit().map_err(|_| UNAVAILABLE)?;
            }
            Some(bytes)
        } else { self.original };
        let observed = Saved::load_with(&self.paths, seal)?;
        if observed.sealed != expected || observed.settings != self.next {
            return Err("Developer Settings could not be confirmed. Reopen PresSense before enabling events.".into());
        }
        Ok(observed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Codec;
    impl Seal for Codec {
        fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, String> { Ok(plain.iter().map(|b| !b).collect()) }
        fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, String> { self.protect(sealed) }
    }
    fn requested() -> Settings {
        Settings::parse(br#"{"schema":1,"enabled":true,"readers":{"cli":true,"mcp":false,"developer_stream":false},"webhooks":[{"event":"presence.away.confirmed","url":"https://example.net/private-fixture","allow_same_host":false}]}"#).unwrap()
    }

    #[test]
    fn developer_config_absence_revoke_round_trip_and_no_profile_writes() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("unused"), dir.path().into(), true);
        let codec = Codec;
        let defaults = Saved::load_with(&paths, &codec).unwrap();
        assert!(defaults.sealed.is_none());
        let first = defaults.stage_with(&paths, requested(), &codec).unwrap();
        assert!(first.commit_with(|| false, &codec).is_err());
        assert!(!paths.root.join(NAME).exists());
        let first = defaults.stage_with(&paths, requested(), &codec).unwrap();
        let saved = first.commit_with(|| true, &codec).unwrap();
        assert!(saved.settings == requested());
        let persisted = std::fs::read(paths.root.join(NAME)).unwrap();
        assert!(persisted.starts_with(MAGIC));
        assert!(!persisted.windows(15).any(|chunk| chunk == b"private-fixture"));
        assert!(!paths.profile.exists() && !paths.prefs.exists());
        let stage = saved.stage_with(&paths, Settings::default(), &codec).expect("stage replacement");
        let disabled = stage.commit_with(|| true, &codec).expect("commit replacement");
        assert!(disabled.settings == Settings::default());
        assert!(defaults.stage_with(&paths, requested(), &codec).is_err());
    }

    #[test]
    fn developer_config_admitted_quit_denies_staged_save_even_if_view_stays_focused() {
        use crate::{developer_live::LiveEvents, app::no_tray_close::{CloseFlow, Token}};
        use std::time::Instant;
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("unused"), dir.path().into(), true);
        let codec = Codec;
        let initial = Saved::load_with(&paths, &codec).unwrap();
        let events = LiveEvents::default();
        let save = events.begin_config_save().unwrap();
        let stage = initial.stage_with(&paths, requested(), &codec).unwrap();
        let mut close = CloseFlow::new(7);
        let token = Token { generation: 7, order: 9 };
        // Keep the pane/current window permission positive throughout. Run the
        // real Quick Quit admission transition while final identity is pending,
        // using the same synchronous owner generation invalidation as resident.
        let focused = || true;
        assert!(stage.commit_after_check(|| focused() && save.permits(), &codec, |pin| {
            assert!(close.request_explicit_quit(token, Instant::now(), || events.revoke()));
            pin.verify_unchanged()
        }).is_err());
        assert!(focused() && close.explicit_quit() == Some(token));
        assert!(!save.permits() && !paths.root.join(NAME).exists());
    }

    #[test]
    fn developer_config_denies_expiry_during_final_identity_recheck() {
        use std::cell::Cell;
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("unused"), dir.path().into(), true);
        let codec = Codec;
        let initial = Saved::load_with(&paths, &codec).unwrap();
        let stage = initial.stage_with(&paths, requested(), &codec).unwrap();
        let current = Cell::new(true);
        let admissions = Cell::new(0);
        assert!(stage.commit_after_check(|| {
            admissions.set(admissions.get() + 1);
            current.get()
        }, &codec, |pin| {
            let result = pin.verify_unchanged();
            current.set(false); // deterministic lost focus/cutoff during identity I/O
            result
        }).is_err());
        assert_eq!(admissions.get(), 2);
        assert!(!paths.root.join(NAME).exists());
    }

    #[test]
    fn developer_config_holds_existing_leaf_and_rechecks_missing_after_owner_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("unused"), dir.path().into(), true);
        let codec = Codec;
        let absent = Saved::load_with(&paths, &codec).unwrap();
        let file = paths.root.join(NAME);
        let stage = absent.stage_with(&paths, requested(), &codec).unwrap();
        assert!(stage.commit_with(|| {
            std::fs::write(&file, b"external file during admission").unwrap();
            true
        }, &codec).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"external file during admission");
        std::fs::remove_file(&file).unwrap();
        let current = absent.stage_with(&paths, requested(), &codec).unwrap()
            .commit_with(|| true, &codec).unwrap();
        let stage = current.stage_with(&paths, Settings::default(), &codec).unwrap();
        let r = stage.commit_with(|| {
            assert!(std::fs::rename(&file, paths.root.join("competitor")).is_err());
            assert!(std::fs::write(&file, b"competition").is_err());
            false
        }, &codec);
        assert!(r.is_err());
        assert!(Saved::load_with(&paths, &codec).unwrap().settings == requested());
    }

    #[test]
    fn developer_config_refuses_malformed_and_claimed_missing_file_at_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("unused"), dir.path().into(), true);
        let codec = Codec;
        let absent = Saved::load_with(&paths, &codec).unwrap();
        let stage = absent.stage_with(&paths, requested(), &codec).unwrap();
        std::fs::write(paths.root.join(NAME), b"Not a valid Developer Settings store").unwrap();
        assert!(stage.commit_with(|| panic!("stale setup must not authorize"), &codec).is_err());
        assert!(Saved::load_with(&paths, &codec).is_err());
        assert!(absent.stage_with(&paths, requested(), &codec).is_err());
    }
}

