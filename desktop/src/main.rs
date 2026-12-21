#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod inputs;
mod native;
mod platform;
mod shortcuts;
mod setup_runtime;
mod wizard;
mod telemetry;
mod updates;
mod firmware;

use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Args {
    demo: bool,
    background: bool,
    test: bool,
    setup_test: bool,
    fixture: Option<PathBuf>,
    agent: Option<PathBuf>,
    portable: Option<PathBuf>,
}

fn options() -> Result<Args, String> {
    let mut args = Args::default();
    let mut input = std::env::args_os().skip(1);
    while let Some(piece) = input.next() {
        match piece.to_str() {
            Some("--demo")=>args.demo=true,
            Some("--background")=>args.background=true,
            Some("--self-test")=>args.test=true,
            Some("--setup-self-test")=>args.setup_test=true,
            Some("--native")=>args.agent=Some(input.next().ok_or("--native needs a path")?.into()),
            Some("--portable")=>args.portable=Some(input.next().ok_or("--portable needs a directory")?.into()),
            Some("--pipe-fixture")=>args.fixture=Some(input.next().ok_or("--pipe-fixture needs a path")?.into()),
            _=>return Err("Arguments are --demo, --native FILE, --portable DIR, --background, and --self-test [--pipe-fixture FILE].".into()),
        }
    }
    Ok(args)
}

fn smoke(paths: &native::Paths, fixture: Option<&Path>) -> Result<(), String> {
    use telemetry::{Link, Presence, Sensor};
    let mut sensor = Sensor::default();
    let start = Instant::now();
    let mut seen = [false; 4];
    for (ms, event) in native::replay(&paths.agent)? {
        let now = start + Duration::from_millis(ms);
        sensor.accept(now, event);
        let (link, reading, _) = sensor.view(now, Duration::from_millis(500));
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
    println!("Desktop replay, presence ownership, native preset preview and input guards passed");
    if let Some(fixture) = fixture {
        pipe_test(fixture)?;
    }
    Ok(())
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

fn run() -> Result<(), String> {
    let args = options()?;
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let agent = args.agent.unwrap_or_else(|| {
        executable.with_file_name(format!("pressense{}", std::env::consts::EXE_SUFFIX))
    });
    let portable = args.portable.is_some();
    let root = match args.portable {
        Some(path) => path,
        None => directories::ProjectDirs::from("", "", "PresSense")
            .ok_or("Could not find the per-user profile directory")?
            .config_dir()
            .to_path_buf(),
    };
    let paths = native::Paths::new(agent, root, portable);
    if args.test {
        return smoke(&paths, args.fixture.as_deref());
    }
    if args.setup_test {
        return wizard::packaged_smoke(&executable, &paths.root);
    }
    let window = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980., 700.])
            .with_min_inner_size([700., 500.]),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "PresSense",
        window,
        Box::new(move |cc| {
            Ok(Box::new(app::Desktop::new(
                &cc.egui_ctx,
                paths,
                executable,
                args.demo,
                args.background,
            )))
        }),
    )
    .map_err(|error| error.to_string())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("PresSense desktop. {error}");
        std::process::exit(1);
    }
}
