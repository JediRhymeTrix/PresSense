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
        && !path.contains(['\0', '/', '*', '?'])
        && path.split('\\').skip(1).all(|part| !part.is_empty() && part != "." && part != ".."
            && !part.ends_with(['.', ' ']) && !part.contains(':'))
        && path.get(path.len().saturating_sub(4)..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".exe"))
}

pub(crate) fn read(executables: &BTreeSet<String>) -> Option<Census> {
    if executables.is_empty() || executables.len() > MAX_MATCHES || !executables.iter().all(|e| valid_executable(e)) {
        return None;
    }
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
        if identities.iter().any(|(_, basename, _)| ordinal_case_eq(basename, name)) {
            let mut owner_session = 0;
            let id = entry.th32ProcessID;
            if unsafe { ProcessIdToSessionId(id, &mut owner_session) } == 0 { return None; }
            if owner_session == session {
                inspected += 1;
                if inspected > MAX_MATCHES { return None; }
                let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, id) };
                if process == null_mut() { return None; }
                let handle = unsafe { OwnedHandle::new(process) };
                let (mut born, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
                if unsafe { GetProcessTimes(handle.get(), &mut born, &mut exited, &mut kernel, &mut user) } == 0 {
                    return None;
                }
                if timestamp(born) == 0 || timestamp(born) > started { return None; }
                if buf.is_empty() { buf.resize(MAX_PATH_UTF16, 0u16); }
                let mut len = buf.len() as u32;
                if unsafe { QueryFullProcessImageNameW(handle.get(), 0, buf.as_mut_ptr(), &mut len) } == 0
                    || len == 0 || len as usize >= buf.len() { return None; }
                let path = &buf[..len as usize];
                let candidate = ExactProcess { handle, id, born };
                if !candidate.alive() { return None; }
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
    if unsafe { GetLastError() } != ERROR_NO_MORE_FILES { return None; }
    matched.running_if_current()?;
    Some(matched)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    handle: std::os::windows::io::OwnedHandle,
    pub(crate) id: crate::hdr_playback::Producer,
    pub(crate) path: String,
}

#[cfg(pressense_hdr_playback)]
impl PlaybackProcess {
    pub(crate) fn verify(pid: u32, timestamp: u64, enrolled: &[String]) -> Option<Self> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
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
        let mut path = vec![0u16; MAX_PATH_UTF16];
        let mut count = path.len() as u32;
        if unsafe { QueryFullProcessImageNameW(handle.as_raw_handle(), 0, path.as_mut_ptr(), &mut count) } == 0
            || count as usize >= path.len() || count == 0
        { return None; }
        let exact = &path[..count as usize];
        let path = enrolled.iter().find(|p| ordinal_case_eq(&p.encode_utf16().collect::<Vec<_>>(), exact))?.clone();
        Some(Self { handle, id: crate::hdr_playback::Producer { pid, birth }, path })
    }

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
