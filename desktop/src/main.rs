#![cfg_attr(windows, windows_subsystem = "windows")]

mod lab;
mod picker;
mod app;
mod brand;
mod diagnostics;
mod inputs;
mod native;
mod platform;
mod shortcuts;
mod setup_runtime;
mod wizard;
mod telemetry;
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

fn run(args: Args) -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let agent=executable.with_file_name("pressense.exe");
    if args.agent.is_some() || args.fixture.is_some() || !lab::check_helper(&agent) {
        return Err("This isolated build requires its matching companion.".into());
    }
    let base=lab::root();
    std::fs::create_dir_all(base).map_err(|e|e.to_string())?;
    let scratch=base.join("Temp");
    std::fs::create_dir_all(&scratch).map_err(|e|e.to_string())?;
    if args.recording.as_ref().is_some_and(|p|!lab::allowed(p)) {return Err("Choose a recording from the isolated computer.".into())}
    if args.demo { native::isolate_simulation(); }
    let sandbox = args.demo.then(tempfile::tempdir).transpose().map_err(|e| e.to_string())?;
    let portable = sandbox.is_some() || args.portable.is_some();
    let root = if let Some(dir)=sandbox.as_ref() {
        dir.path().to_owned()
    } else {
        let mut root=base.join(if args.test {"SelfTest"} else if args.setup_test {"SetupTest"} else if args.portable.is_some() {"Portable"} else {"Profile"});
        if let Some(name)=&args.portable {
            use sha2::{Digest,Sha256};
            root.push(hex::encode(Sha256::digest(name.as_os_str().as_encoded_bytes())));
        }
        root
    };
    lab::log("session started");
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
    let title = format!("PresSense · Virtual devices · {}", app::build_label());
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
    app::run_window(
        &title,
        window,
        move |cc| {
            let mut app = app::Desktop::new_inner(
                &cc.egui_ctx,
                paths,
                executable,
                args.demo,
                args.background,
                args.tuning_fixture.is_some(),
            );
            if let Some(events) = recording { app.use_recording(events); }
            app.bind_root(cc);
            if args.tune { app.open_tuning(); }
            #[cfg(debug_assertions)]
            if let Some(frames) = tuning_fixture {
                app.load_tuning_fixture(&frames);
            }
            Ok(app)
        },
    )
    .map_err(|error| error.to_string())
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

fn main() {
    let temp=lab::root().join("Temp");
    if std::fs::create_dir_all(&temp).is_err(){std::process::exit(1);}
    std::env::set_var("TEMP",&temp);
    std::env::set_var("TMP",&temp);
    for key in ["APPDATA","LOCALAPPDATA"] {std::env::set_var(key,lab::root());}
    if std::env::args_os().nth(1).is_some_and(|v| v=="--calibration-check") {std::process::exit(2);}

    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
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
    if std::env::args_os().skip(1).eq([std::ffi::OsString::from("--tray-event-loop-self-test")])
        || std::env::args_os().skip(1).eq([std::ffi::OsString::from("--tray-visible-quit-self-test")]) {
        let visible = std::env::args_os().nth(1).is_some_and(|arg| arg == "--tray-visible-quit-self-test");
        if let Err(error) = app::Desktop::tray_probe(visible) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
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
    if let Err(error) = run(args) {
        eprintln!("PresSense desktop. {error}");
        std::process::exit(1);
    }
}

