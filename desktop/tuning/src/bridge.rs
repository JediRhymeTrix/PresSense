use std::{
    fs::{self, File},
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use crate::{model::{Draft, DEFAULT_PROFILE}, telemetry::{self, Event, Link, Sensor}};

pub struct Profile {
    pub path: PathBuf,
    saved: Option<String>,
    pub baseline: Draft,
}

fn read(path: &Path, max: u64) -> Result<Option<String>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let mut data = String::new();
    file.take(max + 1).read_to_string(&mut data).map_err(|error| error.to_string())?;
    if data.len() as u64 > max { return Err("The local file exceeds its size limit.".into()); }
    Ok(Some(data))
}

impl Profile {
    pub fn load(path: PathBuf) -> Result<Self, String> {
        let saved = read(&path, 8192)?;
        let baseline = Draft::load(saved.as_deref().unwrap_or(DEFAULT_PROFILE));
        Ok(Self { path, saved, baseline })
    }

    pub fn apply(&mut self, native: &Path, draft: &Draft) -> Result<(), String> {
        if *draft == self.baseline { return Ok(()); }
        if read(&self.path, 8192)? != self.saved {
            return Err("The profile changed in another window. Reopen tuning to load it.".into());
        }
        let source = self.saved.as_deref().unwrap_or(DEFAULT_PROFILE);
        let profile = draft.write_into(source, Some(&self.baseline));
        if profile.len() > 8192 { return Err("The profile exceeds its size limit.".into()); }
        let root = self.path.parent().ok_or("The profile has no folder.")?;
        fs::create_dir_all(root).map_err(|error| error.to_string())?;
        let mut file = tempfile::NamedTempFile::new_in(root).map_err(|error| error.to_string())?;
        file.write_all(profile.as_bytes()).and_then(|_| file.as_file().sync_all())
            .map_err(|error| error.to_string())?;
        let result = command(native).arg("validate").arg(file.path()).output()
            .map_err(|_| "The native PresSense validator could not start.")?;
        if !result.status.success() {
            return Err("The native agent rejected the draft. The saved settings were kept.".into());
        }
        if read(&self.path, 8192)? != self.saved {
            return Err("The profile changed during validation. Reopen tuning to load it.".into());
        }
        file.persist(&self.path).map_err(|error| error.error.to_string())?;
        self.saved = Some(profile);
        self.baseline = draft.clone();
        Ok(())
    }
}

pub fn saved_port(root: &Path) -> Result<Option<String>, String> {
    let Some(text) = read(&root.join("desktop.json"), 4096)? else { return Ok(None); };
    let data: serde_json::Value = serde_json::from_str(&text).map_err(|_| "Device settings could not be read.")?;
    Ok(data.get("port").and_then(|value| value.as_str()).filter(|port| !port.is_empty()).map(str::to_owned))
}

fn command(native: &Path) -> Command {
    let mut cmd = Command::new(native);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    cmd
}

#[derive(Default)]
pub struct Snapshot {
    pub sensor: Sensor,
    pub sequence: u64,
    pub exited: bool,
}

pub struct Preview {
    child: Child,
    _folder: tempfile::TempDir,
    pub latest: Arc<Mutex<Snapshot>>,
    pub draft: Draft,
}

impl Preview {
    pub fn start(native: &Path, port: &str, draft: &Draft) -> Result<(Self, async_channel::Receiver<()>), String> {
        let folder = tempfile::tempdir().map_err(|error| error.to_string())?;
        let path = folder.path().join("preview.conf");
        fs::write(&path, draft.preview_profile()).map_err(|error| error.to_string())?;
        let mut child = command(native).arg("live").arg(port).arg(path).arg("--telemetry")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()
            .map_err(|_| "Could not start the native radar helper.")?;
        let mut stdin = child.stdin.take().expect("piped input");
        let stdout = child.stdout.take().expect("piped output");
        if writeln!(stdin, "S 1").is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The native radar helper closed before subscribing.".into());
        }
        child.stdin = Some(stdin);
        let latest = Arc::new(Mutex::new(Snapshot::default()));
        let subscription = latest.clone();
        let (send, receive) = async_channel::bounded(1);
        let reader = thread::Builder::new().name("pressense-tune-telemetry".into()).spawn(move || {
            let mut stream = BufReader::new(stdout);
            let mut line = Vec::with_capacity(256);
            while matches!(telemetry::line(&mut stream, &mut line), Ok(true)) {
                if let Some((1, _, event)) = telemetry::parse(&line) {
                    let Ok(mut current) = subscription.lock() else { break };
                    if matches!(event, Event::Sample(_)) { current.sequence += 1; }
                    current.sensor.accept(Instant::now(), event);
                    let _ = send.try_send(());
                }
            }
            if let Ok(mut current) = subscription.lock() {
                current.sensor = Sensor::default();
                current.exited = true;
            }
            let _ = send.try_send(());
        });
        if reader.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Could not start the telemetry reader.".into());
        }
        Ok((Self { child, _folder: folder, latest, draft: draft.clone() }, receive))
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        // EOF shuts down the helper. Give it a bounded window to release the USB port.
        drop(self.child.stdin.take());
        let deadline = Instant::now() + Duration::from_millis(300);
        while Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn smoke(native: &Path) -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|error| error.to_string())?;
    let replay = folder.path().join("room.replay");
    let config = folder.path().join("preview.conf");
    let draft = Draft::load(include_str!("../../../tests/fixtures/fast.conf"));
    fs::write(&replay, include_str!("../../../tests/fixtures/room.replay")).map_err(|error| error.to_string())?;
    fs::write(&config, draft.preview_profile()).map_err(|error| error.to_string())?;
    let output = command(native).arg("replay").arg(replay).arg(config).arg("--telemetry").output()
        .map_err(|_| "Could not start the native replay helper.")?;
    if !output.status.success() || output.stdout.len() > 256 * 1024 {
        return Err("The native preview replay failed.".into());
    }
    let start = Instant::now();
    let mut sensor = Sensor::default();
    let mut guide = crate::model::Guide::default();
    let mut sequence = 0;
    for row in output.stdout.split(|byte| *byte == b'\n') {
        if let Some((1, ms, event)) = telemetry::parse(row) {
            let now = start + Duration::from_millis(ms);
            sensor.accept(now, event);
            if matches!(event, Event::Sample(_)) {
                sequence += 1;
                let (link, frame, _) = sensor.view(now, Duration::from_millis(draft.stale));
                if link == Link::Tracking {
                    let presence = frame.map(|f| f.presence);
                    if guide.step == crate::model::Step::Away {
                        guide.observe(sequence, presence);
                    } else {
                        guide.record(sequence, presence);
                    }
                }
            }
        }
    }
    if guide.step != crate::model::Step::Complete {
        return Err(format!("Native replay did not complete the four tuning stages ({:?}).", guide.step));
    }

    let preference_path = folder.path().join("presence.conf");
    let mut profile = Profile::load(preference_path)?;
    let mut edit = profile.baseline.clone();
    edit.absence = 1500;
    profile.apply(native, &edit)?;
    let reread = Profile::load(profile.path.clone())?;
    if reread.baseline != edit { return Err("The saved tuning draft did not round-trip.".into()); }
    Ok(())
}
