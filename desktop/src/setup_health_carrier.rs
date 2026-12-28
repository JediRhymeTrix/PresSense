//! Bounded parent ↔ explicit direct child transport. No profile, device, package
//! installation, UI endpoint, or arbitrary command is exposed by this module.
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    process::Child,
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};

const FRAME: usize = 1024 * 1024;
const SLICE: Duration = Duration::from_millis(20);
const REFUSED: &str = "The private setup check was canceled or did not return valid evidence.";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase { Before, Opened, After, FixtureDone }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Prompt { scope: String, phase: Phase }

#[derive(Serialize)]
struct Start<'a> { scope: &'a str, port: &'a str, owner_key: String, expected: String }

#[derive(Serialize)]
struct Snapshot<'a, T> { scope: &'a str, phase: Phase, rows: &'a T }

fn pack(value: &impl Serialize) -> Result<Vec<u8>, &'static str> {
    let bytes = serde_json::to_vec(value).map_err(|_| REFUSED)?;
    if bytes.is_empty() || bytes.len() > FRAME { return Err(REFUSED); }
    let mut packet = Vec::with_capacity(4 + bytes.len());
    packet.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    packet.extend_from_slice(&bytes);
    Ok(packet)
}

fn read_frame(mut stream: impl Read) -> Result<Vec<u8>, &'static str> {
    let mut raw = [0; 4];
    stream.read_exact(&mut raw).map_err(|_| REFUSED)?;
    let length = u32::from_le_bytes(raw) as usize;
    if length == 0 || length > FRAME { return Err(REFUSED); }
    let mut buffer = vec![0; length];
    stream.read_exact(&mut buffer).map_err(|_| REFUSED)?;
    Ok(buffer)
}

enum Op { Read, Eof, Write(Vec<u8>) }
type Step = Result<Vec<u8>, &'static str>;

struct Pipes { child: Child, commands: SyncSender<Op>, replies: Receiver<Step> }

impl Drop for Pipes {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_some() { return; }
        let _ = self.child.kill();
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            if self.child.try_wait().ok().flatten().is_some() { break; }
            thread::sleep(SLICE);
        }
        // The child is the sole reader/writer; its termination releases both pipes.
    }
}

impl Pipes {
    // The caller owns the direct child; never accept a renderer-supplied PID,
    // executable, command template or endpoint. The fixture starts embedded code.
    fn attach(mut child: Child) -> Result<Self, &'static str> {
        let (cmd, requests) = mpsc::sync_channel(1);
        let (results, reply) = mpsc::sync_channel(1);
        let handles = child.stdin.take().zip(child.stdout.take());
        let staged = Self { child, commands: cmd, replies: reply };
        let Some((mut input, mut output)) = handles else { return Err(REFUSED); };
        thread::Builder::new().name("setup-proof-pipe".into()).spawn(move || {
            while let Ok(message) = requests.recv() {
                let result = match message {
                    Op::Read => read_frame(&mut output),
                    Op::Eof => match output.read(&mut [0; 1]) {
                        Ok(0) => Ok(Vec::new()),
                        _ => Err(REFUSED),
                    },
                    Op::Write(bytes) => input.write_all(&bytes).map(|()| Vec::new()).map_err(|_| REFUSED),
                };
                let failed = result.is_err();
                if results.send(result).is_err() || failed { break; }
            }
        }).map_err(|_| REFUSED)?;
        Ok(staged)
    }

    fn step(&self, op: Op, deadline: Instant, active: &mut impl FnMut() -> bool) -> Step {
        if !active() || Instant::now() >= deadline { return Err(REFUSED); }
        self.commands.try_send(op).map_err(|_| REFUSED)?;
        loop {
            if !active() { return Err(REFUSED); }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() { return Err(REFUSED); }
            match self.replies.recv_timeout(left.min(SLICE)) {
                Ok(reply) if active() && Instant::now() < deadline => return reply,
                Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected) => return Err(REFUSED),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn finish(&mut self, deadline: Instant, active: &mut impl FnMut() -> bool) -> Result<(), &'static str> {
        while active() && Instant::now() < deadline {
            match self.child.try_wait().map_err(|_| REFUSED)? {
                Some(status) if status.success() => return Ok(()),
                Some(_) => return Err(REFUSED),
                None => thread::sleep(SLICE),
            }
        }
        Err(REFUSED)
    }
}

// FixtureDone is deliberately not a native health result. This prototype is
// exercised through the actual direct-child pipes with the exact helper bytes.
// A production entry point needs its own attested, non-fixture completion, and
// the owner must recheck the same witness before storing a selected source.
fn exchange_fixture<T: Serialize>(
    child: Child, nonce: [u8; 32], port: &str, key: [u8; 32], expected: [u8; 32],
    deadline: Instant, mut active: impl FnMut() -> bool, mut catalog: impl FnMut(Phase) -> Option<T>,
) -> Result<(), &'static str> {
    let mut pipes = Pipes::attach(child)?;
    let scope = hex::encode(nonce);
    if nonce == [0; 32] || key == [0; 32] || port.is_empty() || port.len() > 16
        || !port.is_ascii() || port.bytes().any(|b| b.is_ascii_control()) {
        return Err(REFUSED);
    }
    let start = Start { scope: &scope, port, owner_key: hex::encode(key), expected: hex::encode(expected) };
    pipes.step(Op::Write(pack(&start)?), deadline, &mut active)?;
    for phase in [Phase::Before, Phase::Opened, Phase::After, Phase::FixtureDone] {
        let raw = pipes.step(Op::Read, deadline, &mut active)?;
        let prompt: Prompt = serde_json::from_slice(&raw).map_err(|_| REFUSED)?;
        if prompt.scope != scope || prompt.phase != phase { return Err(REFUSED); }
        if phase != Phase::FixtureDone {
            if !active() { return Err(REFUSED); }
            let rows = catalog(phase).ok_or(REFUSED)?;
            let snapshot = Snapshot { scope: &scope, phase, rows: &rows };
            pipes.step(Op::Write(pack(&snapshot)?), deadline, &mut active)?;
        }
    }
    pipes.step(Op::Eof, deadline, &mut active)?;
    pipes.finish(deadline, &mut active)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, path::PathBuf, process::Stdio};

    fn fixture_rows() -> serde_json::Value {
        serde_json::json!([{
            "port":"COM7", "vendor":12346, "product":4097, "serial":"AA:BB:CC:DD:EE:01",
            "parent_instance":r"USB\VID_303A&PID_1001\AA:BB:CC:DD:EE:01",
            "interface_instance":r"USB\VID_303A&PID_1001&MI_00\1&FIXTURE&2",
            "interface_path":r"\\?\usb#opaque-fixture#7", "present":true, "serial_backed":true
        }])
    }
    fn fixture_python() -> PathBuf {
        let path = PathBuf::from(std::env::var_os("PRESSENSE_TEST_FIXTURE_PYTHON").expect("fixture Python path"));
        assert!(path.is_absolute());
        path
    }
    fn child(script: &std::path::Path) -> Child {
        crate::setup_runtime::local_command(&fixture_python()).arg("-I").arg("-B").arg(script)
            .arg("--_setup-proof-fixture").stdin(Stdio::piped()).stdout(Stdio::piped())
            .stderr(Stdio::null()).spawn().unwrap()
    }
    fn run(
        script: &std::path::Path, active: impl FnMut() -> bool,
        catalog: impl FnMut(Phase) -> Option<serde_json::Value>, ms: u64,
    ) -> Result<(), &'static str> {
        let expected = hex::decode("4c208ed7c936785101ae8b51ac14b575bee2e361f3762a6afb475e93e71b0577").unwrap().try_into().unwrap();
        exchange_fixture(child(script), [17; 32], "COM7", [b'S'; 32], expected,
                         Instant::now() + Duration::from_millis(ms), active, catalog)
    }

    #[test]
    fn oversized_and_truncated_frames_are_denied_without_reading_a_body() {
        assert_eq!(read_frame(&((FRAME + 1) as u32).to_le_bytes()[..]), Err(REFUSED));
        assert_eq!(read_frame(&[4, 0, 0, 0, b'X'][..]), Err(REFUSED));
    }

    #[test]
    #[ignore = "requires an explicitly supplied local fixture Python executable"]
    fn exact_embedded_inert_child_verifies_each_route_phase_and_later_refuses_changes() {
        let mut helper = tempfile::Builder::new().suffix(".py").tempfile().unwrap();
        helper.write_all(include_bytes!("../../tools/firmware/pressense_flash.py")).unwrap();
        helper.flush().unwrap();
        let mut visited = Vec::new();
        assert!(run(helper.path(), || true, |phase| {
            visited.push(phase);
            Some(fixture_rows())
        }, 2000).is_ok());
        assert_eq!(visited, [Phase::Before, Phase::Opened, Phase::After]);
        let current = std::cell::Cell::new(true);
        let mut revoked = Vec::new();
        assert!(run(helper.path(), || current.get(), |phase| {
            revoked.push(phase);
            if phase == Phase::Opened { current.set(false); }
            Some(fixture_rows())
        }, 2000).is_err());
        assert_eq!(revoked, [Phase::Before, Phase::Opened]);
        for changed in [Phase::Before, Phase::Opened, Phase::After] {
            let mut visited = Vec::new();
            assert!(run(helper.path(), || true, |phase| {
                visited.push(phase);
                let mut rows = fixture_rows();
                if phase == changed { rows[0]["interface_path"] = "changed".into(); }
                Some(rows)
            }, 2000).is_err());
            assert_eq!(visited.last(), Some(&changed));
        }
    }

    #[test]
    #[ignore = "requires an explicitly supplied local fixture Python executable"]
    fn silent_child_and_revoked_scope_never_complete() {
        let mut script = tempfile::Builder::new().suffix(".py").tempfile().unwrap();
        script.write_all(b"import time\ntime.sleep(5)\n").unwrap();
        script.flush().unwrap();
        let start = Instant::now();
        assert!(run(script.path(), || true, |_| panic!("no catalog is expected"), 120).is_err());
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(run(script.path(), || false, |_| panic!("no catalog is expected"), 500).is_err());
    }
}
