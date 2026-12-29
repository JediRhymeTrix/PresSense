//! Private, read-only updater staging. Never extracts or activates.
use crate::{
    app_update_image::{Role, VerifierImage},
    app_update_policy::{Job, VerifiedSubject},
    app_update_supervisor::{supervise_spooled, Outcome, Parked, Retirement},
    pinned_settings_file::{LeafMode, PinnedLocalFile},
};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const INDEX_LIMIT: u64 = 8 * 1024;
const ARCHIVE_LIMIT: u64 = 128 * 1024 * 1024;
const BUFFER: usize = 32 * 1024;
const OPEN_REPARSE_POINT: u32 = 0x00200000;
const DELETE_ON_CLOSE: u32 = 0x04000000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactRole {
    Index,
    Windows,
    WindowsTransient,
    WindowsManagedV1,
}

impl ArtifactRole {
    fn wire(self) -> &'static str {
        match self {
            Self::Index => "index",
            Self::Windows => "windows-x64",
            Self::WindowsTransient => "windows-x64-transient",
            Self::WindowsManagedV1 => "windows-x64-managed-v1",
        }
    }

    fn name(self, tag: &str) -> String {
        match self {
            Self::Index => "update-index.json".into(),
            Self::WindowsManagedV1 => format!("PresSense-{tag}-windows-x64-managed.zip"),
            _ => format!("PresSense-{tag}-{}.zip", self.wire()),
        }
    }

    fn cap(self) -> u64 {
        match self {
            Self::Index => INDEX_LIMIT,
            _ => ARCHIVE_LIMIT,
        }
    }
}

#[must_use]
pub(crate) enum StageOutcome<P: Send + 'static> {
    Pending(PendingArtifact),
    Rejected,
    Quarantined(Retirement<P>),
}

pub(crate) struct ArtifactRequest {
    role: ArtifactRole,
    tag: String,
    name: String,
    commit: String,
    wire: Vec<u8>,
    size: u64,
    digest: [u8; 32],
    job: Job,
    until: Instant,
}

impl ArtifactRequest {
    pub(crate) fn new(
        role: ArtifactRole,
        tag: &str,
        expected_name: &str,
        commit: &str,
        size: u64,
        digest: [u8; 32],
        job: Job,
        until: Instant,
    ) -> Option<Self> {
        if role == ArtifactRole::WindowsManagedV1 { return None; }
        Self::with_role(role, tag, expected_name, commit, size, digest, job, until)
    }

    pub(crate) fn authorized_managed(approved: crate::app_update_policy::ManagedTransfer) -> Option<Self> {
        let (tag, name, commit, size, digest, job, until) = approved.into_parts();
        Self::with_role(ArtifactRole::WindowsManagedV1, &tag, &name, &commit, size, digest, job, until)
    }

    fn with_role(
        role: ArtifactRole, tag: &str, expected_name: &str, commit: &str, size: u64,
        digest: [u8; 32], job: Job, until: Instant,
    ) -> Option<Self> {
        use crate::app_update_policy::Operation::{Check, Download};
        let version = tag.strip_prefix('v')?.parse::<semver::Version>().ok()?;
        if tag.len() > 64 || tag != format!("v{version}") || !version.build.is_empty()
            || (!version.pre.is_empty()
                && !version.pre.split_once('.').is_some_and(|(kind, counter)| {
                    matches!(kind, "alpha" | "beta" | "rc") && counter.len() <= 9
                        && !counter.starts_with('0') && counter.bytes().all(|b| b.is_ascii_digit())
                }))
            || !matches!((role, job.operation), (ArtifactRole::Index, Check) | (ArtifactRole::Windows | ArtifactRole::WindowsTransient | ArtifactRole::WindowsManagedV1, Download))
            || !(1..=role.cap()).contains(&size) || !job.is_current() || !job.channel.allows(&version)
        {
            return None;
        }
        let name = role.name(tag);
        if name != expected_name || commit.len() != 40
            || !commit.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return None;
        }
        let left = until.checked_duration_since(Instant::now())?.min(Duration::from_secs(119));
        // The owner keeps its monotonic deadline. The child wall-clock value
        // is only an additional upper bound and is never reset on redirects.
        let expires = SystemTime::now().checked_add(left)?.duration_since(UNIX_EPOCH).ok()?;
        let ms = u64::try_from(expires.as_millis()).ok()?;
        let wire = serde_json::to_vec(&serde_json::json!({
            "protocol": 1, "tag": tag, "role": role.wire(), "name": name,
            "size": size, "sha256": hex::encode(digest), "deadline_unix_ms": ms
        })).ok()?;
        (wire.len() <= 1024).then_some(Self { role, tag: tag.to_owned(), name, commit: commit.into(), wire, size, digest, job, until })
    }

    // parked must come exclusively from enrolled artifact-role factory.
    pub(crate) fn download(
        self,
        scratch: &Path,
        park_artifact: impl FnOnce() -> Option<Parked<VerifierImage>>,
    ) -> StageOutcome<VerifierImage> {
        if !self.current() {
            return StageOutcome::Rejected;
        }
        let Ok(sink) = HeldFile::create(scratch) else { return StageOutcome::Rejected; };
        if !self.current() {
            return StageOutcome::Rejected;
        }
        let Some(child) = park_artifact() else { return StageOutcome::Rejected; };
        if !child.has_role(Role::Artifact) { return StageOutcome::Rejected; }
        let job = self.job.clone();
        let (size, digest, until) = (self.size, self.digest, self.until);
        let still_current = move || job.is_current() && Instant::now() < until;
        let spool_job = self.job.clone();
        match supervise_spooled(child, self.wire, self.until, still_current, move |pipe| {
            sink.seal(pipe, size, digest, || spool_job.is_current() && Instant::now() < until)
        }) {
            Outcome::Exited(held) if self.job.is_current() && Instant::now() < self.until =>
                StageOutcome::Pending(PendingArtifact {
                    held, role: self.role, tag: self.tag, name: self.name, commit: self.commit, size, digest, job: self.job, until,
                }),
            Outcome::Quarantined(retirement) => StageOutcome::Quarantined(retirement),
            _ => StageOutcome::Rejected,
        }
    }

    fn current(&self) -> bool { self.job.is_current() && Instant::now() < self.until }
}

struct HeldFile {
    // Keep the exclusive file until after it has been deleted; drop file first.
    file: File,
    _ancestors: PinnedLocalFile,
}

fn malformed() -> io::Error { io::ErrorKind::InvalidData.into() }

impl HeldFile {
    fn create(root: &Path) -> io::Result<Self> {
        let mut nonce = [0; 16];
        getrandom::getrandom(&mut nonce).map_err(|_| malformed())?;
        let name = format!("pressense-update-{}.part", hex::encode(nonce));
        let ancestors = PinnedLocalFile::open(root, OsStr::new(&name), LeafMode::ReadOnly)
            .map_err(|_| malformed())?;
        let file = OpenOptions::new()
            .read(true).write(true).create_new(true).share_mode(0)
            .custom_flags(OPEN_REPARSE_POINT | DELETE_ON_CLOSE)
            .open(ancestors.path())?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.file_attributes() & 0x400 != 0 {
            return Err(malformed());
        }
        Ok(Self { file, _ancestors: ancestors })
    }

    fn seal(
        mut self,
        mut pipe: impl Read,
        size: u64,
        digest: [u8; 32],
        current: impl Fn() -> bool,
    ) -> io::Result<Self> {
        let mut actual = Sha256::new();
        let mut remaining = size;
        let mut buffer = [0; BUFFER];
        while remaining != 0 {
            if !current() { return Err(malformed()); }
            let limit = remaining.min(BUFFER as u64) as usize;
            let n = pipe.read(&mut buffer[..limit])?;
            if n == 0 { return Err(malformed()); }
            self.file.write_all(&buffer[..n])?;
            actual.update(&buffer[..n]);
            remaining -= n as u64;
        }
        if !current() || pipe.read(&mut buffer[..1])? != 0 || !current()
            || <[u8; 32]>::from(actual.finalize()) != digest
        {
            return Err(malformed());
        }
        self.file.flush()?;
        self.file.seek(SeekFrom::Start(0))?;
        Ok(self)
    }

    fn recheck(&mut self, size: u64, digest: [u8; 32], current: impl Fn() -> bool) -> io::Result<()> {
        if self.file.metadata()?.len() != size { return Err(malformed()); }
        self.file.seek(SeekFrom::Start(0))?;
        let mut h = Sha256::new();
        let mut left = size;
        let mut buffer = [0; BUFFER];
        while left > 0 {
            if !current() { return Err(malformed()); }
            let count = left.min(BUFFER as u64) as usize;
            self.file.read_exact(&mut buffer[..count])?;
            h.update(&buffer[..count]);
            left -= count as u64;
        }
        if !current() || self.file.read(&mut buffer[..1])? != 0 || <[u8; 32]>::from(h.finalize()) != digest {
            return Err(malformed());
        }
        Ok(())
    }
}

struct LimitedCommand(Vec<u8>);

impl Write for LimitedCommand {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > (256 * 1024usize).saturating_sub(self.0.len()) { return Err(malformed()); }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

pub(crate) struct PendingArtifact {
    held: HeldFile,
    role: ArtifactRole,
    tag: String,
    name: String,
    commit: String,
    size: u64,
    digest: [u8; 32],
    job: Job,
    until: Instant,
}

impl PendingArtifact {
    pub(crate) fn matches_index_subject(&self, tag: &str, commit: &str) -> bool {
        self.role == ArtifactRole::Index && self.name == "update-index.json"
            && self.commit == commit && self.tag == tag
            && self.job.is_current() && Instant::now() < self.until
    }

    // Only the digest derived by the held spool is passed to the enrolled
    // verifier. Neither sidecar receives a filesystem path.
    pub(crate) fn verifier_command(
        &mut self,
        bundle: &serde_json::Value,
    ) -> Option<Vec<u8>> {
        self.recheck().ok()?;
        let mut command = LimitedCommand(Vec::new());
        #[derive(serde::Serialize)]
        struct Wire<'a> {
            protocol: u8,
            subject: &'a str,
            sha256: String,
            source_commit: &'a str,
            bundle: &'a serde_json::Value,
        }
        serde_json::to_writer(&mut command, &Wire {
            protocol: 1, subject: &self.name, sha256: hex::encode(self.digest),
            source_commit: &self.commit, bundle,
        }).ok()?;
        Some(command.0)
    }

    pub(crate) fn verify_with_enrolled_companion(self, bundle: &serde_json::Value,
        park: impl FnOnce() -> Option<Parked<VerifierImage>>,
        clock_unix: impl Fn() -> i64,
    ) -> VerifiedStageOutcome {
        let until = self.until;
        self.verify_with_guarded_companion(bundle, park, clock_unix, until, || true)
    }

    pub(crate) fn verify_with_guarded_companion(mut self, bundle: &serde_json::Value,
        park: impl FnOnce() -> Option<Parked<VerifierImage>>,
        clock_unix: impl Fn() -> i64, cutoff: Instant, guard: impl Fn() -> bool,
    ) -> VerifiedStageOutcome {
        use crate::app_update_supervisor::supervise_verifier;
        self.until = self.until.min(cutoff);
        let (job, until) = (self.job.clone(), self.until);
        let current = || job.is_current() && Instant::now() < until && guard()
            && job.is_current() && Instant::now() < until;
        if !current() { return VerifiedStageOutcome::Rejected; }
        let Some(input) = self.verifier_command(bundle) else { return VerifiedStageOutcome::Rejected; };
        if !current() { return VerifiedStageOutcome::Rejected; }
        let Some(child) = park() else { return VerifiedStageOutcome::Rejected; };
        match supervise_verifier(child, input, until, current) {
            Outcome::Exited(exit) if current() => {
                let proof = crate::app_update_policy::verified_companion_receipt(
                    exit, &self.name, self.digest, &self.commit, clock_unix());
                match proof.and_then(|proof| self.verify(&proof)) {
                    Some(stage) if current() => VerifiedStageOutcome::Verified(stage),
                    _ => VerifiedStageOutcome::Rejected,
                }
            }
            Outcome::Exited(_) | Outcome::Rejected => VerifiedStageOutcome::Rejected,
            Outcome::Quarantined(held) => VerifiedStageOutcome::Quarantined(held),
        }
    }

    pub(crate) fn verify(mut self, proof: &VerifiedSubject) -> Option<VerifiedArtifact> {
        self.recheck().ok()?;
        proof.matches_held(&self.name, self.digest, &self.commit).then_some(VerifiedArtifact(self))
    }

    fn recheck(&mut self) -> io::Result<()> {
        let (job, until) = (&self.job, self.until);
        self.held.recheck(self.size, self.digest, || job.is_current() && Instant::now() < until)
    }
}

#[must_use]
pub(crate) enum VerifiedStageOutcome {
    Verified(VerifiedArtifact),
    Rejected,
    Quarantined(crate::app_update_supervisor::Retirement<VerifierImage>),
}

pub(crate) struct VerifiedArtifact(PendingArtifact);

impl VerifiedArtifact {
    pub(crate) fn read_index(mut self) -> Option<Vec<u8>> {
        let staged = &mut self.0;
        if staged.role != ArtifactRole::Index { return None; }
        staged.recheck().ok()?;
        let mut bytes = vec![0; usize::try_from(staged.size).ok()?];
        staged.held.file.seek(SeekFrom::Start(0)).ok()?;
        staged.held.file.read_exact(&mut bytes).ok()?;
        (staged.job.is_current() && Instant::now() < staged.until
            && <[u8; 32]>::from(Sha256::digest(&bytes)) == staged.digest).then_some(bytes)
    }

    // This verifies a strictly defined managed application-only ZIP. Portable
    // bundles (firmware/guides/setup/etc.) are deliberately not update images.
    // No pathname is opened even after the full manifest validates.
    pub(crate) fn validate_windows(mut self) -> Option<ValidatedWindows> {
        let staged = &mut self.0;
        if staged.role != ArtifactRole::WindowsManagedV1 { return None; }
        staged.recheck().ok()?;
        let (job, until) = (&staged.job, staged.until);
        let current = || job.is_current() && Instant::now() < until;
        let manifest = zip::validate(&mut staged.held.file, staged.size, current).ok()?;
        (current() && manifest.iter().all(zip::Entry::managed_v1)).then_some(ValidatedWindows { staged: self, manifest })
    }
}

pub(crate) struct ValidatedWindows {
    staged: VerifiedArtifact,
    manifest: Vec<zip::Entry>,
}

impl ValidatedWindows {
    pub(crate) fn matches_verified_release(&self, name: &str, source: &str, size: u64, sha: &str) -> bool {
        let staged = &self.staged.0;
        staged.role == ArtifactRole::WindowsManagedV1 && staged.name == name && staged.commit == source
            && staged.size == size && hex::encode(staged.digest) == sha
            && staged.job.is_current() && Instant::now() < staged.until
    }

    pub(crate) fn matches_managed_owner(&self, exact: &Job, name: &str, source: &str, size: u64, sha: &str) -> bool {
        self.staged.0.job.same_admission(exact) && self.matches_verified_release(name, source, size, sha)
    }

    pub(crate) fn inspect(&mut self) -> Option<Vec<(&'static str, u64)>> {
        self.staged.0.recheck().ok()?;
        Some(self.manifest.iter().map(|entry| (entry.name, entry.expanded)).collect())
    }
}

// A provisional local slot, never an activated or runnable path selected by
// this adapter. Owners must still supply trusted enrollment, explicit one-use
// review, persistent activation journal and exact positive Ready separately.
pub(crate) struct ProvisionalManagedSlot {
    pins: Vec<PinnedLocalFile>, // Release no-write/no-delete images before removing private scratch.
    directory: tempfile::TempDir,
    inventory: Vec<(&'static str, [u8;32])>,
    owner: Job,
    until: Instant,
}

impl ProvisionalManagedSlot {
    pub(crate) fn evidence(&self) -> Option<(&Path, &[(&'static str, [u8;32])])> {
        (self.owner.is_current() && Instant::now() < self.until
            && self.pins.iter().all(|pin| pin.verify_unchanged().is_ok())
            && self.owner.is_current() && Instant::now() < self.until)
            .then_some((self.directory.path(), &self.inventory))
    }
}

// Retained after handoff even if the owner's terminal receipt is lost.
// It is not an active slot: the protected launcher must still authenticate
// and journal this exact identity before any startup. Recovery, not Drop,
// owns removal once the handoff permits durable use.
#[must_use]
pub(crate) struct RetainedManagedSlot {
    pins: Vec<PinnedLocalFile>,
    path: std::path::PathBuf,
    inventory: Vec<(&'static str, [u8;32])>,
}

impl RetainedManagedSlot {
    pub(crate) fn held_evidence(&self) -> Option<(&Path, &[(&'static str, [u8;32])])> {
        self.pins.iter().all(|pin| pin.verify_unchanged().is_ok())
            .then_some((&self.path, &self.inventory))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Delivery { NotSent, Rejected, Uncertain, Accepted }

struct TransferSlot(Option<ProvisionalManagedSlot>, bool);

impl Drop for TransferSlot {
    fn drop(&mut self) {
        if self.1 {
            if let Some(slot) = self.0.take() { let _ = slot.directory.keep(); }
        }
    }
}

impl ProvisionalManagedSlot {
    // The authenticated transport owns a bounded recovery reservation
    // before the first possible send. Never retain on definite denial.
    pub(crate) fn transfer_once(self, current: impl FnOnce() -> bool,
        send: impl FnOnce(&Path, &[(&'static str, [u8;32])], [std::os::windows::io::RawHandle; 5]) -> Delivery) -> Delivery {
        let mut owner = TransferSlot(Some(self), false);
        if owner.0.as_ref().and_then(Self::evidence).is_none() || !current() {
            return Delivery::NotSent;
        }
        let slot = owner.0.as_ref().expect("owned provisional slot");
        let member = |name| slot.inventory.iter().zip(&slot.pins)
            .find_map(|((actual, _), pin)| (*actual == name).then_some(pin));
        let Some(launcher) = member("pressense-launcher.exe") else { return Delivery::NotSent; };
        let (Some(directory), Some(launcher), Some(desktop), Some(cli), Some(helper)) = (
            launcher.update_directory_handle(), launcher.update_image_handle(),
            member("pressense-desktop.exe").and_then(PinnedLocalFile::update_image_handle),
            member("pressensectl.exe").and_then(PinnedLocalFile::update_image_handle),
            member("pressense.exe").and_then(PinnedLocalFile::update_image_handle),
        ) else { return Delivery::NotSent; };
        // Native borrowed handles have fixed roles, not ZIP encounter order.
        let borrowed = [directory, launcher, desktop, cli, helper];
        // Preserve on unwind once the authorized transport might have sent.
        owner.1 = true;
        let outcome = send(slot.directory.path(), &slot.inventory, borrowed);
        owner.1 = matches!(outcome, Delivery::Uncertain | Delivery::Accepted);
        outcome
    }

    // This intentionally makes no launch or enrollment claim. Caller must
    // take recovery ownership before allowing retention. The opaque value
    // carries the original file/ancestor pins through native adoption.
    pub(crate) fn retain_for_recovery(self, accept: impl FnOnce(&Path) -> bool)
        -> io::Result<RetainedManagedSlot> {
        let allowed = || self.owner.is_current() && Instant::now() < self.until;
        if self.evidence().is_none() || !accept(self.directory.path())
            || self.pins.iter().any(|pin| pin.verify_unchanged().is_err()) || !allowed() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(RetainedManagedSlot { pins: self.pins, path: self.directory.keep(), inventory: self.inventory })
    }
}

impl ValidatedWindows {
    // Call only after the resident's explicit local review under an enrolled
    // root. No discovered/downloaded path is ever an extraction destination.
    pub(crate) fn materialize_provisional(&mut self, parent: &Path, allowed: impl Fn() -> bool)
        -> io::Result<ProvisionalManagedSlot> {
        let staged = &mut self.staged.0;
        staged.recheck()?;
        let fixed = PinnedLocalFile::open(parent, OsStr::new(".managed-slot-parent"), LeafMode::ReadOnly)
            .map_err(|_| malformed())?;
        let (job, until) = (&staged.job, staged.until);
        let current = || job.is_current() && Instant::now() < until
            && allowed() && job.is_current() && Instant::now() < until;
        if !current() || !fixed.enrolled_parent_on_fixed_ntfs() || !current() { return Err(malformed()); }
        let directory = tempfile::Builder::new().prefix(".presense-update-pending-").tempdir_in(fixed.root())?;
        let mut pins = Vec::with_capacity(4);
        let mut inventory = Vec::with_capacity(4);
        for entry in &self.manifest {
            if !current() { return Err(malformed()); }
            let mut pin = PinnedLocalFile::open(directory.path(), OsStr::new(entry.name), LeafMode::ReadOnly)
                .map_err(|_| malformed())?;
            if !pin.enrolled_parent_on_fixed_ntfs() || !current() { return Err(malformed()); }
            let mut file = OpenOptions::new().read(true).write(true).create_new(true).share_mode(1)
                .custom_flags(OPEN_REPARSE_POINT).open(pin.path())?;
            let initial = PinnedLocalFile::exact_handle_identity(&file).map_err(|_| malformed())?;
            let digest = zip::copy_managed_entry(&mut staged.held.file, entry, &mut file, &current)?;
            zip::verify_managed_pe(&mut file, entry.expanded)?;
            file.sync_all()?;
            if !current() { return Err(malformed()); }
            // Metadata-only keepalive prevents file-ID reuse on the writer
            // to no-delete/no-write reader transition. It can never do I/O.
            let keep = OpenOptions::new().access_mode(0x80).share_mode(1 | 2 | 4)
                .custom_flags(OPEN_REPARSE_POINT).open(pin.path())?;
            if PinnedLocalFile::exact_handle_identity(&keep).map_err(|_| malformed())? != initial {
                return Err(malformed());
            }
            drop(file);
            pin.pin_leaf().map_err(|_| malformed())?;
            if pin.file_id() != Some(initial) || pin.managed_staged_bytes(entry.expanded, &current) != Some(digest) {
                return Err(malformed());
            }
            pin.verify_unchanged().map_err(|_| malformed())?;
            drop(keep);
            inventory.push((entry.name, digest));
            pins.push(pin);
        }
        if inventory.len() != 4 || !current() { return Err(malformed()); }
        Ok(ProvisionalManagedSlot { pins, directory, inventory, owner: job.clone(), until })
    }
}

mod zip;

#[cfg(test)]
pub(crate) fn enrollment_test_archive() -> (Vec<u8>, [u8; 128]) { zip::staged_pe_fixture() }

#[cfg(test)]
pub(crate) fn enrollment_test_held(root: &Path, archive: &[u8], name: &str, commit: &str, job: Job)
    -> Option<ValidatedWindows> {
    let size = archive.len() as u64;
    let digest = Sha256::digest(archive).into();
    let held = HeldFile::create(root).ok()?.seal(archive, size, digest, || true).ok()?;
    let proof = crate::app_update_policy::subject_for_held_stage_test(name, digest, commit);
    PendingArtifact { held, role: ArtifactRole::WindowsManagedV1, tag: String::new(), name: name.into(), commit: commit.into(),
        size, digest, job, until: Instant::now() + Duration::from_secs(3) }
        .verify(&proof)?.validate_windows()
}



#[test]
fn app_update_managed_provisional_ntfs_slot_is_pinned_and_revocable() {
    managed_slot_fixture(false, None);
}

#[test]
fn app_update_managed_retained_ntfs_slot_is_not_deleted_on_owner_drop() {
    managed_slot_fixture(true, None);
}

#[test]
fn app_update_managed_desktop_request_tracks_exact_focus_and_receipt() {
    managed_slot_fixture(false, Some(Delivery::Accepted));
    managed_slot_fixture(false, Some(Delivery::Uncertain));
    managed_slot_fixture(false, Some(Delivery::Rejected));
    managed_slot_fixture(false, Some(Delivery::NotSent));
}

#[cfg(test)]
fn managed_slot_fixture(retain: bool, launcher_request: Option<Delivery>) {
    use crate::app_update_policy::{approved_managed_test_offer, Channel, Settings, Target};
    let root = tempfile::tempdir().unwrap();
    let root_path = root.path().canonicalize().unwrap();
    let (archive, image) = zip::staged_pe_fixture();
    let size = archive.len() as u64;
    let digest = Sha256::digest(&archive).into();
    let subject = "PresSense-v0.2.0-alpha.18-windows-x64-managed.zip";
    let commit = "7".repeat(40);
    let (mut owner, job) = approved_managed_test_offer(&archive, &commit);
    let until = Instant::now() + Duration::from_secs(3);
    let pending = PendingArtifact {
        held: HeldFile::create(&root_path).unwrap().seal(&archive[..], size, digest, || true).unwrap(),
        role: ArtifactRole::WindowsManagedV1, tag: String::new(), name: subject.into(), commit: commit.clone(),
        size, digest, job: job.clone(), until,
    };
    let proof = crate::app_update_policy::subject_for_held_stage_test(subject, digest, &commit);
    let mut verified = pending.verify(&proof).unwrap().validate_windows().unwrap();
    let initial_count = std::fs::read_dir(&root_path).unwrap().count();
    assert!(verified.materialize_provisional(&root_path, || false).is_err());
    assert_eq!(std::fs::read_dir(&root_path).unwrap().count(), initial_count);
    assert!(owner.finish_managed_transfer(&job, verified, 3));
    assert!(owner.consume_managed_review(&job, 4, std::sync::Arc::new(|| true), |_| false).is_none());
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    let focused = Arc::new(AtomicBool::new(true));
    let current_review = {
        let focused = focused.clone();
        Arc::new(move || focused.load(Ordering::Acquire))
    };
    let mut review = owner.consume_managed_review(&job, 4, current_review, |offer|
        offer.target == Target::WindowsX64ManagedV1 && offer.asset == subject).unwrap();
    assert!(owner.consume_managed_review(&job, 4, std::sync::Arc::new(|| true), |_| true).is_none());
    let consent = review.offer_native_review(|| 5, [9;32]).unwrap();
    assert_eq!(consent.nonce, [9;32]);
    assert_eq!(consent.scope.release_id, 77);
    assert_eq!(consent.scope.source_commit, commit);
    assert_eq!(consent.scope.release.asset, subject);
    assert_eq!(consent.scope.release.sha256, hex::encode(digest));
    assert!(review.offer_native_review(|| 5, [8;32]).is_none());
    focused.store(false, Ordering::Release);
    assert!(!review.native_review_current(|| 5));
    focused.store(true, Ordering::Release);
    if let Some(expected) = launcher_request {
        let request = review.prepare_launcher_request(&root_path, || 5).unwrap();
        focused.store(expected != Delivery::NotSent, Ordering::Release);
        assert_eq!(request.submit_once(|| 6, |scope, path, inventory, handles| {
            assert!(handles.iter().all(|handle| !handle.is_null()));
            assert_ne!(expected, Delivery::NotSent, "blurred review may not send the prepared install request");
            assert_eq!(scope.channel, Channel::Alpha);
            assert_eq!(scope.repository_id, 1480203745);
            assert_eq!(scope.release_id, 77);
            assert_ne!(scope.install, [0; 32]);
            assert_eq!(scope.source_commit, commit);
            assert_eq!(scope.release.asset, subject);
            assert_eq!(scope.release.size, size);
            assert_eq!(scope.release.sha256, hex::encode(digest));
            assert_eq!(inventory.len(), 4);
            assert!(inventory.iter().all(|(name, _)| std::fs::read(path.join(name)).as_deref().ok() == Some(image.as_slice())));
            expected
        }), expected);
        let slots = std::fs::read_dir(&root_path).unwrap().filter_map(Result::ok)
            .filter(|item| item.file_name().to_string_lossy().starts_with(".presense-update-pending-")).count();
        assert_eq!(slots, usize::from(matches!(expected, Delivery::Accepted | Delivery::Uncertain)));
        return;
    }
    let ready = review.materialize_once(&root_path, || 5, || true).unwrap();
    assert!(review.materialize_once(&root_path, || 5, || true).is_err());
    let (slot, inventory) = ready.evidence().unwrap();
    assert_eq!(inventory.len(), 4);
    for (name, digest) in inventory {
        let path = slot.join(name);
        assert_eq!(std::fs::read(&path).unwrap(), image);
        assert_eq!(*digest, <[u8;32]>::from(Sha256::digest(image)));
        assert!(std::fs::write(path, b"blocked").is_err());
    }
    if retain {
        let slot = slot.to_owned();
        let retained = ready.retain_for_recovery(|path| path == slot).unwrap();
        assert_eq!(retained.held_evidence().unwrap().0, slot);
        owner.change_settings(Settings { channel: Channel::Stable, check_on_launch: false });
        drop(retained);
        // The exact images survive loss of the copier and its dirty owner.
        // The outer scratch root, not the slot, cleans up this test.
        assert_eq!(std::fs::read_dir(&slot).unwrap().count(), 4);
        assert_eq!(std::fs::read_dir(&root_path).unwrap().count(), initial_count + 1);
        return;
    }
    owner.change_settings(Settings { channel: Channel::Stable, check_on_launch: false });
    assert!(ready.evidence().is_none());
    assert!(owner.check_now().is_none());
    assert!(ready.retain_for_recovery(|_| panic!("revoked owner reached recovery handoff")).is_err());
    assert_eq!(std::fs::read_dir(&root_path).unwrap().count(), initial_count);
}

#[cfg(test)]
#[test]
fn artifact_stage_held_path_is_exclusive_and_never_reopened() {
    let root = tempfile::tempdir().unwrap();
    let sink = HeldFile::create(root.path()).unwrap();
    let path = sink._ancestors.path().to_owned();
    assert!(std::fs::File::open(&path).is_err());
    assert!(std::fs::rename(&path, root.path().join("swap.part")).is_err());
    let input = b"fixture";
    let digest = Sha256::digest(input).into();
    let mut held = sink.seal(&input[..], 7, digest, || true).unwrap();
    assert!(std::fs::write(&path, b"changed").is_err());
    assert!(held.recheck(7, digest, || true).is_ok());
    assert!(held.recheck(7, digest, || false).is_err());
    drop(held);
    assert!(!path.exists());
    for (bad, expected, hash, running) in [
        (&input[..6], 7, digest, true),
        (&b"fixture!"[..], 7, digest, true),
        (&input[..], 7, [1; 32], true),
        (&input[..], 7, digest, false),
    ] {
        assert!(HeldFile::create(root.path()).unwrap().seal(bad, expected, hash, || running).is_err());
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }
}

#[cfg(test)]
pub(super) fn artifact_stage_native_fixture(
    root: &Path,
    park: impl Fn(Role) -> Parked<VerifierImage>,
) {
    use crate::app_update_policy::{Channel, Owner, Settings, Target};
    let mut owner = Owner::new(Settings { channel: Channel::Alpha, check_on_launch: false },
        Target::WindowsX64, "0.2.0-alpha.17".parse().unwrap(), [1; 32], 1480203745);
    let input = b"fixture";
    let digest: [u8; 32] = Sha256::digest(input).into();
    let commit = "7".repeat(40);
    let job = owner.check_now().unwrap();
    let result = ArtifactRequest::new(ArtifactRole::Index, "v0.2.0-alpha.18",
        "update-index.json", &commit, 7, digest, job,
        Instant::now() + Duration::from_secs(3)).unwrap().download(root, || Some(park(Role::Artifact)));
    let StageOutcome::Pending(mut pending) = result else { panic!("native artifact stdout was not sealed"); };
    let wire = pending.verifier_command(&serde_json::json!({"fixture": true})).unwrap();
    let wire: serde_json::Value = serde_json::from_slice(&wire).unwrap();
    assert_eq!(wire["subject"], "update-index.json");
    assert_eq!(wire["source_commit"], commit);
    assert_eq!(wire["sha256"], hex::encode(digest));
    let wrong = crate::app_update_policy::subject_for_held_stage_test("update-index.json", digest, &"8".repeat(40));
    assert!(!wrong.matches_held("update-index.json", digest, &commit));
    let proof = crate::app_update_policy::subject_for_held_stage_test("update-index.json", digest, &commit);
    assert_eq!(pending.verify(&proof).unwrap().read_index().unwrap(), input);
    for (kind, role, accepted) in [
        ("fixture_positive", Role::Verify, true),
        ("fixture_wrong", Role::Verify, false),
        ("fixture_positive", Role::Artifact, false),
    ] {
        let job = owner.check_now().unwrap();
        let result = ArtifactRequest::new(ArtifactRole::Index, "v0.2.0-alpha.18",
            "update-index.json", &commit, 7, digest, job,
            Instant::now() + Duration::from_secs(5)).unwrap().download(root, || Some(park(Role::Artifact)));
        let StageOutcome::Pending(pending) = result else { panic!("inert paired fixture download"); };
        match pending.verify_with_enrolled_companion(&serde_json::json!({ (kind): true }),
            || Some(park(role)), || 1001) {
            VerifiedStageOutcome::Verified(value) if accepted => assert_eq!(value.read_index().unwrap(), input),
            VerifiedStageOutcome::Rejected if !accepted => (),
            _ => panic!("unexpected supervised verifier disposition"),
        }
        // The wrong-role factory may leave an unresumed owned process in the
        // rescue slot; an explicit reap is required before opening another.
        let until = Instant::now() + Duration::from_secs(2);
        while !crate::app_update_supervisor::rescued_lane_available() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let job = owner.check_now().unwrap();
    let other = ArtifactRequest::new(ArtifactRole::Index, "v0.2.0-alpha.18",
        "update-index.json", &commit, 7, digest, job,
        Instant::now() + Duration::from_secs(3)).unwrap().download(root, || Some(park(Role::Artifact)));
    let StageOutcome::Pending(mut pending) = other else { panic!("native artifact stdout was not sealed twice"); };
    owner.change_settings(Settings { channel: Channel::Stable, check_on_launch: false });
    assert!(pending.verifier_command(&serde_json::json!({})).is_none());
    assert!(pending.verify(&proof).is_none());
    for (tag, role) in [
        ("v0.2.0-alpha.19", Role::Artifact), // correct bytes but nonzero exit
        ("v0.2.0-alpha.20", Role::Artifact), // trailing output with zero exit
        ("v0.2.0-alpha.18", Role::Verify),   // otherwise exact but not the artifact lane
    ] {
        owner.change_settings(Settings { channel: Channel::Alpha, check_on_launch: false });
        let job = owner.check_now().unwrap();
        let rejected = ArtifactRequest::new(ArtifactRole::Index, tag, "update-index.json",
            &commit, 7, digest, job, Instant::now() + Duration::from_secs(3)).unwrap()
            .download(root, || Some(park(role)));
        assert!(matches!(rejected, StageOutcome::Rejected));
        // Wrong-role parked factories are handed back to job retirement; wait
        // for the test lane to become available before checking for leftovers.
        let deadline = Instant::now() + Duration::from_secs(3);
        while !crate::app_update_supervisor::rescued_lane_available() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    assert!(!std::fs::read_dir(root).unwrap().any(|f| f.unwrap().path().extension().is_some_and(|e| e == "part")));
}

#[cfg(test)]
#[test]
#[ignore = "requires a newly created disposable Windows junction provided by the fixture runner"]
fn artifact_stage_reparse_root_refuses_scratch_creation() {
    let path = std::path::PathBuf::from(std::env::var_os("PRESSENSE_ARTIFACT_REPARSE_ROOT").unwrap());
    assert_ne!(std::fs::symlink_metadata(&path).unwrap().file_attributes() & 0x400, 0);
    assert!(HeldFile::create(&path).is_err());
    assert_eq!(std::fs::read_dir(path).unwrap().count(), 0);
}
#[cfg(test)]
#[test]
fn app_update_attested_index_entry_fails_without_exact_role_scope() {
    use crate::app_update_launcher_adapter::ManagedCheckScope;
    use crate::app_update_policy::{Channel, Owner, Settings, Target,
        enrolled_check::{attest_build_index, BuildIndexOutcome}};
    let root = tempfile::tempdir().unwrap();
    let mut owner = Owner::new(Settings { channel: Channel::Beta, check_on_launch: false },
        Target::WindowsX64ManagedV1, "0.2.0-alpha.18".parse().unwrap(), [1;32], 1480203745);
    let commit = "7".repeat(40);
    let tag = "v0.2.0-beta.1";
    let bytes = serde_json::to_vec(&serde_json::json!({"schema": 1,
        "repository":"JediRhymeTrix/PresSense", "tag":tag, "channel":"beta",
        "source_commit":commit, "artifacts":[{
            "version":"0.2.0-beta.1", "target":"windows-x64-managed-v1",
            "asset":"PresSense-v0.2.0-beta.1-windows-x64-managed.zip", "size":512,
            "sha256":"a".repeat(64)
        }]
    })).unwrap();
    let digest: [u8;32] = Sha256::digest(&bytes).into();
    let until = Instant::now() + Duration::from_secs(5);
    let mut stage = || PendingArtifact {
        held: HeldFile::create(root.path()).unwrap().seal(&bytes[..], bytes.len() as u64,
            digest, || true).unwrap(),
        role: ArtifactRole::Index, tag: tag.into(), name:"update-index.json".into(), commit:commit.clone(),
        size: bytes.len() as u64, digest, job: owner.check_now().unwrap(), until,
    };
    let scope = ManagedCheckScope::fixture(std::sync::Arc::new(|| true), until);
    let raw_bundle = serde_json::json!({"cannot_mint_authority": true});
    for (requested, source) in [("v0.2.0-beta.2", commit.clone()), (tag, "8".repeat(40))] {
        assert!(matches!(attest_build_index(stage(), requested, &source, &raw_bundle, &scope,
            || panic!("mismatched stage must not launch"), || 1001), BuildIndexOutcome::Rejected));
    }
    let attempted = std::cell::Cell::new(false);
    assert!(matches!(attest_build_index(stage(), tag, &commit, &raw_bundle, &scope,
        || { attempted.set(true); None }, || 1001), BuildIndexOutcome::Rejected));
    assert!(attempted.get());
}
