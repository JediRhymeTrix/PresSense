#[path = "../bundle.rs"]
mod bundle;
#[path = "../control.rs"]
#[allow(dead_code)]
mod control;
#[path = "../effects.rs"]
mod effects;
#[path = "../mcp.rs"]
mod mcp;
#[path = "../profile_fields.rs"]
#[allow(dead_code)]
mod profile_fields;
use control::*;
use serde_json::{json, Value};
use std::{
    io::{self, Write},
    process::ExitCode,
    time::{Duration, Instant},
};

fn saved(cmd: Command) -> bool {
    cfg!(unix)
        && matches!(
            cmd,
            Command::Config | Command::Saver | Command::Camera | Command::Lock
        )
}

fn saved_summary(root: &std::path::Path, cmd: Command) -> Answer {
    use std::io::Read;
    let path = root.join("presence.conf");
    if !root.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 8192)
    {
        return Err(Fault::Unavailable);
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .map_err(|_| Fault::Unavailable)?
        .take(8193)
        .read_to_string(&mut text)
        .map_err(|_| Fault::Invalid)?;
    if text.len() > 8192 {
        return Err(Fault::Invalid);
    }
    let mut data = profile_fields::summary(&text, cmd)?;
    data["source"] = json!("saved_default_profile");
    Ok(data)
}

fn available(command: Command) -> bool {
    if saved(command) {
        return true;
    }
    match command.kind() {
        Kind::Local => true,
        _ => cfg!(windows),
    }
}
fn capabilities() -> Value {
    let rows = Command::ALL
        .iter()
        .map(|&cmd| {
            let (risk, requires) = match cmd.kind() {
                Kind::Local => ("read", "local"),
                Kind::Read if saved(cmd) => ("read", "saved_default_profile"),
                Kind::Read => ("read", "paired_windows_desktop"),
                Kind::Control => ("control", "paired_windows_desktop"),
                Kind::Proposal => ("request_review", "paired_windows_desktop_confirmation"),
                Kind::PlanOnly => ("read", "paired_windows_desktop"),
                Kind::Handoff => ("guided_handoff", "paired_windows_desktop_confirmation"),
            };
            json!({
                "command": cmd.name(), "supported": available(cmd), "class": risk,
                "requires": requires, "description": cmd.description(), "mcp": mcp::allowed(cmd),"mcp_request_review":mcp::requestable(cmd)
            })
        })
        .collect::<Vec<_>>();
    json!({"platform":std::env::consts::OS,"commands":rows})
}
fn execute(req: Request) -> Answer {
    req.validate()?;
    let cmd = req.command;
    if !available(cmd) {
        return Err(Fault::Unsupported);
    }
    match cmd {
        _ if saved(cmd) => {
            let dirs =
                directories::ProjectDirs::from("", "", "PresSense").ok_or(Fault::Unavailable)?;
            saved_summary(dirs.config_dir(), cmd)
        }
        Command::Version => Ok(json!({"version":VERSION,"build":BUILD,"protocol":1})),
        Command::Capabilities => Ok(capabilities()),
        Command::Doctor => {
            let exe = std::env::current_exe().map_err(|_| Fault::Internal)?;
            let present = |name: &str| {
                exe.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX))
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file())
            };
            Ok(
                json!({"desktop_present":present("pressense-desktop"),"helper_present":present("pressense"),"devices_probed":false}),
            )
        }
        Command::Firmware | Command::Verify => {
            let exe = std::env::current_exe().map_err(|_| Fault::Internal)?;
            let assets = bundle::Assets::open(&exe).map_err(|_| Fault::Mismatch)?;
            if cmd == Command::Firmware {
                return Ok(json!({"index_verified":true,"board_probed":false}));
            }
            let targets = ["esp32s3", "esp32c3"];
            for target in targets {
                for (name, limit) in bundle::PAYLOADS {
                    assets
                        .checked(&format!("{target}/{name}"), limit)
                        .map_err(|_| Fault::Mismatch)?;
                }
            }
            Ok(json!({"payloads_verified":targets,"board_probed":false}))
        }
        Command::Effects => Ok(json!({"effects":effects::OPTIONS})),
        Command::Tune => Ok(
            json!({"page":"Tune","steps":["Schedule posture changes before capture in a simulator or use a connected radar.","Keep Tune focused. Capture all four postures in the same preview session.","Fit a draft. Verify with a fresh sequence, ending seated after Return.","Review the verdict and wake requirements before applying."]}),
        ),
        _ => remote(req),
    }
}
#[cfg(windows)]
fn remote(req: Request) -> Answer {
    let pipe = pipe::Pipe::open(false)?;
    pipe.send(&req)?;
    let reply = pipe.read::<Answer>(4000).map_err(|e| {
        if matches!(
            req.command.kind(),
            Kind::Control | Kind::Proposal | Kind::Handoff
        ) {
            Fault::Unknown
        } else {
            e
        }
    })?;
    if pipe.send(&true).is_err() && req.command == Command::Acquire && reply.is_ok() {
        return Err(Fault::Unknown);
    }
    reply
}
#[cfg(not(windows))]
fn remote(_: Request) -> Answer {
    Err(Fault::Unsupported)
}

fn usage() {
    println!("pressensectl COMMAND [--json]\npressensectl monitor watch --format ndjson [--count 1..60]\npressensectl display awake acquire --seconds 1..900\npressensectl display awake release --lease ID\npressensectl mcp serve --stdio [--policy read-only|request-review]");
    #[cfg(windows)]
    println!("config diff|plan|apply --absence-ms 1000..3600000\nalert plan|apply --lead-seconds 1..3600\ninput plan|scan|switch|cycle --slot 1..6\nconfig rollback --revision NUMBER\nreview status --request ID\nRequests marked [review] require desktop confirmation. [guided] opens a workflow after confirmation and leaves the action to you.");
    for &cmd in Command::ALL.iter().filter(|&&cmd| available(cmd)) {
        let review = match cmd.kind() {
            Kind::Handoff => "[guided] ",
            Kind::Proposal => "[review] ",
            _ => "",
        };
        println!("  {:26} {review}{}", cmd.name(), cmd.description())
    }
}
fn parse(args: &[String]) -> Result<Request, Fault> {
    let split = args
        .iter()
        .position(|a| a.starts_with("--"))
        .unwrap_or(args.len());
    let name = args[..split].join(" ");
    let command = Command::ALL
        .iter()
        .copied()
        .find(|c| c.name() == name)
        .ok_or(Fault::Invalid)?;
    let mut req = Request::new(command);
    match &args[split..] {
        [] => {}
        [key, value] if key == "--seconds" => {
            req.seconds = Some(value.parse().map_err(|_| Fault::Invalid)?)
        }
        [key, value] if key == "--absence-ms" => {
            req.edit = Some(Edit::AbsenceMs(value.parse().map_err(|_| Fault::Invalid)?))
        }
        [key, value] if key == "--lead-seconds" => {
            req.edit = Some(Edit::LeadSeconds(
                value.parse().map_err(|_| Fault::Invalid)?,
            ))
        }
        [key, value] if key == "--slot" => {
            req.edit = Some(Edit::Slot(value.parse().map_err(|_| Fault::Invalid)?))
        }
        [key, value] if key == "--revision" => {
            req.edit = Some(Edit::Revision(value.parse().map_err(|_| Fault::Invalid)?))
        }
        [key, value] if key == "--request" => req.edit = Some(Edit::ReviewId(value.clone())),
        [key, value] if key == "--lease" => req.lease = Some(value.clone()),
        _ => return Err(Fault::Invalid),
    }
    req.validate()?;
    Ok(req)
}
fn run() -> Result<u8, Fault> {
    let mut args = std::env::args_os()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| Fault::Invalid))
        .collect::<Result<Vec<_>, _>>()?;
    let structured = args
        .iter()
        .position(|s| s == "--json")
        .map(|i| args.remove(i))
        .is_some();
    if !structured && (args.is_empty() || args == ["--help"]) {
        usage();
        return Ok(0);
    }
    if !structured
        && (args == ["mcp", "serve", "--stdio"]
            || args == ["mcp", "serve", "--stdio", "--policy", "read-only"]
            || args == ["mcp", "serve", "--stdio", "--policy", "request-review"])
    {
        mcp::serve(
            io::stdin().lock(),
            io::stdout().lock(),
            args.last().is_some_and(|arg| arg == "request-review"),
        )
        .map_err(|_| Fault::Internal)?;
        return Ok(0);
    }
    if !structured
        && args.starts_with(&[
            "monitor".into(),
            "watch".into(),
            "--format".into(),
            "ndjson".into(),
        ])
    {
        let count = match &args[4..] {
            [] => 10,
            [key, n] if key == "--count" => n.parse::<u32>().map_err(|_| Fault::Invalid)?,
            _ => return Err(Fault::Invalid),
        };
        if !(1..=60).contains(&count) {
            return Err(Fault::Invalid);
        }
        let start = Instant::now();
        for i in 0..count {
            let answer = execute(Request::new(Command::Monitor));
            let code = answer.as_ref().err().copied();
            let mut item = envelope("monitor watch", answer);
            item["sequence"] = json!(i + 1);
            item["elapsed_ms"] = json!(start.elapsed().as_millis());
            writeln!(io::stdout(), "{}", item).map_err(|_| Fault::Internal)?;
            if let Some(e) = code {
                return Ok(e as u8);
            }
            if i + 1 < count {
                std::thread::sleep(Duration::from_secs(1))
            }
        }
        return Ok(0);
    }
    if args == ["--version"] {
        args[0] = "version".into()
    }
    let req = parse(&args)?;
    let name = req.command.name();
    let answer = execute(req);
    let code = answer.as_ref().err().map_or(0, |e| *e as u8);
    if structured {
        println!("{}", envelope(name, answer))
    } else {
        match answer {
            Ok(value) => {
                for (key, v) in value.as_object().ok_or(Fault::Internal)? {
                    println!(
                        "{}: {}",
                        key.replace('_', " "),
                        v.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("{v:#}"))
                    )
                }
            }
            Err(e) => eprintln!("{}", e.message()),
        }
    }
    Ok(code)
}
fn main() -> ExitCode {
    match run() {
        Ok(code) => code.into(),
        Err(e) => {
            if std::env::args_os().any(|a| a == "--json" || a == "ndjson") {
                println!("{}", envelope("invalid", Err(e)))
            } else {
                eprintln!("{}", e.message())
            }
            (e as u8).into()
        }
    }
}

#[test]
fn saved_view_does_not_create_a_profile_or_follow_missing_files() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(
        saved_summary(root.path(), Command::Config),
        Err(Fault::Unavailable)
    );
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    let path = root.path().join("presence.conf");
    std::fs::write(&path, "camera_device=user-private\n").unwrap();
    assert_eq!(
        saved_summary(root.path(), Command::Camera).unwrap()["configured"],
        true
    );
    std::fs::write(&path, vec![b'x'; 8193]).unwrap();
    assert_eq!(
        saved_summary(root.path(), Command::Config),
        Err(Fault::Unavailable)
    );
}
