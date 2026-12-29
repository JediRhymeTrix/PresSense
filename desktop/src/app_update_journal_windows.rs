//! Windows disposable journal fixture. No install enrollment or launch route.
use super::{ActivationScope, Journal};
use crate::pinned_settings_file::{LeafMode, PinnedLocalFile};
use serde::{Deserialize, Serialize};
use std::{ffi::OsStr, fs::OpenOptions, io::{Read, Seek, Write}, os::windows::fs::OpenOptionsExt, path::Path};

const PENDING: &str = "activation.awaiting-ready.json";
const READY: &str = "activation.committed.json";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record { schema: u8, awaiting_ready: bool, exact: ActivationScope }

fn read_exact(root: &Path, name: &str, expected: Record) -> Result<bool, ()> {
    let mut file = PinnedLocalFile::open(root, OsStr::new(name), LeafMode::ReadOnly).map_err(|_| ())?;
    file.pin_leaf().map_err(|_| ())?;
    let observed = file.read().map_err(|_| ())?;
    file.verify_unchanged().map_err(|_| ())?;
    let Some(bytes) = observed else { return Ok(false); };
    if bytes.len() > 2048 || serde_json::from_slice::<Record>(&bytes).ok() != Some(expected) {
        return Err(());
    }
    Ok(true)
}

fn create_record(root: &Path, name: &str, record: Record) -> Result<(), ()> {
    let mut location = PinnedLocalFile::open(root, OsStr::new(name), LeafMode::ReadOnly).map_err(|_| ())?;
    location.pin_leaf().map_err(|_| ())?;
    if location.file_id().is_some() { return Err(()); }
    let bytes = serde_json::to_vec(&record).map_err(|_| ())?;
    // Do not overwrite an existing marker, even an unrecognized one. During
    // partial create the bootstrap should refuse, not launch or repair.
    let mut file = OpenOptions::new().read(true).write(true).create_new(true).share_mode(0)
        .custom_flags(0x0020_0000 | 0x8000_0000).open(location.path()).map_err(|_| ())?;
    file.write_all(&bytes).map_err(|_| ())?;
    file.sync_all().map_err(|_| ())?;
    file.rewind().map_err(|_| ())?;
    let mut check = Vec::new();
    file.take(2049).read_to_end(&mut check).map_err(|_| ())?;
    if bytes != check || !read_exact(root, name, record)? { return Err(()); }
    Ok(())
}

fn reboot_state(root: &Path, exact: ActivationScope) -> Result<Journal, ()> {
    let pending_record = Record { schema: 1, awaiting_ready: true, exact };
    let committed_record = Record { awaiting_ready: false, ..pending_record };
    let pending = read_exact(root, PENDING, pending_record)?;
    let committed = read_exact(root, READY, committed_record)?;
    match (pending, committed) {
        (false, false) => Ok(Journal::Prepared),
        (true, false) => Ok(Journal::AwaitingReady),
        (true, true) => Ok(Journal::Committed),
        _ => Err(()),
    }
}

#[test]
fn app_update_real_windows_journal_survives_reopen_and_blocks_partial_or_old_scope() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let exact = ActivationScope { install: [1; 32], profile: [2; 32], previous_slot: [3; 32],
        pending_slot: [4; 32], consent: 5 };
    let pending = Record { schema: 1, awaiting_ready: true, exact };
    let ready = Record { awaiting_ready: false, ..pending };
    assert_eq!(reboot_state(root, exact), Ok(Journal::Prepared));
    create_record(root, PENDING, pending).unwrap();
    assert_eq!(reboot_state(root, exact), Ok(Journal::AwaitingReady));
    assert_eq!(reboot_state(root, ActivationScope { profile: [6; 32], ..exact }), Err(()));
    assert_eq!(create_record(root, PENDING, pending), Err(()));
    create_record(root, READY, ready).unwrap();
    assert_eq!(reboot_state(root, exact), Ok(Journal::Committed));
    let partial = tempfile::tempdir().unwrap();
    std::fs::write(partial.path().join(PENDING), b"{").unwrap();
    assert_eq!(reboot_state(partial.path(), exact), Err(()));
    assert_eq!(create_record(partial.path(), PENDING, pending), Err(()));
    assert_eq!(std::fs::read(partial.path().join(PENDING)).unwrap(), b"{");
    let orphan = tempfile::tempdir().unwrap();
    create_record(orphan.path(), READY, ready).unwrap();
    assert_eq!(reboot_state(orphan.path(), exact), Err(()));
}
