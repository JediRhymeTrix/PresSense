#![cfg_attr(windows, windows_subsystem = "windows")]

#[allow(dead_code)]
mod control;
#[cfg(all(target_os = "macos", feature = "macos-sparkle-qualification"))]
mod app_update_sparkle_macos;


#[cfg(windows)]
mod hdr_manager;
#[cfg(all(windows, any(test, pressense_hdr_playback)))]
mod hdr_etw_fixture;
#[cfg(windows)]
mod hdr_preference;
#[cfg(all(windows, any(test, pressense_hdr_playback)))]
mod hdr_etw_windows;
#[cfg(all(windows, any(test, pressense_hdr_playback)))]
mod hdr_playback;
#[cfg(all(windows, pressense_hdr_playback))]
mod hdr_playback_runtime;
#[cfg(windows)]
mod hdr_preference_windows;
#[cfg(all(windows, any(test, pressense_hdr_playback)))]
mod hdr_simulation_panel;
#[cfg(windows)]
mod hdr_process_windows;

mod profile_fields;
#[cfg(windows)]
mod owner;
mod effects;
mod app;
mod alerts;
#[cfg(any(windows,test))]
mod oled;
#[cfg(windows)]
mod oled_playback_service;
#[cfg(windows)]
mod oled_playback_gate;
#[cfg(test)]
mod view_session;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod view_process;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod view_peer;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod view_topology;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod view_wake_route;
#[cfg(windows)]
mod pinned_settings_file;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod view_group_manifest;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod view_oled_rules;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod view_input;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod effect_preview;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod view_camera;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod view_tune_connection;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod view_remove_model;
#[cfg(any(test, all(windows, any(debug_assertions, pressense_transient))))]
mod view_theme;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod view_settings;
mod brand;
mod diagnostics;
mod inputs;
mod native;
mod platform;
#[cfg(any(windows, test))]
mod login_owner;
#[cfg(any(test, all(windows, any(debug_assertions, pressense_transient))))]
mod display_group_owner;
mod shortcuts;
mod bundle;
mod setup_runtime;
mod wizard;
mod telemetry;
#[cfg(any(test, feature = "developer-webhooks-transport"))]
mod developer_event_wire;
#[cfg(any(test, feature = "developer-webhooks-transport"))]
mod developer_endpoint;
#[cfg(any(test, feature = "developer-webhooks-transport"))]
mod developer_event_store;
#[cfg(any(test, feature = "developer-webhooks-transport"))]
mod developer_webhooks;
#[cfg(feature = "developer-webhooks-transport")]
mod developer_transport;
#[cfg(any(test, feature = "developer-webhooks-transport"))]
mod developer_settings;
#[cfg(any(test, all(windows, feature = "developer-webhooks-transport")))]
mod developer_settings_view;
#[cfg(all(windows, feature = "developer-webhooks-transport", any(debug_assertions, pressense_transient)))]
mod developer_view_wire;
#[cfg(any(test, feature = "developer-webhooks-transport"))]
mod developer_owner;
#[cfg(any(test, all(windows, feature = "developer-webhooks-transport")))]
mod developer_live;
#[cfg(all(windows, feature = "developer-webhooks-transport"))]
mod developer_config;
mod comparison;
mod tuning;
mod practice;
mod validation;
mod calibration;
mod calibrated_model;
mod posture_preview;
mod posture_holdout;
mod saved_posture_preview;
#[path = "../tuning/src/model.rs"]
mod tuning_model;
mod app_update_policy;
mod app_update_view;
#[cfg(all(feature="manual-app-download",any(test,any(target_os="linux",all(target_os="macos",target_arch="aarch64")))))]
mod app_update_fallback_archive;
mod update_discovery;
mod update_information;
mod update_information_prefs;
mod contributors;
#[cfg(all(windows, any(all(test, any(debug_assertions, pressense_transient)), feature = "verified-app-updates")))]
mod app_update_image;
#[cfg(all(windows, any(all(test, pressense_transient), feature = "verified-app-updates")))]
mod app_update_supervisor;
#[cfg(all(windows, feature = "verified-app-updates"))]
mod app_update_artifact_stage;
#[cfg(all(windows, feature = "verified-app-updates"))]
mod app_update_launcher_adapter;
#[cfg(all(windows, feature = "verified-app-updates"))]
mod user_update;
#[cfg(all(windows, feature = "verified-app-updates"))]
mod app_update_distribution_ledger;
mod updates;
mod firmware;

use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Args {
    demo: bool,
    recording: Option<PathBuf>,
    background: bool,
    test: bool,
    setup_test: bool,
    tune: bool,
    fixture: Option<PathBuf>,
    tuning_fixture: Option<PathBuf>,
    agent: Option<PathBuf>,
    portable: Option<PathBuf>,
}

const USAGE: &str = "pressense-desktop [--portable DIR] [--native FILE] [--demo [--replay FILE] | --background | --tune | --self-test [--pipe-fixture FILE] | --setup-self-test]\npressense-desktop --help | --version";

fn options(input: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Option<Args>, String> {
    let mut input = input.into_iter().peekable();
    let mut args = Args::default();
    let mut seen = std::collections::HashSet::new();
    let mut mode = false;
    while let Some(piece) = input.next() {
        let flag = piece.to_str().ok_or("Invalid option. Use --help.")?;
        if !seen.insert(piece.clone()) {
            return Err("Duplicate option. Use --help.".into());
        }
        if matches!(flag, "--help" | "-h" | "--version") {
            if seen.len() != 1 || input.peek().is_some() {
                return Err("Use --help or --version on its own.".into());
            }
            if flag == "--version" {
                println!("PresSense {}", env!("CARGO_PKG_VERSION"));
            } else {
                println!("{USAGE}");
            }
            return Ok(None);
        }
        if matches!(flag, "--demo" | "--background" | "--tune" | "--tune-fixture" | "--self-test" | "--setup-self-test") {
            if mode { return Err(format!("Choose one startup mode.\n{USAGE}")); }
            mode = true;
        }
        let mut path = || input.next().filter(|arg| !arg.is_empty() && !arg.to_string_lossy().starts_with("--"))
            .map(PathBuf::from).ok_or_else(|| format!("{flag} needs a path."));
        match flag {
            "--demo" => args.demo = true,
            "--replay" => args.recording = Some(path()?),
            "--background" => args.background = true,
            "--self-test" => args.test = true,
            "--setup-self-test" => args.setup_test = true,
            "--tune" => args.tune = true,
            #[cfg(debug_assertions)]
            "--tune-fixture" => {
                args.tuning_fixture = Some(path()?);
                args.demo = true;
                args.tune = true;
            }
            "--native" => args.agent = Some(path()?),
            "--portable" => args.portable = Some(path()?),
            "--pipe-fixture" => args.fixture = Some(path()?),
            _ => return Err(format!("Unknown option.\n{USAGE}")),
        }
    }
    if args.recording.is_some() && (!args.demo || args.tuning_fixture.is_some()) {
        return Err("Use a local recording only with --demo.".into());
    }
    if args.demo && args.agent.is_some() {
        return Err("Simulation uses only the packaged replay helper.".into());
    }
    if args.fixture.is_some() && !args.test {
        return Err("--pipe-fixture requires --self-test.".into());
    }
    Ok(Some(args))
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    #[test]
    fn reject_ambiguous_modes_before_launch() {
        for line in ["--replay local", "--demo --native helper", "--self-test --setup-self-test", "--demo --background", "--portable --demo",
                     "--pipe-fixture sample", "--version --demo", "--tune --background", "--demo --demo", "--bad", "--native"] {
            assert!(options(line.split_whitespace().map(Into::into)).is_err(), "{line}");
        }
        for flag in ["--help", "--version"] {
            assert!(options([flag.into()]).unwrap().is_none());
        }
        let args = options(["--self-test", "--portable", "a b", "--pipe-fixture", "fixture"].map(Into::into))
            .unwrap().unwrap();
        assert!(args.test && args.fixture.is_some());
    }
}

fn simulation_smoke(agent: &Path) -> Result<(), String> {
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let paths = native::Paths::new(agent.to_owned(), scratch.path().to_owned(), true);
    let absent = scratch.path().join("no-device-helper");
    let mut timing = native::CameraTiming::default();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    if !native::simulation_active()
        || !native::camera_permission(&absent).contains("disabled in simulation")
        || !native::test_camera(&absent, "fixture", 50, 50, &mut timing).contains("disabled in simulation")
        || !native::camera_devices(&absent).err().is_some_and(|e| e.contains("disabled in simulation"))
        || !firmware::health(&absent, "fixture", &cancel, &mut |_| {}).err()
            .is_some_and(|e| e.contains("disabled in simulation"))
        || !native::output(native::command(&absent).arg("record")).err().is_some_and(|e| e.contains("unavailable in simulation"))
    {
        return Err("Simulator device isolation failed.".into());
    }
    let mut tuning = tuning::Tuning::default();
    native::save_profile(&paths, &format!("{}\ncamera_device={}\n", native::DEFAULT_PROFILE.lines()
        .filter(|line| !line.starts_with("camera_device=")).collect::<Vec<_>>().join("\n"), "0".repeat(64)))?;
    let before = std::fs::read(&paths.profile).map_err(|e| e.to_string())?;
    tuning.load(&paths)?;
    let start = Instant::now();
    // The operator waits for each independent room interval before recording.
    for (stage, seconds) in [0, 16, 35, 51].into_iter().enumerate() {
        let begin = start + Duration::from_secs(seconds);
        tuning.setup.start(stage, begin);
        for index in 0..=50 {
            tuning.practice(begin + Duration::from_millis(index * 200));
        }
        if tuning.setup.count(stage) != 30 { return Err("Practice sample coverage mismatch.".into()); }
    }
    tuning.fit_in_draft();
    let saved = tuning.baseline.as_ref().ok_or("No baseline")?;
    let draft = tuning.draft.as_mut().ok_or("No draft")?;
    // At hysteresis 7 the held still threshold is 1, equal to the empty-room sample.
    tuning.validation.practice_review(agent, saved, draft)?;
    if !tuning.validation.review.as_ref().is_some_and(|r| !r.draft[2].passed && r.draft[2].wrong == 65_000) {
        return Err("Synthetic sustained false presence was not identified.".into());
    }
    draft.hysteresis = 3;
    tuning.validation.practice_review(agent, saved, draft)?;
    if !tuning.validation.review.as_ref().is_some_and(|r| r.passed()) {
        return Err("Synthetic review missed the expected transition.".into());
    }
    tuning.validation.accepted = true;
    if !tuning.setup.candidate_in_draft || tuning.apply(&paths, &validation::Source::default()).is_ok() || std::fs::read(&paths.profile).ok() != Some(before) {
        return Err("Practice must never approve a fitted profile.".into());
    }
    // A separate manual edit exercises normal persistence with an isolated profile.
    tuning.load(&paths)?;
    let edit = tuning.draft.as_mut().ok_or("Missing simulation draft")?;
    edit.absence = if edit.absence == 4321 { 4322 } else { 4321 };
    tuning.apply(&paths, &validation::Source::default())?;
    let mut reopened = tuning::Tuning::default();
    reopened.load(&paths)?;
    if reopened.baseline != tuning.draft { return Err("Manual edit failed reload.".into()); }
    let recording = include_bytes!("../../tests/fixtures/room.replay");
    let events = native::recorded_replay(agent, recording, native::DEFAULT_PROFILE)?;
    if !events.iter().any(|(_, event)| matches!(event, telemetry::Event::Lost)) {
        return Err("Local replay lost disconnect boundary.".into());
    }
    let mut local = tuning::Tuning::default();
    let origin = Instant::now();
    let first = events.iter().find_map(|(ms, event)| match event {
        telemetry::Event::Sample(frame) => Some((*ms, *frame)), _ => None,
    }).ok_or("Missing replay fixture frame")?;
    local.recorded_practice(origin, &events, Duration::from_millis(tuning_model::Draft::load(native::DEFAULT_PROFILE).stale));
    local.recorded_practice(origin + Duration::from_millis(first.0), &events, Duration::from_millis(tuning_model::Draft::load(native::DEFAULT_PROFILE).stale));
    if local.frame != Some(first.1) || local.ready_to_freeze() {
        return Err("Local Tune replay failed signal or isolation checks.".into());
    }
    println!("Synthetic practice locked, manual Apply/reload and local Tune replay passed.");
    Ok(())
}

fn smoke(paths: &native::Paths, fixture: Option<&Path>) -> Result<(), String> {
    use telemetry::{Link, Presence, Sensor};
    let mut sensor = Sensor::default();
    let start = Instant::now();
    let mut seen = [false; 4];
    let timeout = Duration::from_millis(tuning_model::Draft::load(native::DEMO_PROFILE).stale);
    for (ms, event) in native::replay(&paths.agent)? {
        let now = start + Duration::from_millis(ms);
        sensor.accept(now, event);
        let (link, reading, _) = sensor.view(now, timeout);
        seen[0] |= link == Link::Held;
        seen[1] |= link == Link::Waiting;
        seen[2] |= reading.is_some_and(|value| value.presence == Presence::Present);
        seen[3] |= reading.is_some_and(|value| value.presence == Presence::Away);
    }
    if !seen.into_iter().all(|state| state) {
        return Err("Native replay missed one or more required presence states".into());
    }
    let profile = native::DEFAULT_PROFILE
        .replace("animation=linear", "animation=spiral")
        .replace("effect_black_point=0", "effect_black_point=24");
    if native::preview(&paths.agent, &profile)?.len() != 21 {
        return Err("Native preview did not provide 21 frames".into());
    }
    if paths.portable && paths.root.exists() {
        return Err("Expected a fresh portable self-test directory".into());
    }
    inputs::smoke(&paths.agent)?;
    diagnostics::smoke()?;
    #[cfg(all(windows, feature = "developer-webhooks-transport", pressense_hdr_playback))]
    {
        // Exercise the shipped decoders and default-off policy in process.
        // No live lease, trace, player, webhook, profile or display operation.
        let event: Vec<u16> = "[fixture] CRendererEffect::ProcessInput: 1st call\0".encode_utf16().collect();
        if developer_event_wire::ready_scope(b"PSER1 1 ready\n") != Some(1)
            || developer_settings::Settings::default().plan(true).map(|plan| plan.availability(true))
                != Ok(developer_settings::Availability::Off)
            || hdr_etw_fixture::parse_signal(&event) != Some(hdr_etw_fixture::Signal::Active)
            || !hdr_playback_runtime::offline_reference()
            || hdr_playback_runtime::Runtime::default().source() != hdr_preference::PlaybackSource::Inactive
        {
            return Err("Windows release adapter check failed.".into());
        }
        println!("Windows developer ready decoder and Dolby playback decoder passed with opt-ins off.");
        println!("Automatic Dolby discovery, display routing and end delay passed offline.");
    }
    #[cfg(target_os = "macos")]
    for operation in ["camera-test", "camera-snapshot"] {
        // Invalid sensitivity must fail before requesting permission or opening a camera.
        let result = native::command(&paths.agent)
            .args([operation, &"0".repeat(64), "101"])
            .output()
            .map_err(|error| error.to_string())?;
        if result.status.code() != Some(2) {
            return Err(format!("{operation} did not reject invalid sensitivity."));
        }
    }
    println!("Desktop replay, presence ownership, native preset preview and input guards passed");
    if let Some(fixture) = fixture {
        pipe_test(fixture)?;
        alerts::pipe_test(fixture)?;
    }
    // The isolation latch lasts for this process. Finish in the same mode as --demo.
    native::isolate_simulation();
    simulation_smoke(&paths.agent)

}

fn pipe_test(path: &Path) -> Result<(), String> {
    use std::io::{BufReader, Write};
    use std::process::Stdio;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use telemetry::Event;
    let mut child = native::command(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let pipe = child.stdout.take().expect("piped stdout");
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut pipe = BufReader::new(pipe);
        let mut line = Vec::with_capacity(256);
        while matches!(telemetry::line(&mut pipe, &mut line), Ok(true)) {
            if let Some(record) = telemetry::parse(&line) {
                if send.send(record).is_err() {
                    break;
                }
            }
        }
    });
    let short = Duration::from_millis(180);
    let timeout = Duration::from_secs(3);
    let result = (|| {
        let quiet = || matches!(receive.recv_timeout(short), Err(RecvTimeoutError::Timeout));
        if !quiet() {
            return Err("Native telemetry produced output without a view.".into());
        }
        let stdin = child.stdin.as_mut().ok_or("Missing control pipe")?;
        let subscribe = |stdin: &mut std::process::ChildStdin, epoch| -> Result<(), String> {
            writeln!(stdin, "S {epoch}").map_err(|error| error.to_string())?;
            let status = receive
                .recv_timeout(timeout)
                .map_err(|error| error.to_string())?;
            let data = receive
                .recv_timeout(timeout)
                .map_err(|error| error.to_string())?;
            if status.0 != epoch
                || !matches!(status.2, Event::Attached | Event::Resumed)
                || data.0 != epoch
                || !matches!(data.2, Event::Sample(_))
            {
                return Err(
                    "Subscription did not start with a link snapshot and fresh sample.".into(),
                );
            }
            Ok(())
        };
        subscribe(stdin, 1)?;
        let expect = |event: Event| -> Result<(), String> {
            let deadline = Instant::now() + timeout;
            loop {
                let record = receive
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .map_err(|_| format!("Missing native pipe event {event:?}"))?;
                if record.2 == event {
                    return Ok(());
                }
            }
        };
        writeln!(stdin, "P").map_err(|error| error.to_string())?;
        expect(Event::Held)?;
        writeln!(stdin, "R").map_err(|error| error.to_string())?;
        expect(Event::Resumed)?;
        writeln!(stdin, "C").map_err(|error| error.to_string())?;
        expect(Event::Camera(telemetry::CameraCheck {
            phase: "sleep",
            result: "dark",
            elapsed: 73,
        }))?;
        writeln!(stdin, "U\nC").map_err(|error| error.to_string())?;
        std::thread::sleep(short);
        while receive.try_recv().is_ok() {}
        if !quiet() {
            return Err("Native telemetry continued after unsubscribe.".into());
        }
        subscribe(stdin, 2)?;
        drop(child.stdin.take());
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                return status
                    .success()
                    .then_some(())
                    .ok_or("Helper did not exit cleanly on EOF".into());
            }
            if Instant::now() >= deadline {
                return Err("Helper remained alive after losing its client".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = reader.join();
    if result.is_ok() {
        println!("Real native pipe passed pause, resume, camera status, subscribe, unsubscribe, new-epoch and EOF checks");
    }
    result
}

#[cfg(all(windows, debug_assertions))]
fn stopped_view_mode(value: Option<&std::ffi::OsStr>) -> Result<bool, String> {
    match value {
        None => Ok(false),
        Some(value) if value == std::ffi::OsStr::new("1") => Ok(true),
        Some(_) => Err("Invalid stopped-view fixture mode; normal startup was refused.".into()),
    }
}

#[cfg(all(windows, debug_assertions))]
fn safe_fixture_path(path: &std::path::Path) -> Result<PathBuf, String> {
    use std::os::windows::fs::MetadataExt;
    use std::path::Component;
    const REPARSE: u32 = 0x400;
    if !path.is_absolute() || path.components().any(|part| matches!(part, Component::ParentDir)) {
        return Err("The stopped-view fixture requires absolute paths without aliases.".into());
    }
    for segment in path.ancestors().filter(|segment| !segment.as_os_str().is_empty()) {
        let info = std::fs::symlink_metadata(segment).map_err(|_| "Cannot verify the stopped-view fixture path.")?;
        if info.file_attributes() & REPARSE != 0 {
            return Err("The stopped-view fixture refuses junctions and reparse points.".into());
        }
    }
    std::fs::canonicalize(path).map_err(|_| "Cannot canonicalize the stopped-view fixture path.".into())
}

#[cfg(all(windows, debug_assertions))]
fn verify_stopped_view_fixture(exe: &std::path::Path, root: &std::path::Path, helper: &std::path::Path)
    -> Result<(), String>
{
    let exe = safe_fixture_path(exe)?;
    let bundle = exe.parent().filter(|p| p.file_name().is_some_and(|name| name == "bundle"))
        .ok_or("Expected the designated stopped-view fixture bundle.")?;
    let envelope = bundle.parent().ok_or("Missing stopped-view fixture envelope.")?;
    let profile = safe_fixture_path(root)?;
    if profile != safe_fixture_path(&envelope.join("stopped-profile"))?
        || safe_fixture_path(helper)? != safe_fixture_path(&bundle.join("pressense.exe"))?
    {
        return Err("The fixture profile and helper must be in the same isolated envelope.".into());
    }
    let expected = [".split-window-fixture", "desktop.json", "presence.conf"];
    let entries = std::fs::read_dir(&profile).map_err(|_| "Cannot read the stopped-view fixture profile.")?;
    let mut seen = 0;
    for entry in entries {
        let entry = entry.map_err(|_| "Cannot read the stopped-view fixture profile.")?;
        if !expected.iter().any(|name| entry.file_name() == std::ffi::OsStr::new(name))
            || !entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            return Err("The stopped-view test needs a fresh profile with only the three seed files.".into());
        }
        safe_fixture_path(&entry.path())?;
        seen += 1;
    }
    if seen != expected.len() || native::read(&profile.join(".split-window-fixture"), 32)?.as_deref() != Some(b"stopped-view-v1\n") {
        return Err("The stopped-view fixture marker is missing or invalid.".into());
    }
    app::verify_stopped_fixture_helper(helper)
}

#[cfg(all(test, windows, debug_assertions))]
#[test]
fn stopped_view_mode_rejects_malformed_and_relative_paths_before_startup() {
    use std::ffi::OsStr;
    assert!(!stopped_view_mode(None).unwrap());
    assert!(stopped_view_mode(Some(OsStr::new("1"))).unwrap());
    assert!(stopped_view_mode(Some(OsStr::new("01"))).is_err());
    assert!(stopped_view_mode(Some(OsStr::new(""))).is_err());
    assert!(safe_fixture_path(std::path::Path::new("relative-path")).is_err());
    let root = tempfile::tempdir().unwrap();
    assert!(safe_fixture_path(&root.path().join("..")).is_err());
    assert!(safe_fixture_path(root.path()).is_ok());
}

fn run(args: Args,
    #[cfg(all(windows, feature = "verified-app-updates"))]
    managed: Option<app_update_launcher_adapter::ManagedOwnerStartup>,
) -> Result<(), String> {
    #[cfg(all(windows, feature = "verified-app-updates"))]
    if managed.as_ref().is_some_and(|startup| !startup.current()) {
        return Err("Managed Desktop startup not authorized.".into());
    }
    #[cfg(all(windows, debug_assertions))]
    let stopped_view_fixture = stopped_view_mode(std::env::var_os("PRESSENSE_STOPPED_VIEW_FIXTURE").as_deref())?;
    #[cfg(not(all(windows, debug_assertions)))]
    let stopped_view_fixture = false;
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    #[cfg(all(windows, not(debug_assertions)))]
    if std::env::var_os("PRESSENSE_STOPPED_VIEW_FIXTURE").is_some()
        || executable.with_file_name(".stopped-developer-only").exists()
    {
        return Err("Stopped developer fixture artifacts cannot run this Release launcher.".into());
    }
    #[cfg(all(windows, debug_assertions))]
    if !stopped_view_fixture && executable.with_file_name(".stopped-developer-only").exists() {
        return Err("This developer bundle can only run in the stopped-view fixture mode.".into());
    }
    #[cfg(windows)]
    let paired = !args.demo && args.agent.is_none() && args.recording.is_none() && args.tuning_fixture.is_none();
    let agent = args.agent.unwrap_or_else(|| {
        executable.with_file_name(format!("pressense{}", std::env::consts::EXE_SUFFIX))
    });
    // Keep the directory alive for exactly this run, including profile reloads.
    if args.demo { native::isolate_simulation(); }
    let sandbox = args.demo.then(tempfile::tempdir).transpose().map_err(|e| e.to_string())?;
    let portable = sandbox.is_some() || args.portable.is_some();
    let root = match sandbox.as_ref().map(|dir| dir.path().to_owned()).or(args.portable) {
        Some(path) => path,
        None => directories::ProjectDirs::from("", "", "PresSense")
            .ok_or("Could not find the per-user profile directory")?
            .config_dir()
            .to_path_buf(),
    };
    #[cfg(all(windows, feature = "verified-app-updates"))]
    let root = managed.as_ref().map(|startup| startup.profile().to_path_buf()).unwrap_or(root);
    #[cfg(all(windows, debug_assertions))]
    if stopped_view_fixture {
        if paired || args.demo || args.test || args.setup_test || args.background || args.tune
            || args.recording.is_some() || args.tuning_fixture.is_some() || !portable
            || std::env::var_os("PRESSENSE_EXPERIMENT_READONLY_VIEW").as_deref() != Some(std::ffi::OsStr::new("1"))
        {
            return Err("The stopped-view fixture requires the isolated portable root, explicit helper, and transient mode.".into());
        }
        verify_stopped_view_fixture(&executable, &root, &agent)?;
    }
    let paths = native::Paths::new(agent, root, portable);
    if args.test {
        return smoke(&paths, args.fixture.as_deref());
    }
    if args.setup_test {
        return wizard::packaged_smoke(&executable, &paths.root);
    }
    #[cfg(debug_assertions)]
    let tuning_fixture = args.tuning_fixture.as_deref().map(calibration::fixture_frames).transpose()?;
    if !args.demo { diagnostics::recover(); }
    let recording = args.recording.as_deref().map(|file| {
        let bytes = native::read_recording(file)?;
        native::recorded_replay(&paths.agent, &bytes, native::DEFAULT_PROFILE)
    }).transpose()?;
    let title = native_window_title(&app::build_label());
    let icon = egui::IconData { rgba: brand::render(32, [151, 239, 193], false, true), width: 32, height: 32 };
    let window = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_inner_size([1060., 760.])
            .with_min_inner_size([480., 450.]),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    #[cfg(all(windows, feature = "verified-app-updates"))]
    let per_user_startup = user_update::entering();
    #[cfg(all(windows, not(feature = "verified-app-updates")))]
    let per_user_startup = false;
    #[cfg(all(windows, feature = "verified-app-updates"))]
    let regular_only = managed.is_some() || per_user_startup;
    #[cfg(all(windows, not(feature = "verified-app-updates")))]
    let regular_only = false;
    let initialize = move |ctx: &egui::Context| {
        #[cfg(all(windows, feature = "verified-app-updates"))]
        if managed.as_ref().is_some_and(|startup| !startup.current()) {
            return Err("Managed Desktop startup not authorized.".into());
        }
        let mut desktop = app::Desktop::new_with_update_policy(
            ctx,
            paths,
            executable,
            args.demo,
            args.background,
            args.tuning_fixture.is_some() || stopped_view_fixture,
            recording.is_none(),
        );
        #[cfg(all(windows, feature = "verified-app-updates"))]
        if let Some(startup) = managed {
            if !desktop.attach_managed_launcher(startup) {
                return Err("Managed Desktop owner admission was revoked.".into());
            }
        }
        if let Some(events) = recording { desktop.use_recording(events); }
        #[cfg(windows)]
        if paired {
            // Entry passed the native pre-main disposable guard. For a
            // managed successor, the original ACK and verified active-session
            // projection are established before Rust admits this owner.
            if !stopped_view_fixture { desktop.authorize_committed_hdr_entry(per_user_startup); }
            desktop.start_control(ctx);
        }
        #[cfg(all(windows, debug_assertions))]
        if stopped_view_fixture { desktop.bind_stopped_view_fixture()?; }
        if args.tune { desktop.open_tuning(); }
        #[cfg(debug_assertions)]
        if let Some(frames) = tuning_fixture { desktop.load_tuning_fixture(&frames); }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(desktop)
    };
    #[cfg(windows)]
    return app::resident::run_with_mode(&title, window, initialize, regular_only);
    #[cfg(not(windows))]
    app::run_window(&title, window, move |cc| {
        let app = initialize(&cc.egui_ctx)?;
        app.bind_root(cc);
        Ok(app)
    }).map_err(|error| error.to_string())
}

#[cfg(debug_assertions)]
fn inspect_replay() -> Result<String, ()> {
    let agent = std::env::current_exe().map_err(|_| ())?
        .with_file_name(format!("pressense{}", std::env::consts::EXE_SUFFIX));
    let mut inbox = telemetry::Inbox::default();
    let epoch = inbox.set_view(true).ok_or(())?;
    let timeout = Duration::from_millis(tuning_model::Draft::load(native::DEMO_PROFILE).stale);
    let start = Instant::now();
    inbox.trace.begin(start);
    let mut now = start;
    for (ms, event) in native::replay(&agent).map_err(|_| ())? {
        if ms >= 15_000 || !inbox.trace.recording(now) { break; }
        now = start + Duration::from_millis(ms);
        inbox.accept(epoch, now, event);
    }
    if inbox.trace.rows.is_empty() { return Err(()); }
    let link = inbox.sensor.view(now, timeout).0;
    Ok(inbox.report(link, true))
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
mod setup_health_peer;

#[cfg(all(
    pressense_protected_predecessor_birth,
    not(all(windows, target_arch = "x86_64"))
))]
compile_error!("protected predecessor birth requires a protected Windows x64 Desktop link");

#[cfg(any(test, all(windows, pressense_protected_predecessor_birth)))]
mod predecessor_bootstrap;

#[cfg(all(windows, feature = "verified-app-updates"))]
unsafe extern "C" {
    fn ps_update_disposable_desktop_lifecycle() -> u32;
}

fn main() {
    // A protected predecessor must retire before the disposable-owner
    // path, argv routing, runtime threads, or any profile/UI initialization.
    #[cfg(all(windows, pressense_protected_predecessor_birth))]
    predecessor_bootstrap::enter_or_exit();

    #[cfg(all(windows, feature = "verified-app-updates"))]
    match unsafe { ps_update_disposable_desktop_lifecycle() } {
        0 => {}
        1 => std::process::exit(0),
        _ => std::process::exit(41),
    }
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(all(windows, feature = "verified-app-updates"))]
    if arguments.len()==1 && arguments[0]=="--per-user-update" {
        let Some(root)=user_update::enter() else {std::process::exit(41)};
        let result=std::thread::Builder::new().name("pressense-user-desktop".into())
            .spawn(move || run(Args { portable:Some(root), ..Args::default() },None))
            .ok().and_then(|t| t.join().ok());
        std::process::exit(if matches!(result,Some(Ok(()))){0}else{41});
    }
    #[cfg(windows)]
    if arguments.iter().any(|arg| arg == "--managed-owner") {
        // A marker requests the managed-only route but is not authority.
        // Malformed or unprovisioned attempts must not fall back to an
        // ordinary interactive owner, helper, settings load, or alternate UI.
        #[cfg(feature = "verified-app-updates")]
        if arguments.len() == 1 {
            let result = std::thread::Builder::new().name("pressense-managed-desktop".into())
                .spawn(|| {
                    let owner = app_update_launcher_adapter::ManagedOwnerStartup::enter_committed_owner_before_main()?;
                    Some(owner.run(|startup| run(Args::default(), Some(startup))))
                })
                .ok().and_then(|thread| thread.join().ok()).flatten();
            std::process::exit(if matches!(result, Some(Ok(()))) { 0 } else { 41 });
        }
        std::process::exit(41);
    }
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    if arguments.first().is_some_and(|arg| arg == view_peer::HOLDOUT_CHILD || (cfg!(debug_assertions) && arg == view_peer::HOLDOUT_FIXTURE)) {
        std::process::exit(if tuning::view_tune_holdout::paired::child(&arguments).is_ok() { 0 } else { 9 });
    }
    #[cfg(all(windows, debug_assertions))]
    if let [mode] = arguments.as_slice() {
        if mode == "--internal-exact-holdout-peer-test" {
            std::process::exit(if tuning::view_tune_holdout::paired::fixture().is_ok() { 0 } else { 10 });
        }
    }
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    if arguments.first().is_some_and(|arg| arg == view_peer::TUNE_CHILD || (cfg!(debug_assertions) && arg == view_peer::TUNE_FIXTURE)) {
        std::process::exit(if tuning::view_tune_pipe::paired::child(&arguments).is_ok() { 0 } else { 7 });
    }
    #[cfg(all(windows, debug_assertions))]
    if let [mode] = arguments.as_slice() {
        if mode == "--internal-exact-tune-peer-test" {
            std::process::exit(if tuning::view_tune_pipe::paired::fixture().is_ok() { 0 } else { 8 });
        }
    }
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    if arguments.first().is_some_and(|arg| arg == view_peer::HEALTH_CHILD || (cfg!(debug_assertions) && arg == view_peer::HEALTH_FIXTURE)) {
        std::process::exit(if setup_health_peer::child(&arguments).is_ok() { 0 } else { 5 });
    }
    #[cfg(all(windows, debug_assertions))]
    if let [mode] = arguments.as_slice() {
        if mode == "--internal-setup-health-peer-test" {
            std::process::exit(if setup_health_peer::fixture().is_ok() { 0 } else { 6 });
        }
    }
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    if arguments.first().is_some_and(|arg| arg == view_peer::CHILD) {
        if view_process::child_main(&arguments).is_err() {
            std::process::exit(2);
        }
        return;
    }
    #[cfg(all(windows, debug_assertions))]
    if let [mode] = arguments.as_slice() {
        if mode == "--internal-readonly-view-headless" {
            if view_process::headless_child().is_err() { std::process::exit(2); }
            return;
        }
        if mode == "--internal-readonly-view-self-test" {
            if view_process::headless_test().is_err() { std::process::exit(2); }
            return;
        }
    }
    #[cfg(all(windows, debug_assertions))]
    if let Some(status) = view_process::peer_fixture_args(&arguments) {
        std::process::exit(status as i32);
    }
    #[cfg(all(windows, debug_assertions))]
    if arguments.first().is_some_and(|arg| arg == view_peer::HEADLESS_CHILD) {
        std::process::exit(if view_process::headless_named_child(&arguments).is_ok() { 0 } else { 3 });
    }
    #[cfg(all(windows, debug_assertions))]
    if let [mode] = arguments.as_slice() {
        if mode == "--internal-named-stream-test" {
            std::process::exit(if view_process::headless_named_test().is_ok() { 0 } else { 4 });
        }
    }
    if arguments.first().is_some_and(|arg| arg == "--calibration-check") {
        if arguments.len() != 3 {
            eprintln!("Usage: pressense-desktop --calibration-check FIT.gates HOLDOUT.gates");
            std::process::exit(2);
        }
        match calibration::check_holdout(std::path::Path::new(&arguments[1]), std::path::Path::new(&arguments[2])) {
            Ok(report) => println!("{report}"),
            Err(error) => { eprintln!("{error}"); std::process::exit(1); }
        }
        return;
    }
    #[cfg(windows)]
    {
        // Let the Windows event-loop thread finish its thread-local COM cleanup
        // before the process exits.
        std::thread::Builder::new().name("pressense-desktop".into())
            .spawn(desktop_main).expect("start desktop thread")
            .join().expect("desktop thread failed");
    }
    #[cfg(not(windows))]
    desktop_main();
}

fn desktop_main() {
    #[cfg(all(windows, debug_assertions))]
    {
        let mut args = std::env::args_os().skip(1);
        if let Some(mode) = args.next().filter(|_| args.next().is_none()) {
            let mode = mode.to_str().unwrap_or_default();
            if matches!(mode, "--tray-event-loop-self-test" | "--tray-visible-quit-self-test" |
                "--resident-lifecycle-self-test" | "--resident-visible-quit-self-test") {
                let visible = mode.contains("visible-quit");
                let resident = mode.starts_with("--resident-");
                if let Err(error) = app::Desktop::tray_probe(visible, resident) {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
                return;
            }
        }
    }
    #[cfg(debug_assertions)]
    if std::env::args_os().skip(1).eq([std::ffi::OsString::from("--inspect-replay")]) {
        match inspect_replay() {
            Ok(report) => println!("{report}"),
            Err(()) => {
                println!("{}", serde_json::json!({"status":"degraded","stage":"replay","last_error":"unavailable"}));
                std::process::exit(1);
            }
        }
        return;
    }
    let args = match options(std::env::args_os().skip(1)) {
        Ok(Some(args)) => args,
        Ok(None) => return,
        Err(error) => {
            eprintln!("PresSense desktop. {error}");
            std::process::exit(2);
        }
    };
    if let Err(error) = run(args,
        #[cfg(all(windows, feature = "verified-app-updates"))]
        None,
    ) {
        eprintln!("PresSense desktop. {error}");
        std::process::exit(1);
    }
}

fn native_window_title(build: &str) -> String {
    format!("PresSense - {build}")
}

#[test]
fn native_window_title_uses_an_ascii_prefix_without_recoding_the_build_label() {
    let build = "0.2.0-alpha.18 · Workspace abc";
    let title = native_window_title(build);
    assert_eq!(title.strip_prefix("PresSense - "), Some(build));
    assert!(!title.contains('Â'));
}
