//! Low-rate caller-driven process census for the exact local Windows session.
//! No worker, timer, WMI/ETW registration, or profile I/O is created here.
use std::{collections::BTreeSet, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_NO_MORE_FILES, FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
    Globalization::CompareStringOrdinal,
    System::{
        SystemInformation::GetSystemTimePreciseAsFileTime,
        StationsAndDesktops::{CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_READOBJECTS, UOI_NAME},
        Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS},
        RemoteDesktop::{ProcessIdToSessionId, WTSGetActiveConsoleSessionId},
        Threading::{
            GetProcessId, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        },
    },
};

const MAX_ROWS: usize = 16_384;
const MAX_MATCHES: usize = 64;
const MAX_PATH_UTF16: usize = 32_768;
fn timestamp(value: FILETIME) -> u64 {
    u64::from(value.dwHighDateTime) << 32 | u64::from(value.dwLowDateTime)
}

fn ordinal_case_eq(a: &[u16], b: &[u16]) -> bool {
    // CSTR_EQUAL (2); errors and all other results deny identity matching.
    unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) == 2 }
}

fn console_session() -> Option<u32> {
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) } == 0
        || session == 0 || session != unsafe { WTSGetActiveConsoleSessionId() }
        || crate::native::simulation_active()
    {
        return None;
    }
    let desktop = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    if desktop.is_null() { return None; }
    let mut buffer = [0u16; 32];
    let mut needed = 0;
    let ok = unsafe {
        let result = GetUserObjectInformationW(desktop, UOI_NAME, buffer.as_mut_ptr().cast(), (buffer.len() * 2) as u32, &mut needed);
        CloseDesktop(desktop);
        result != 0
    };
    let first_zero = buffer.iter().position(|&b| b == 0)?;
    (ok && ordinal_case_eq(&buffer[..first_zero], &[68, 101, 102, 97, 117, 108, 116])).then_some(session)
}

pub(crate) fn interactive_console() -> bool { console_session().is_some() }

struct OwnedHandle(std::os::windows::io::OwnedHandle);
impl OwnedHandle {
    unsafe fn new(raw: HANDLE) -> Self {
        use std::os::windows::io::FromRawHandle;
        Self(unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(raw) })
    }
    fn get(&self) -> HANDLE {
        use std::os::windows::io::AsRawHandle;
        self.0.as_raw_handle()
    }
}

struct ExactProcess {
    handle: OwnedHandle,
    id: u32,
    born: FILETIME,
}

impl ExactProcess {
    fn alive(&self) -> bool {
        let mut born = FILETIME::default();
        let (mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe {
            GetProcessId(self.handle.get()) == self.id
                && WaitForSingleObject(self.handle.get(), 0) == WAIT_TIMEOUT
                && GetProcessTimes(self.handle.get(), &mut born, &mut exited, &mut kernel, &mut user) != 0
                && born.dwHighDateTime == self.born.dwHighDateTime
                && born.dwLowDateTime == self.born.dwLowDateTime
        }
    }
}

pub(crate) struct Census {
    running: BTreeSet<String>,
    held: Vec<ExactProcess>,
}

impl Census {
    pub(crate) fn running_if_current(&self) -> Option<&BTreeSet<String>> {
        self.held.iter().all(ExactProcess::alive).then_some(&self.running)
    }
}

/// A Windows process-image identity is a full local drive path, not merely a
/// filename. Readback uses exact Windows native path spelling; never guess
/// between different spellings or follow UNC/network path aliases.
pub(crate) fn valid_executable(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 8 && b[0].is_ascii_alphabetic() && b[1..3] == *b":\\"
        && !path.chars().any(char::is_control) && !path.contains(['/', '*', '?', '"', '<', '>', '|'])
        && path.split('\\').skip(1).all(|part| !part.is_empty() && part != "." && part != ".."
            && !part.ends_with(['.', ' ']) && !part.contains(':'))
        && path.get(path.len().saturating_sub(4)..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".exe"))
}

pub(crate) fn same_executable(left: &str, right: &str) -> bool {
    ordinal_case_eq(&left.encode_utf16().collect::<Vec<_>>(), &right.encode_utf16().collect::<Vec<_>>())
}

fn image(id: u32, session: u32, started: u64, buf: &mut Vec<u16>) -> Option<(ExactProcess, &[u16])> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, id) };
    if process == null_mut() { return None; }
    let handle = unsafe { OwnedHandle::new(process) };
    let (mut born, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    if unsafe { GetProcessTimes(handle.get(), &mut born, &mut exited, &mut kernel, &mut user) } == 0
        || timestamp(born) == 0 || timestamp(born) > started { return None; }
    if buf.is_empty() { buf.resize(MAX_PATH_UTF16, 0u16); }
    let mut len = buf.len() as u32;
    let mut owner = 0;
    if unsafe { QueryFullProcessImageNameW(handle.get(), 0, buf.as_mut_ptr(), &mut len) } == 0
        || len == 0 || len as usize >= buf.len()
        || unsafe { ProcessIdToSessionId(id, &mut owner) } == 0 || owner != session { return None; }
    let candidate = ExactProcess { handle, id, born };
    candidate.alive().then_some((candidate, &buf[..len as usize]))
}

pub(crate) fn read(executables: &BTreeSet<String>) -> Option<Census> {
    if executables.is_empty() || executables.len() > MAX_MATCHES || !executables.iter().all(|e| valid_executable(e)) {
        return None;
    }
    scan(executables, false)
}

// One explicit picker snapshot. OLED permits basenames, whereas an HDR
// selection must use the exact same full image path the live rule will see.
pub(crate) fn running_choices() -> Option<Vec<String>> {
    let mut choices = scan(&BTreeSet::new(), true)?.running.into_iter().collect::<Vec<_>>();
    choices.sort_by_cached_key(|s| s.rsplit('\\').next().unwrap_or(s).to_lowercase());
    Some(choices)
}

fn scan(executables: &BTreeSet<String>, picking: bool) -> Option<Census> {
    let identities = executables.iter().map(|p| {
        (p, p.rsplit('\\').next().unwrap_or("").encode_utf16().collect::<Vec<_>>(), p.encode_utf16().collect::<Vec<_>>())
    }).collect::<Vec<_>>();
    let session = console_session()?;
    let mut started = FILETIME::default();
    unsafe { GetSystemTimePreciseAsFileTime(&mut started); }
    let started = timestamp(started);
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE { return None; }
    let snapshot = unsafe { OwnedHandle::new(snapshot) };
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut have_next = unsafe { Process32FirstW(snapshot.get(), &mut entry) } != 0;
    if !have_next { return None; }
    let mut matched = Census { running: BTreeSet::new(), held: Vec::new() };
    let mut buf = Vec::new();
    let mut rows = 0;
    let mut inspected = 0;
    while have_next {
        rows += 1;
        if rows > MAX_ROWS { return None; }
        let end = entry.szExeFile.iter().position(|v| *v == 0)?;
        let name = &entry.szExeFile[..end];
        if picking || identities.iter().any(|(_, basename, _)| ordinal_case_eq(basename, name)) {
            let mut owner_session = 0;
            let id = entry.th32ProcessID;
            if unsafe { ProcessIdToSessionId(id, &mut owner_session) } == 0 {
                if !picking { return None; }
            } else if owner_session == session && picking {
                // Inaccessible entries may be omitted only from the picker.
                // Never interpret an incomplete live census as an app exit.
                if let Some((_, path)) = image(id, session, started, &mut buf) {
                    if let Ok(exe) = String::from_utf16(path) {
                        if exe.len() <= 8192 && valid_executable(&exe) {
                            matched.running.insert(exe);
                            if matched.running.len() >= 512 { break; }
                        }
                    }
                }
            } else if owner_session == session {
                inspected += 1;
                if inspected > MAX_MATCHES { return None; }
                let (candidate, path) = image(id, session, started, &mut buf)?;
                let mut keep = false;
                for (configured, _, full) in &identities {
                    if ordinal_case_eq(full, path) {
                        matched.running.insert((*configured).clone());
                        keep = true;
                    }
                }
                if keep { matched.held.push(candidate); }
            }
        }
        have_next = unsafe { Process32NextW(snapshot.get(), &mut entry) } != 0;
    }
    if !have_next && unsafe { GetLastError() } != ERROR_NO_MORE_FILES { return None; }
    if picking && console_session() != Some(session) { return None; }
    matched.running_if_current()?;
    Some(matched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdr_match_requires_the_full_windows_path() {
        assert!(same_executable(r"C:\Desk\Player.EXE", r"c:\desk\PLAYER.exe"));
        assert!(!same_executable(r"C:\Desk\Player.EXE", r"C:\Other\Player.exe"));
        assert!(!valid_executable("C:\\folder\\name\r.exe"));
    }

    #[test]
    fn executable_identity_excludes_bare_names_and_ambiguous_paths() {
        assert!(valid_executable(r"C:\Programs\App.exe"));
        assert!(valid_executable(r"d:\Program Files\app.EXE"));
        for bad in ["app.exe", r"C:app.exe", r"C:\.\app.exe", r"C:\..\app.exe",
            r"C:\app.exe:stream", r"\\server\share\app.exe", r"\\?\C:\app.exe",
            r"C:\dir.\app.exe", r"C:\dir \app.exe", "C:/app.exe", "C:\\a\0.exe"] {
            assert!(!valid_executable(bad), "{bad}");
        }
    }
}

#[cfg(pressense_hdr_playback)]
pub(crate) struct PlaybackProcess {
    // Drop the wait before closing the process handle it observes.
    wait: Option<ExitWait>,
    handle: std::os::windows::io::OwnedHandle,
    pub(crate) id: crate::hdr_playback::Producer,
}

#[cfg(pressense_hdr_playback)]
impl PlaybackProcess {
    pub(crate) fn verify(pid: u32, timestamp: u64) -> Option<Self> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        let session = console_session()?;
        let mut owner_session = 0;
        if pid == 0 || unsafe { ProcessIdToSessionId(pid, &mut owner_session) } == 0 || owner_session != session {
            return None;
        }
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) };
        if raw.is_null() { return None; }
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        let (mut born, mut exit, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        if unsafe { GetProcessId(raw) } != pid
            || unsafe { GetProcessTimes(raw, &mut born, &mut exit, &mut kernel, &mut user) } == 0
        {
            return None;
        }
        let birth = super::hdr_process_windows::timestamp(born);
        if birth == 0 || birth > timestamp || unsafe { WaitForSingleObject(raw, 0) } != WAIT_TIMEOUT {
            return None;
        }
        if unsafe { ProcessIdToSessionId(pid, &mut owner_session) } == 0 || owner_session != session {
            return None;
        }
        Some(Self { wait: None, handle, id: crate::hdr_playback::Producer { pid, birth } })
    }

    // Ordinary discovery never asks for a player path. Only check the held
    // event producer if the user enabled the extra late-route association.
    pub(crate) fn supplemental(&self, players: &[String]) -> bool {
        use std::os::windows::io::AsRawHandle;
        if players.is_empty() || !self.live() { return false; }
        let mut path = vec![0u16; MAX_PATH_UTF16];
        let mut count = path.len() as u32;
        if unsafe { QueryFullProcessImageNameW(self.handle.as_raw_handle(), 0, path.as_mut_ptr(), &mut count) } == 0
            || count as usize >= path.len() || count == 0
        { return false; }
        matches_player(players, &path[..count as usize]) && self.live()
    }

    pub(crate) fn watch_exit(&mut self, notify: std::sync::Arc<dyn Fn() + Send + Sync>) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::{CreateThreadpoolWait, SetThreadpoolWait};
        // One one-shot wait on this same retained kernel process. The callback
        // only wakes the owner, which independently checks for signalled exit.
        let mut wake = Box::new(notify);
        let raw = unsafe { CreateThreadpoolWait(Some(exit_ready), std::ptr::from_mut(&mut *wake).cast(), std::ptr::null()) };
        if raw == 0 { return; }
        let wait = ExitWait { raw, _wake: wake };
        unsafe { SetThreadpoolWait(raw, self.handle.as_raw_handle(), std::ptr::null()); }
        self.wait = Some(wait);
    }

    pub(crate) fn watching(&self) -> bool { self.wait.is_some() }

    pub(crate) fn exited(&self) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        (unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) }) == WAIT_OBJECT_0
    }

    pub(crate) fn live(&self) -> bool {
        use std::os::windows::io::AsRawHandle;
        (unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) }) == WAIT_TIMEOUT
    }
}

#[cfg(pressense_hdr_playback)]
pub(crate) fn matches_player(players: &[String], path: &[u16]) -> bool {
    players.iter().any(|p| ordinal_case_eq(&p.encode_utf16().collect::<Vec<_>>(), path))
}

#[cfg(pressense_hdr_playback)]
struct ExitWait {
    raw: windows_sys::Win32::System::Threading::PTP_WAIT,
    _wake: Box<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

#[cfg(pressense_hdr_playback)]
unsafe extern "system" fn exit_ready(_: isize, context: *mut core::ffi::c_void, _: isize, _: u32) {
    // ExitWait drains callbacks before freeing this stable allocation.
    let wake = unsafe { &*context.cast::<std::sync::Arc<dyn Fn() + Send + Sync>>() };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| wake()));
}

#[cfg(pressense_hdr_playback)]
impl Drop for ExitWait {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading::{SetThreadpoolWait, WaitForThreadpoolWaitCallbacks, CloseThreadpoolWait};
        unsafe {
            SetThreadpoolWait(self.raw, null_mut(), std::ptr::null());
            WaitForThreadpoolWaitCallbacks(self.raw, 1);
            CloseThreadpoolWait(self.raw);
        }
    }
}
