//! Owner-only read/confirm/apply for the existing per-user Windows Run entry.
//! No IPC is exposed here. Never invoke it from renderer startup or merely
//! from showing Settings. This controls registration, not OS Startup Apps
//! approval, tray availability, or the separate "start monitoring" setting.
#![allow(dead_code)]

use std::time::{Duration, Instant};

const STRING_KIND: u32 = 1;
const MAX_VALUE_BYTES: usize = 4096;
const CONFIRM_WINDOW: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Value {
    kind: u32,
    bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Registration {
    Disabled,
    RegisteredForThisOwner,
    DifferentEntry,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Commit {
    Verified(Registration),
    Unchanged,
    Denied,
    Conflict,
    Unconfirmed,
    Expired,
}

#[derive(Clone, PartialEq, Eq)]
struct Identity {
    launch: Value,
    // Bind pending intent to the owner-selected default profile too. Not sent
    // to the renderer and not appended as a portable profile or arbitrary arg.
    profile: std::path::PathBuf,
}

impl Identity {
    fn from_windows_units(path: impl IntoIterator<Item = u16>, profile: std::path::PathBuf) -> Option<Self> {
        let mut launch: Vec<u16> = vec![u16::from(b'"')];
        for unit in path {
            if unit < 32 || unit == u16::from(b'"') || unit == u16::from(b'%') { return None; }
            launch.push(unit);
            if launch.len() >= 260 { return None; }
        }
        if launch.len() == 1 { return None; }
        launch.extend("\" --background".encode_utf16());
        launch.push(0);
        if launch.len() > 260 { return None; }
        Some(Self { launch: Value { kind: STRING_KIND,
            bytes: launch.into_iter().flat_map(u16::to_le_bytes).collect() }, profile })
    }

    fn state(&self, value: Option<&Value>) -> Registration {
        match value {
            None => Registration::Disabled,
            Some(value) if *value == self.launch => Registration::RegisteredForThisOwner,
            Some(_) => Registration::DifferentEntry,
        }
    }
}

trait Store {
    fn read(&mut self) -> Result<Option<Value>, ()>;
    fn replace(&mut self, value: Option<&Value>) -> Result<(), ()>;
}

// No Clone, no constructed-from-view fields: owner stores this only while its
// own explicit confirmation prompt is pending and drops it on lifecycle loss.
pub(crate) struct Pending {
    owner: Identity,
    observed: Option<Value>,
    desired: Option<Value>,
    created: Instant,
}

struct Controller<S> { owner: Identity, store: S }

impl<S: Store> Controller<S> {
    fn status(&mut self) -> Registration {
        self.store.read().map_or(Registration::Unavailable, |v| self.owner.state(v.as_ref()))
    }

    fn prepare(&mut self, enable: bool, now: Instant) -> Result<Pending, Registration> {
        let observed = self.store.read().map_err(|_| Registration::Unavailable)?;
        let state = self.owner.state(observed.as_ref());
        if state == Registration::DifferentEntry { return Err(state); }
        let desired = enable.then(|| self.owner.launch.clone());
        Ok(Pending { owner: self.owner.clone(), observed, desired, created: now })
    }

    fn apply(&mut self, pending: Pending, now: Instant, before_write: impl FnOnce() -> bool) -> Commit {
        if pending.owner != self.owner { return Commit::Conflict; }
        if !now.checked_duration_since(pending.created).is_some_and(|age| age < CONFIRM_WINDOW) {
            return Commit::Expired;
        }
        match self.store.read() {
            Ok(actual) if actual == pending.observed => (),
            Ok(_) => return Commit::Conflict,
            Err(()) => return Commit::Unconfirmed,
        }
        if pending.desired == pending.observed { return Commit::Unchanged; }
        if !before_write() { return Commit::Denied; }
        let wrote = self.store.replace(pending.desired.as_ref()).is_ok();
        match self.store.read() {
            Ok(actual) if wrote && actual == pending.desired =>
                Commit::Verified(self.owner.state(actual.as_ref())),
            Ok(actual) if actual == pending.observed => Commit::Unchanged,
            // A failed registry call can coincide with our desired value
            // becoming visible. Report ambiguity; never issue a second write.
            Ok(actual) if actual == pending.desired => Commit::Unconfirmed,
            Ok(_) => Commit::Conflict,
            Err(()) => Commit::Unconfirmed,
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{os::windows::ffi::OsStrExt, path::{Path, PathBuf}, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
            RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE},
    };

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "PresSenseDesktop";
    fn wide(string: &str) -> Vec<u16> { string.encode_utf16().chain(Some(0)).collect() }

    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) { unsafe { RegCloseKey(self.0); } }
    }

    fn key(access: u32) -> Result<Key, ()> {
        let mut hkey = null_mut();
        let path = wide(RUN);
        let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, access, &mut hkey) };
        if status == ERROR_SUCCESS && !hkey.is_null() { Ok(Key(hkey)) } else { Err(()) }
    }

    struct CurrentRun;
    impl Store for CurrentRun {
        fn read(&mut self) -> Result<Option<Value>, ()> {
            let key = key(KEY_QUERY_VALUE)?;
            let name = wide(NAME);
            let mut bytes = vec![0; MAX_VALUE_BYTES];
            let mut len = bytes.len() as u32;
            let mut kind = 0;
            // One bounded query avoids the first length-query vs data-read
            // race. Refuse to act on values larger than the accepted bound.
            let status = unsafe { RegQueryValueExW(key.0, name.as_ptr(), null_mut(), &mut kind,
                bytes.as_mut_ptr(), &mut len) };
            if status == ERROR_FILE_NOT_FOUND { return Ok(None); }
            if status != ERROR_SUCCESS || len as usize > bytes.len() { return Err(()); }
            bytes.truncate(len as usize);
            Ok(Some(Value { kind, bytes }))
        }

        fn replace(&mut self, value: Option<&Value>) -> Result<(), ()> {
            let key = key(KEY_SET_VALUE)?;
            let name = wide(NAME);
            let status = if let Some(value) = value {
                if value.kind != STRING_KIND || value.bytes.len() > MAX_VALUE_BYTES { return Err(()); }
                unsafe { RegSetValueExW(key.0, name.as_ptr(), 0, value.kind,
                    value.bytes.as_ptr(), value.bytes.len() as u32) }
            } else {
                unsafe { RegDeleteValueW(key.0, name.as_ptr()) }
            };
            if status == ERROR_SUCCESS { Ok(()) } else { Err(()) }
        }
    }

    pub(crate) struct OwnerLogin(Controller<CurrentRun>);
    impl OwnerLogin {
        /// Pass only owner-held path data; never derive root or executable from
        /// an IPC request. Caller excludes simulation, nonresident startup, and
        /// nondefault/test/staged installs. The default root is the path the
        /// standard "--background" entry will load without a portable flag.
        pub(crate) fn bind(executable: &Path, active_root: &Path, default_root: &Path,
                           portable: bool, simulation: bool) -> Result<Self, Registration> {
            let reject = Registration::Unavailable;
            if portable || simulation || !active_root.is_absolute() || active_root != default_root ||
                !executable.is_absolute() {
                return Err(reject);
            }
            let actual = std::env::current_exe().map_err(|_| reject)?;
            if !actual.is_absolute() || !actual.is_file() ||
                executable.canonicalize().map_err(|_| reject)? != actual.canonicalize().map_err(|_| reject)? {
                return Err(reject);
            }
            let profile: PathBuf = active_root.to_owned();
            let owner = Identity::from_windows_units(actual.as_os_str().encode_wide(), profile)
                .ok_or(reject)?;
            Ok(Self(Controller { owner, store: CurrentRun }))
        }
        pub(crate) fn status(&mut self) -> Registration { self.0.status() }
        pub(crate) fn prepare(&mut self, enable: bool, now: Instant) -> Result<Pending, Registration> {
            self.0.prepare(enable, now)
        }
        pub(crate) fn apply(&mut self, pending: Pending, now: Instant,
                           before_write: impl FnOnce() -> bool) -> Commit {
            self.0.apply(pending, now, before_write)
        }
    }
}
#[cfg(windows)]
#[allow(unused_imports)]
pub(crate) use windows::OwnerLogin;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct Fixture {
        value: Option<Value>,
        reads: VecDeque<Result<Option<Value>, ()>>,
        writes: usize,
        fail_write: bool,
        no_mutation: bool,
    }

    impl Store for Fixture {
        fn read(&mut self) -> Result<Option<Value>, ()> {
            self.reads.pop_front().unwrap_or_else(|| Ok(self.value.clone()))
        }
        fn replace(&mut self, value: Option<&Value>) -> Result<(), ()> {
            self.writes += 1;
            if self.no_mutation { return Err(()); }
            self.value = value.cloned();
            if self.fail_write { Err(()) } else { Ok(()) }
        }
    }
    fn identity(p: &str, profile: &str) -> Identity {
        Identity::from_windows_units(p.encode_utf16(), profile.into()).unwrap()
    }
    fn fixture() -> Controller<Fixture> {
        Controller { owner: identity(r"C:\Program Files\PresSense\pressense-desktop.exe", "default"), store: Fixture::default() }
    }

    #[test]
    fn read_and_prepare_never_write_and_enabled_disabled_are_verified() {
        let mut c = fixture();
        let now = Instant::now();
        assert_eq!(c.status(), Registration::Disabled);
        let intent = c.prepare(true, now).unwrap();
        assert_eq!(c.store.writes, 0);
        assert_eq!(c.apply(intent, now, || true), Commit::Verified(Registration::RegisteredForThisOwner));
        assert_eq!(c.status(), Registration::RegisteredForThisOwner);
        let intent = c.prepare(false, now).unwrap();
        assert_eq!(c.apply(intent, now, || true), Commit::Verified(Registration::Disabled));
        assert_eq!(c.store.writes, 2);
    }

    #[test]
    fn unrelated_legacy_other_type_and_raced_value_are_never_changed() {
        let mut c = fixture();
        let foreign = identity(r"C:\Old\pressense-desktop.exe", "default").launch;
        let now = Instant::now();
        let intent = c.prepare(true, now).unwrap();
        c.store.value = Some(foreign.clone());
        assert_eq!(c.status(), Registration::DifferentEntry);
        assert_eq!(c.apply(intent, now, || true), Commit::Conflict);
        assert!(matches!(c.prepare(false, now), Err(Registration::DifferentEntry)));
        c.store.value = Some(Value { kind: 2, bytes: c.owner.launch.bytes.clone() });
        assert_eq!(c.status(), Registration::DifferentEntry);
        assert_eq!(c.store.writes, 0);
    }

    #[test]
    fn changed_profile_path_executable_and_expiry_spend_old_consent() {
        let mut c = fixture();
        let now = Instant::now();
        let intent = c.prepare(true, now).unwrap();
        c.owner.profile = "other".into();
        assert_eq!(c.apply(intent, now, || true), Commit::Conflict);
        let intent = c.prepare(true, now).unwrap();
        c.owner = identity(r"C:\Other\pressense-desktop.exe", "other");
        assert_eq!(c.apply(intent, now, || true), Commit::Conflict);
        let intent = c.prepare(true, now).unwrap();
        assert_eq!(c.apply(intent, now + CONFIRM_WINDOW, || true), Commit::Expired);
        assert_eq!(c.store.writes, 0);
    }

    #[test]
    fn failed_write_with_desired_readback_stays_unconfirmed_and_never_writes_again() {
        let mut c = fixture();
        c.store.fail_write = true;
        let now = Instant::now();
        let intent = c.prepare(true, now).unwrap();
        assert_eq!(c.apply(intent, now, || true), Commit::Unconfirmed);
        assert_eq!(c.store.writes, 1);
        assert_eq!(c.status(), Registration::RegisteredForThisOwner);
    }

    #[test]
    fn final_owner_guard_after_read_can_spend_consent_without_writing() {
        let mut c = fixture();
        let now = Instant::now();
        let intent = c.prepare(true, now).unwrap();
        assert_eq!(c.apply(intent, now, || false), Commit::Denied);
        assert_eq!(c.store.writes, 0);
        assert_eq!(c.status(), Registration::Disabled);
    }

    #[test]
    fn failure_before_effect_is_only_known_unchanged_after_verified_readback() {
        let now = Instant::now();
        for readable in [true, false] {
            let mut c = fixture();
            c.store.no_mutation = true;
            let intent = c.prepare(true, now).unwrap();
            if !readable { c.store.reads = VecDeque::from([Ok(None), Err(())]); }
            assert_eq!(c.apply(intent, now, || true), if readable { Commit::Unchanged } else { Commit::Unconfirmed });
            assert_eq!(c.store.writes, 1, "must not try restoration after ambiguous readback");
        }
    }

    #[test]
    fn possible_external_change_is_not_touched_by_any_rollback() {
        let now = Instant::now();
        let mut c = fixture();
        c.store.fail_write = true;
        let intent = c.prepare(true, now).unwrap();
        let ours = c.owner.launch.clone();
        let foreign = identity("another.exe", "default").launch;
        c.store.reads = VecDeque::from([Ok(None), Ok(Some(ours)), Ok(Some(foreign))]);
        assert_eq!(c.apply(intent, now, || true), Commit::Unconfirmed);
        assert_eq!(c.store.writes, 1);
        assert_eq!(c.store.reads.len(), 1);
    }

    #[test]
    fn readback_failure_or_external_write_is_not_rolled_back_blindly() {
        let now = Instant::now();
        let mut c = fixture();
        let intent = c.prepare(true, now).unwrap();
        c.store.reads = VecDeque::from([Ok(None), Err(())]);
        assert_eq!(c.apply(intent, now, || true), Commit::Unconfirmed);
        assert_eq!(c.store.writes, 1);
        let mut c = fixture();
        let intent = c.prepare(true, now).unwrap();
        c.store.reads = VecDeque::from([Ok(None), Ok(Some(identity("other.exe", "default").launch))]);
        assert_eq!(c.apply(intent, now, || true), Commit::Conflict);
        assert_eq!(c.store.writes, 1);
    }

    #[test]
    fn disable_reported_failure_never_reenables_startup_as_rollback() {
        let mut c = fixture();
        c.store.value = Some(c.owner.launch.clone());
        c.store.fail_write = true;
        let now = Instant::now();
        let intent = c.prepare(false, now).unwrap();
        assert_eq!(c.apply(intent, now, || true), Commit::Unconfirmed);
        assert_eq!(c.store.writes, 1);
        assert_eq!(c.status(), Registration::Disabled);
    }

    #[test]
    fn run_command_is_ordinary_quoted_owner_only_wide_and_bounded() {
        let c = fixture();
        let units = c.owner.launch.bytes.chunks_exact(2)
            .map(|a| u16::from_le_bytes([a[0],a[1]])).collect::<Vec<_>>();
        assert_eq!(String::from_utf16(&units[..units.len()-1]).unwrap(),
            "\"C:\\Program Files\\PresSense\\pressense-desktop.exe\" --background");
        assert_eq!(units.last(),Some(&0));
        for path in ["bad\".exe".to_owned(), "a".repeat(260), "foo%TMP%.exe".to_owned()] {
            assert!(Identity::from_windows_units(path.encode_utf16(), "x".into()).is_none());
        }
    }
}
