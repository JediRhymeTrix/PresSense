//! User-requested one-shot report. No endpoint, polling or capture.
#[cfg(unix)]
#[path = "report_lease.rs"]
mod report_lease;

pub fn recover() {
    #[cfg(unix)]
    if let Some(base) = directories::BaseDirs::new() {
        let _ = report_lease::sweep(base.data_local_dir(), std::time::SystemTime::now());
    }
}

use std::{io, path::PathBuf, sync::mpsc, time::{Duration, Instant}};

pub struct Share {
    pub path: PathBuf,
    pub expires: Instant,
    _lease: mpsc::Sender<()>,
}

impl Share {
    pub fn begin(camera: &Option<crate::native::CameraTiming>, transport: Option<serde_json::Value>) -> io::Result<Self> {
        let data = serde_json::to_vec(&serde_json::json!({
            "schema": 1, "camera_test":camera, "transport":transport
        }))?;
        let base = directories::BaseDirs::new().ok_or(io::ErrorKind::NotFound)?;
        Self::open(base.data_local_dir(), &data, Duration::from_secs(60))
    }

    fn open(base: &std::path::Path, data: &[u8], ttl: Duration) -> io::Result<Self> {
        if data.len() > 8192 { return Err(io::ErrorKind::InvalidData.into()); }
        #[cfg(unix)]
        let (path, handle) = report_lease::publish(base, data)?;
        #[cfg(windows)]
        let (path, handle) = {
            use std::io::Write;
            use std::os::windows::fs::OpenOptionsExt;
            let dir = tempfile::Builder::new().prefix("PresSense-report-").tempdir_in(base)?.keep();
            let path = dir.join("snapshot.json");
            let mut file = std::fs::OpenOptions::new().create_new(true).write(true)
                .custom_flags(0x04000000).open(&path)?; // FILE_FLAG_DELETE_ON_CLOSE
            file.write_all(data)?;
            file.flush()?;
            (path, (file, dir))
        };
        let expires = Instant::now() + ttl;
        let (lease, stop) = mpsc::channel();
        std::thread::Builder::new().name("report-expiry".into()).spawn(move || {
            let _ = stop.recv_timeout(expires.saturating_duration_since(Instant::now()));
            #[cfg(unix)]
            drop(handle);
            #[cfg(windows)]
            {
                drop(handle.0);
                let _ = std::fs::remove_dir(handle.1);
            }
        })?;
        Ok(Self { path, expires, _lease: lease })
    }
}

pub fn smoke() -> Result<(), String> {
    let fixture = tempfile::tempdir().map_err(|e| e.to_string())?;
    let bytes = br#"{"schema":1,"camera_test":null,"transport":null}"#;
    let share = Share::open(fixture.path(), bytes, Duration::from_secs(60)).map_err(|e| e.to_string())?;
    let path = share.path.clone();
    if std::fs::read(&path).map_err(|e| e.to_string())? != bytes {
        return Err("Diagnostic fixture mismatch".into());
    }
    drop(share);
    for _ in 0..100 {
        if !path.exists() { return Ok(()); }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err("Diagnostic fixture remained after stop".into())
}

#[test]
fn snapshot_is_bounded_and_expires_even_without_a_repaint() {
    let base = tempfile::tempdir().unwrap();
    assert!(Share::open(base.path(), &[0; 8193], Duration::from_secs(1)).is_err());
    for stop in [false, true] {
        let lease = Share::open(base.path(), b"{}", Duration::from_millis(if stop {60000} else {250})).unwrap();
        let path = lease.path.clone();
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
        if stop { drop(lease); }
        for _ in 0..100 {
            if !path.exists() { break; }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!path.exists());
    }
}
