//! Scoped high-water CAS for an independently enrolled fixed-local root.
//! No signer, installer or user-profile authority is conferred here.
use crate::{native::{self, Paths}, pinned_settings_file::{LeafMode, PinnedLocalFile}};
use std::ffi::OsStr;
const LEAF: &str = ".presense-distribution.head";
const MAGIC: &[u8; 8] = b"PSDSTV01";
const SIZE: usize = 112;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Head {
    pub(crate) installation: [u8; 32],
    pub(crate) issuer_epoch: [u8; 32],
    pub(crate) sequence: u64,
    pub(crate) signed_grant: [u8; 32],
}

impl Head {
    fn sensible(self) -> bool {
        self.sequence != 0 && self.installation != [0; 32]
            && self.issuer_epoch != [0; 32] && self.signed_grant != [0; 32]
    }
    fn encode(self) -> [u8; SIZE] {
        let mut bytes = [0; SIZE];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8..40].copy_from_slice(&self.installation);
        bytes[40..72].copy_from_slice(&self.issuer_epoch);
        bytes[72..80].copy_from_slice(&self.sequence.to_le_bytes());
        bytes[80..].copy_from_slice(&self.signed_grant);
        bytes
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != SIZE || &bytes[..8] != MAGIC { return None; }
        let head = Self { installation: bytes[8..40].try_into().ok()?,
            issuer_epoch: bytes[40..72].try_into().ok()?,
            sequence: u64::from_le_bytes(bytes[72..80].try_into().ok()?),
            signed_grant: bytes[80..].try_into().ok()? };
        head.sensible().then_some(head)
    }
    fn same_epoch(self, other: Self) -> bool {
        self.installation == other.installation && self.issuer_epoch == other.issuer_epoch
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Settlement { Advanced([u64; 2]), ReplayedExact, Denied, Uncertain }

// Storage acknowledgement only, never an install permit. The policy owner
// still needs the genuine verified signed bytes, immutable release evidence,
// audience/profile match, and the same local approval. This is not Clone.
#[must_use]
pub(crate) struct FreshAdvance {
    paths: Paths,
    file_id: [u64; 2],
    head: Head,
    original_cutoff: u64,
}

impl FreshAdvance {
    // Acknowledgement is bound to the same whole signed-grant digest, issuer
    // epoch and enrolled installation. It cannot be replayed or renewed.
    pub(crate) fn consume(self, expected: Head, original_cutoff: u64,
        owner_is_current: impl Fn() -> bool) -> bool {
        let now = crate::app_update_launcher_adapter::tick;
        if self.head != expected || self.original_cutoff != original_cutoff || now() >= original_cutoff {
            return false;
        }
        let Ok(mut pin) = PinnedLocalFile::open(&self.paths.root, OsStr::new(LEAF), LeafMode::ReadOnly)
            else { return false; };
        if !pin.enrolled_parent_on_fixed_ntfs() { return false; }
        let Ok(_writer) = native::profile_writer_existing_plain(&self.paths) else { return false; };
        let exact = Some((expected, self.file_id));
        pin.pin_leaf().is_ok() && read(&pin) == exact && now() < original_cutoff
            && owner_is_current() && now() < original_cutoff && read(&pin) == exact
            && now() < original_cutoff
    }
}

fn fresh_advance(paths: &Paths, settlement: Settlement, head: Head, original_cutoff: u64) -> Option<FreshAdvance> {
    match settlement {
        Settlement::Advanced(file_id) => Some(FreshAdvance { paths: paths.clone(), file_id, head, original_cutoff }),
        Settlement::ReplayedExact | Settlement::Uncertain | Settlement::Denied => None,
    }
}

fn read(pin: &PinnedLocalFile) -> Option<(Head, [u64; 2])> {
    let id = pin.file_id()?;
    let head = Head::decode(&pin.managed_exact_record::<SIZE>()?)?;
    pin.verify_unchanged().ok()?;
    Some((head, id))
}

// Only authenticated launcher policy may call this over its approved
// protected ledger directory, separate from mutable/rollback profile files.
// Missing/corrupt state never initializes a ledger during update.
pub(crate) fn commit_fresh(paths: &Paths, next: Head, original_cutoff: u64,
    owner_is_current: impl Fn() -> bool) -> Option<FreshAdvance> {
    let committed = commit_checked(paths, next, original_cutoff, crate::app_update_launcher_adapter::tick,
        owner_is_current, || {}, || {});
    fresh_advance(paths, committed, next, original_cutoff)
}

fn commit_checked(paths: &Paths, next: Head, original_cutoff: u64, now: impl Fn() -> u64,
    owner_is_current: impl Fn() -> bool, after_final_identity: impl FnOnce(),
    after_replace: impl FnOnce()) -> Settlement {
    use Settlement::*;
    let allowed = || now() < original_cutoff && owner_is_current() && now() < original_cutoff;
    if !next.sensible() || !allowed() { return Denied; }
    let Ok(mut pin) = PinnedLocalFile::open(&paths.root, OsStr::new(LEAF), LeafMode::ReplaceExclusive)
        else { return Denied; };
    if !pin.enrolled_parent_on_fixed_ntfs() { return Denied; }
    let Ok(_writer) = native::profile_writer_existing_plain(paths) else { return Denied; };
    if pin.pin_leaf().is_err() { return Denied; }
    let Some((old, old_id)) = read(&pin) else { return Denied; };
    if !old.same_epoch(next) || next.sequence < old.sequence || !allowed() { return Denied; }
    if old.sequence == next.sequence {
        return if old == next && read(&pin) == Some((old, old_id)) && allowed() { ReplayedExact } else { Denied };
    }
    let Ok(staged) = native::stage_file(pin.path(), &next.encode()) else { return Denied; };
    if read(&pin) != Some((old, old_id)) || pin.verify_unchanged().is_err() { return Denied; }
    after_final_identity();
    if !allowed() || pin.release_replacement_leaf().is_err() || !allowed() { return Denied; }
    // The protected enrolled writer stays held across replace/readback.
    if staged.commit().is_err() { return Uncertain; }
    after_replace();
    if !allowed() { return Uncertain; }
    let Ok(mut saved) = PinnedLocalFile::open(&paths.root, OsStr::new(LEAF), LeafMode::ReadOnly)
        else { return Uncertain; };
    if saved.pin_leaf().is_err() { return Uncertain; }
    let Some((head, file_id)) = read(&saved) else { return Uncertain; };
    if head != next || !allowed() { return Uncertain; }
    Advanced(file_id)
}

#[test]
fn app_update_managed_distribution_ledger_holds_exact_epoch_and_rejects_queued_revocation() {
    use std::{cell::Cell, fs};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let paths = Paths::new(root.join("unused"), root.clone(), true);
    let head = Head { installation: [1;32], issuer_epoch: [2;32], sequence: 5, signed_grant: [3;32] };
    let advance = Head { sequence: 6, signed_grant: [4;32], ..head };
    let leaf = root.join(LEAF);
    let cutoff = crate::app_update_launcher_adapter::tick() + 10_000;
    let commit = |paths: &Paths, next: Head, cutoff, current: fn() -> bool|
        commit_checked(paths, next, cutoff, crate::app_update_launcher_adapter::tick, current, || {}, || {});
    fs::write(root.join(".profile-writer.lock"), []).unwrap();
    assert_eq!(commit(&paths, advance, cutoff, || true), Settlement::Denied);
    assert!(!leaf.exists());
    fs::write(&leaf, head.encode()).unwrap(); // separately provisioned fixture only
    assert_eq!(commit(&paths, head, cutoff, || true), Settlement::ReplayedExact);
    assert_eq!(commit(&paths, Head { signed_grant:[9;32], ..head }, cutoff, || true), Settlement::Denied);
    assert_eq!(commit(&paths, Head { issuer_epoch:[9;32], ..advance }, cutoff, || true), Settlement::Denied);
    let permitted = Cell::new(true);
    assert_eq!(commit_checked(&paths, advance, 10, || 5, || permitted.get(), || permitted.set(false), || {}), Settlement::Denied);
    assert_eq!(fs::read(&leaf).unwrap(), head.encode());
    assert!(matches!(commit(&paths, advance, cutoff, || true), Settlement::Advanced(_)));
    assert_eq!(commit(&paths, head, cutoff, || true), Settlement::Denied);
    assert_eq!(fs::read(&leaf).unwrap(), advance.encode());
    let now = Cell::new(5);
    let next = Head { sequence: 7, signed_grant: [5;32], ..head };
    // The callback can be slow or return a stale positive. Neither extends
    // the unchanged native cutoff or touches the existing head.
    assert_eq!(commit_checked(&paths, next, 10, || now.get(),
        || { now.set(10); true }, || {}, || {}), Settlement::Denied);
    assert_eq!(fs::read(&leaf).unwrap(), advance.encode());
    now.set(5);
    assert_eq!(commit_checked(&paths, next, 10, || now.get(),
        || true, || {}, || now.set(10)), Settlement::Uncertain);
    assert_eq!(fs::read(&leaf).unwrap(), next.encode());
    // Restart can reconcile exact same grant, never reset to the old head.
    assert_eq!(commit(&paths, next, cutoff, || true), Settlement::ReplayedExact);
    assert_eq!(commit(&paths, advance, cutoff, || true), Settlement::Denied);
}


#[test]
fn app_update_distribution_fresh_advance_is_not_replay_or_recovery() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let paths = Paths::new(root.join("unused"), root.clone(), true);
    let head = Head { installation: [1;32], issuer_epoch: [2;32], sequence: 5, signed_grant: [3;32] };
    let next = Head { sequence: 6, signed_grant: [4;32], ..head };
    let next2 = Head { sequence: 7, signed_grant: [5;32], ..head };
    let cutoff = crate::app_update_launcher_adapter::tick() + 10_000;
    fs::write(root.join(".profile-writer.lock"), []).unwrap();
    fs::write(root.join(LEAF), head.encode()).unwrap();
    assert!(commit_fresh(&paths, head, cutoff, || true).is_none());
    let fresh = commit_fresh(&paths, next, cutoff, || true).unwrap();
    assert!(fresh.consume(next, cutoff, || true));
    assert!(commit_fresh(&paths, next, cutoff, || true).is_none()); // same-process replay
    let stale = commit_fresh(&paths, next2, cutoff, || true).unwrap();
    let newest = Head { sequence: 8, signed_grant: [6;32], ..head };
    let fresh = commit_fresh(&paths, newest, cutoff, || true).unwrap();
    assert!(!stale.consume(next2, cutoff, || panic!("old head must deny before callback")));
    assert!(fresh.consume(newest, cutoff, || true));
    let changed = Head { sequence: 9, signed_grant: [7;32], ..head };
    let fresh = commit_fresh(&paths, changed, cutoff, || true).unwrap();
    assert!(!fresh.consume(Head { signed_grant: [9;32], ..changed }, cutoff, || panic!("mismatch")));
    assert!(fresh_advance(&paths, Settlement::Uncertain, next2, cutoff).is_none());
    assert!(commit_fresh(&paths, next2, cutoff, || true).is_none());
}
