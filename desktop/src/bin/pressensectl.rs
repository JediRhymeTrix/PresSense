#[path = "../control.rs"]
#[allow(dead_code)]
mod control;
#[path = "../effects.rs"]
mod effects;
#[path = "../mcp.rs"]
mod mcp;
use control::*;
use serde_json::{json, Value};
use std::{
    io::{self, Write},
    process::ExitCode,
    time::{Duration, Instant},
};

fn available(command: Command) -> bool {
    match command.kind() {
        Kind::Local => true,
        Kind::Review => false,
        _ => cfg!(windows),
    }
}
fn capabilities() -> Value {
    let rows = Command::ALL
        .iter()
        .map(|&cmd| {
            let (risk, requires) = match cmd.kind() {
                Kind::Local => ("read", "local"),
                Kind::Read => ("read", "paired_windows_desktop"),
                Kind::Control => ("control", "paired_windows_desktop"),
                Kind::Review => ("attended", "desktop_ui"),
            };
            json!({
                "command": cmd.name(), "supported": available(cmd), "class": risk,
                "requires": requires, "description": cmd.description(), "mcp": mcp::allowed(cmd)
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
        if req.command.kind() == Kind::Control {
            Fault::Unknown
        } else {
            e
        }
    })?;
    let _ = pipe.send(&true);
    reply
}
#[cfg(not(windows))]
fn remote(_: Request) -> Answer {
    Err(Fault::Unsupported)
}

fn usage() {
    println!("pressensectl COMMAND [--json]\npressensectl monitor watch --format ndjson [--count 1..60]\npressensectl display awake acquire --seconds 1..900\npressensectl display awake release --lease ID\npressensectl mcp serve --stdio [--policy read-only]");
    for &cmd in Command::ALL.iter().filter(|&&cmd| available(cmd)) {
        println!("  {:26} {}", cmd.name(), cmd.description())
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
            || args == ["mcp", "serve", "--stdio", "--policy", "read-only"])
    {
        mcp::serve(io::stdin().lock(), io::stdout().lock()).map_err(|_| Fault::Internal)?;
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
