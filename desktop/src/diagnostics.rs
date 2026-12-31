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

const MAX_BYTES: usize = 8192;

// The only serializable inputs are reviewed scalars and bounded summaries.
// Do not take arbitrary JSON, profiles, labels, paths, errors or event pages.
#[derive(serde::Serialize)]
pub(crate) struct Report<'a> {
    pub camera_test: Option<&'a crate::native::CameraTiming>,
    pub transport: Option<crate::telemetry::Transport>,
    pub monitoring: Monitoring,
    pub app: AppHealth,
    pub hdr: Option<Hdr>,
    pub developer_events: Option<Developer>,
    pub updates: Updates,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Monitoring { Running, Paused, Stopped, Simulation }

#[derive(Default, serde::Serialize)]
pub(crate) struct AppHealth {
    pub save_pending: bool,
    pub settings_error: bool,
    pub input_error: bool,
    pub setup_busy: bool,
    pub camera_test_busy: bool,
    pub display_retry: Option<bool>,
    pub oled_error: Option<bool>,
}

#[derive(Default, serde::Serialize)]
pub(crate) struct Hdr {
    pub pending: bool,
    pub error: bool,
    pub managed: usize,
    pub playback_enabled: usize,
    pub rules: usize,
    pub active_rules: usize,
    pub optional_players: usize,
    pub hdr10: usize,
    pub dolby_vision: usize,
    pub off: usize,
    pub unsupported: usize,
    pub ambiguous: usize,
    pub unavailable: usize,
    pub baseline: usize,
    pub app_rule: usize,
    pub manual: usize,
    pub external: usize,
    pub playback_matched: usize,
    pub playback_pending: usize,
    pub playback_held: usize,
    pub unverified: usize,
    pub playback_source: &'static str,
}

#[derive(Default, serde::Serialize)]
pub(crate) struct Developer {
    pub source_active: bool,
    pub saving: bool,
    pub saved_destinations: Option<usize>,
    pub native_dropped: Option<u64>,
    pub wire_missing: Option<u64>,
    pub history_evicted: Option<u64>,
    pub hdr_dropped: Option<u64>,
    pub delivered: Option<usize>,
    pub failed: Option<usize>,
    pub expired: Option<usize>,
    pub queue_full: Option<usize>,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Check { Unavailable, Idle, Checking, Current, Listed, Failed }

#[derive(serde::Serialize)]
pub(crate) struct Updates {
    pub check: Check,
    pub preferences_error: bool,
    pub stage: Option<&'static str>,
    pub active_confirmed: Option<bool>,
    // A local check failure or return to a prior build is never proof of rollback.
    pub rollback_confirmed: Option<bool>,
}

#[derive(serde::Serialize)]
struct Snapshot<'a> {
    schema: u8,
    platform: &'static str,
    version: &'static str,
    availability: Availability,
    #[serde(flatten)]
    report: &'a Report<'a>,
}

#[derive(serde::Serialize)]
struct Availability {
    manual_camera_timing: bool,
    windows_wake: bool,
    windows_media: bool,
    hdr: bool,
    hdr_playback: bool,
    developer_transport: bool,
    managed_updater: bool,
    archive_verification: bool,
    archive_download: bool,
}

impl Availability {
    fn for_platform(platform: &str, arch: &str, playback: bool, developer: bool, managed: bool) -> Self {
        let windows = platform == "windows";
        let portable = matches!((platform, arch), ("macos", "aarch64") | ("linux", "x86_64"));
        Self {
            manual_camera_timing: windows, windows_wake: windows, windows_media: windows,
            hdr: windows, hdr_playback: windows && playback,
            developer_transport: windows && developer, managed_updater: windows && managed,
            archive_verification: portable && cfg!(feature = "informational-update-check"),
            archive_download: portable && cfg!(feature = "manual-app-download"),
        }
    }
}

// Both portable backends use the same stages. No path, result string, file
// contents or external error reaches this mapper.
#[cfg(any(test, target_os = "macos", target_os = "linux"))]
pub(crate) fn archive_stage(verifying: bool, verified: Option<bool>,
    downloading: bool, failed: bool, extracted: bool) -> Option<&'static str> {
    if downloading { Some("downloading") }
    else if verifying { Some("verifying") }
    else if failed { Some("download_failed") }
    else if extracted { Some("extracted") }
    else { verified.map(|ok| if ok { "verified" } else { "verification_failed" }) }
}

impl Report<'_> {
    pub(crate) fn encode(&self) -> io::Result<Vec<u8>> {
        let availability = Availability::for_platform(
            std::env::consts::OS, std::env::consts::ARCH, cfg!(pressense_hdr_playback),
            cfg!(feature = "developer-webhooks-transport"), cfg!(feature = "verified-app-updates"),
        );
        let data = serde_json::to_vec(&Snapshot {
            schema: 2, platform: std::env::consts::OS, version: env!("CARGO_PKG_VERSION"),
            availability, report: self,
        })?;
        if data.len() > MAX_BYTES { return Err(io::ErrorKind::InvalidData.into()); }
        Ok(data)
    }
}

pub struct Share {
    pub path: PathBuf,
    pub expires: Instant,
    _lease: mpsc::Sender<()>,
}

impl Share {
    pub(crate) fn begin(report: &Report<'_>) -> io::Result<Self> {
        let data = report.encode()?;
        let base = directories::BaseDirs::new().ok_or(io::ErrorKind::NotFound)?;
        Self::open(base.data_local_dir(), &data, Duration::from_secs(60))
    }

    fn open(base: &std::path::Path, data: &[u8], ttl: Duration) -> io::Result<Self> {
        if data.len() > MAX_BYTES { return Err(io::ErrorKind::InvalidData.into()); }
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

fn fixture_report() -> Report<'static> {
    Report {
        camera_test: None, transport: None, monitoring: Monitoring::Stopped,
        app: AppHealth::default(), hdr: None, developer_events: None,
        updates: Updates { check: Check::Unavailable, preferences_error: false,
            stage: None, active_confirmed: None, rollback_confirmed: None },
    }
}

pub fn smoke() -> Result<(), String> {
    let fixture = tempfile::tempdir().map_err(|e| e.to_string())?;
    let bytes = fixture_report().encode().map_err(|e| e.to_string())?;
    let share = Share::open(fixture.path(), &bytes, Duration::from_secs(60)).map_err(|e| e.to_string())?;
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

#[test]
fn diagnostics_same_schema_distinguishes_absent_platform_sources() {
    for (platform, arch, portable) in [
        ("windows", "x86_64", false), ("macos", "aarch64", true), ("linux", "x86_64", true),
        ("macos", "x86_64", false), ("linux", "aarch64", false),
    ] {
        for built in [true, false] {
            let availability = Availability::for_platform(platform, arch, built, built, built);
            assert_eq!(availability.archive_verification, portable && cfg!(feature = "informational-update-check"));
            assert_eq!(availability.archive_download, portable && cfg!(feature = "manual-app-download"));
            let windows = platform == "windows";
            assert_eq!(availability.manual_camera_timing, windows);
            assert_eq!(availability.windows_media, windows);
            assert_eq!(availability.windows_wake, windows);
            assert_eq!(availability.hdr, windows);
            assert_eq!(availability.hdr_playback, windows && built);
            assert_eq!(availability.developer_transport, windows && built);
            assert_eq!(availability.managed_updater, windows && built);
            let row = serde_json::to_value(Snapshot {
                schema: 2, platform, version: "fixture", availability, report: &fixture_report(),
            }).unwrap();
            for key in ["transport", "camera_test", "hdr", "developer_events"] {
                assert!(row.get(key).is_some_and(serde_json::Value::is_null));
            }
            assert!(row["updates"]["rollback_confirmed"].is_null());
            assert_eq!(row["updates"]["check"], "unavailable");
        }
    }
    smoke().unwrap();
}

#[test]
fn diagnostics_archive_stages_on_portable_backends() {
    assert_eq!(archive_stage(false, None, false, false, false), None);
    assert_eq!(archive_stage(true, None, false, false, false), Some("verifying"));
    assert_eq!(archive_stage(false, Some(false), false, false, false), Some("verification_failed"));
    assert_eq!(archive_stage(false, Some(true), false, false, false), Some("verified"));
    assert_eq!(archive_stage(false, None, true, false, false), Some("downloading"));
    assert_eq!(archive_stage(false, None, false, true, false), Some("download_failed"));
    assert_eq!(archive_stage(false, None, false, false, true), Some("extracted"));
}

#[test]
fn diagnostics_full_capture_and_counters_fit_the_lease() {
    use crate::telemetry::{Event, Inbox, CameraCheck};
    let now = Instant::now();
    let mut inbox = Inbox::default();
    let epoch = inbox.set_view(true).unwrap();
    assert!(inbox.begin_capture(now));
    assert!(inbox.capture_command(true).is_some());
    for code in [30, 31, 32, 36, 37, 38, 39, 16] {
        assert!(inbox.accept_media_status(format!("PSM2 1 1 {code}\n").as_bytes()));
    }
    for gate in [2, 3, 5, 6] {
        assert!(inbox.accept_wake_status(format!("PSW2 1 1 4 4 1 1 {gate} 1 4\n").as_bytes()));
    }
    let end = now + Duration::from_millis(14999);
    for _ in 0..127 { inbox.accept(epoch, end, Event::Attached); }
    inbox.accept(epoch, end, Event::Camera(CameraCheck { phase: "sleep", result: "dark", elapsed: 60_000 }));
    inbox.accept(epoch, end, Event::Attached);
    assert_eq!(inbox.capture_command(true), Some(('m', epoch, 1)));
    let timing = crate::native::timings(&"stage sampling 60000\n".repeat(16), u64::MAX, None);
    let max = Some(u64::MAX);
    let mut report = fixture_report();
    report.camera_test = Some(&timing);
    report.transport = Some(inbox.snapshot(end, Duration::from_secs(1)));
    report.developer_events = Some(Developer {
        native_dropped: max, wire_missing: max, history_evicted: max, hdr_dropped: max,
        saved_destinations: Some(usize::MAX), delivered: Some(usize::MAX), failed: Some(usize::MAX),
        expired: Some(usize::MAX), queue_full: Some(usize::MAX), ..Default::default()
    });
    report.hdr = Some(Hdr { playback_source: "permission_denied", ..Default::default() });
    report.updates.stage = Some("verification_failed");
    let bytes = report.encode().unwrap();
    println!("diagnostic fixture bytes={}", bytes.len());
    let data: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(data["schema"], 2);
    assert_eq!(data["transport"]["events"].as_array().unwrap().len(), 128);
    assert_eq!(data["transport"]["trace_active"], false);
    assert_eq!(data["transport"]["capture"]["camera"]["status"], "inconclusive");
    assert!(bytes.len() <= 8192);
}

#[cfg(windows)]
#[test]
fn diagnostics_delayed_wire_records_cannot_enter_a_successor_share() {
    use crate::telemetry::Inbox;
    use std::{io::{BufReader, Read}, sync::Mutex};

    // Leave half of a real line in the buffered reader. Revoke and rearm
    // between reads, without an intervening U/S or a sensor epoch change.
    struct Interrupted<'a> {
        inbox: &'a Mutex<Inbox>,
        first: &'a [u8],
        last: &'a [u8],
    }
    impl Read for Interrupted<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !self.first.is_empty() { return self.first.read(buf); }
            if self.last.is_empty() { return Ok(0); }
            let mut state = self.inbox.lock().unwrap();
            assert_eq!(state.capture_command(false), Some(('m', 1, 1)));
            assert_eq!(state.set_view(true), None);
            assert!(state.begin_capture(Instant::now()));
            assert_eq!(state.capture_command(true), Some(('M', 1, 2)));
            self.last.read(buf)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    for first in ["PSM2 1 1 7\n", "PSW2 1 1 3 3 2 1 4 1 1\n"] {
        let inbox = Mutex::new(Inbox::default());
        {
            let mut state = inbox.lock().unwrap();
            state.set_view(true);
            assert!(state.begin_capture(Instant::now()));
            assert_eq!(state.capture_command(true), Some(('M', 1, 1)));
        }
        let (first, last) = first.as_bytes().split_at(8);
        let reader = Interrupted { inbox: &inbox, first, last };
        let reject = || panic!("stale record requested a repaint");
        crate::native::receive_telemetry(BufReader::new(reader), &inbox, reject);
        let invalid = b"PSM1 1 7\nPSW1 1 3 3 2 1 4 1 1\nPSM2 1 1 7\nPSW2 1 1 3 3 2 1 4 1 1\n\
            PSM2 1 0 7\nPSM2 1 02 7\nPSM2 1 +2 7\nPSM2 1 3 7\nPSW2 1 3 3 3 2 1 4 1 1\n\
            PSM2 1 18446744073709551616 7\nPSM2 1 7\nPSM2 2 2 7\nPSW2 2 2 3 3 2 1 4 1 1\n";
        crate::native::receive_telemetry(BufReader::with_capacity(3, &invalid[..]), &inbox, reject);
        let shared = || {
            let mut report = fixture_report();
            report.transport = Some(inbox.lock().unwrap().snapshot(Instant::now(), Duration::from_secs(2)));
            let lease = Share::open(dir.path(), &report.encode().unwrap(), Duration::from_secs(60)).unwrap();
            let data: serde_json::Value = serde_json::from_slice(&std::fs::read(&lease.path).unwrap()).unwrap();
            data["transport"]["capture"].clone()
        };
        let empty = shared();
        assert_eq!(empty["media"], serde_json::json!([]));
        assert_eq!(empty["wake"], serde_json::json!([]));
        let fresh = b"PSM2 1 2 18\nPSW2 1 2 1 3 4 1 7 1 1\n";
        let mut paints = 0;
        crate::native::receive_telemetry(BufReader::with_capacity(3, &fresh[..]), &inbox, || paints += 1);
        assert_eq!(paints, 2);
        let current = shared();
        assert_eq!(current["media"], serde_json::json!(["play_accepted"]));
        assert_eq!(current["wake"].as_array().unwrap().len(), 1);
        assert_eq!(current["wake"][0]["gate"], "sent");
    }
}

#[test]
fn diagnostics_canonical_schema_matches_serialized_fields_and_examples() {
    use crate::telemetry::{CameraCheck, Event, Inbox};
    use serde_json::Value;
    let protocol = include_str!("../../docs/protocol.md").replace("\r\n", "\n");
    let guide = protocol.split_once("## Shared diagnostics schema 2\n").unwrap().1;
    let examples = guide.split("```json\n").skip(1).map(|block| {
        serde_json::from_str::<Value>(block.split_once("\n```").unwrap().0).unwrap()
    }).collect::<Vec<_>>();
    assert_eq!(examples.len(), 2);
    let mut report = fixture_report();
    assert_eq!(examples[1], serde_json::to_value(&report.updates).unwrap());
    let mut inbox = Inbox::default();
    let now = Instant::now();
    let epoch = inbox.set_view(true).unwrap();
    assert!(inbox.begin_capture(now));
    assert!(inbox.capture_command(true).is_some());
    inbox.accept(epoch, now, Event::Attached);
    inbox.accept(epoch, now, Event::Camera(CameraCheck { phase: "sleep", result: "clear", elapsed: 240 }));
    let observed = serde_json::to_value(inbox.snapshot(now, Duration::from_secs(1))).unwrap();
    assert_eq!(examples[0], observed["capture"]);
    assert!(inbox.accept_wake_status(b"PSW2 1 1 1 3 4 1 7 1 1\n"));
    assert!(inbox.accept_media_status(b"PSM2 1 1 18\n"));
    report.transport = Some(inbox.snapshot(now, Duration::from_secs(1)));
    let timing = crate::native::timings("stage sampling 60\nexposure 6 3 2 3", 130, Some(40));
    report.camera_test = Some(&timing);
    report.hdr = Some(Hdr { playback_source: "inactive", ..Default::default() });
    report.developer_events = Some(Developer::default());
    let snapshot: Value = serde_json::from_slice(&report.encode().unwrap()).unwrap();
    assert_eq!(snapshot["schema"], 2);
    assert!(snapshot["camera_test"]["exposure"].is_array());
    fn documented(value: &Value, guide: &str) {
        match value {
            Value::Object(row) => for (key, item) in row {
                assert!(guide.contains(&format!("`{key}`")), "undocumented diagnostic field {key}");
                documented(item, guide);
            },
            Value::Array(rows) => for item in rows { documented(item, guide); },
            _ => {}
        }
    }
    documented(&snapshot, guide);
}
