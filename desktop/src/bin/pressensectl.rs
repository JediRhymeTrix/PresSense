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
    if command.developer() {
        return cfg!(all(windows, feature = "developer-webhooks-transport"));
    }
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
    json!({"platform":std::env::consts::OS,"commands":rows, "features": {"display.hdr_preference":{"platform_supported":available(Command::HdrStatus), "status":"hdr status", "options":"hdr options", "owner_review":"hdr edit"}}})
}
fn setup(exe: &std::path::Path) -> Result<bundle::Assets, Fault> {
    let directory = bundle::Assets::directory(exe).map_err(|_| Fault::Internal)?;
    if option_env!("PRESSENSE_SETUP_INDEX").is_none()
        && directory
            .symlink_metadata()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        return Err(Fault::Unavailable);
    }
    bundle::Assets::open(exe).map_err(|_| Fault::Mismatch)
}

const TARGETS: [&str; 2] = ["esp32s3", "esp32c3"];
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
            let firmware_setup = match setup(&exe) {
                Ok(_) => "index_verified",
                Err(Fault::Unavailable) => "omitted",
                Err(_) => "invalid",
            };
            Ok(
                json!({"desktop_present":present("pressense-desktop"),"helper_present":present("pressense"),"devices_probed":false,"firmware_setup":firmware_setup}),
            )
        }
        Command::FirmwarePlan => Ok(
            json!({"board_identified":false,"version":VERSION,"targets":TARGETS,"required":"Identify and check the board in Devices. Follow the layout and version checks before confirming any write.","automatic_write":false}),
        ),
        Command::Firmware | Command::Verify => {
            let exe = std::env::current_exe().map_err(|_| Fault::Internal)?;
            let assets = setup(&exe)?;
            if cmd == Command::Firmware {
                return Ok(json!({"index_verified":true,"board_probed":false}));
            }
            for target in TARGETS {
                for (name, limit) in bundle::PAYLOADS {
                    assets
                        .checked(&format!("{target}/{name}"), limit)
                        .map_err(|_| Fault::Mismatch)?;
                }
            }
            Ok(json!({"payloads_verified":TARGETS,"board_probed":false}))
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

fn usage(scope: &[String]) -> Result<(), Fault> {
    let matches = |name: &str| {
        name.split_whitespace()
            .take(scope.len())
            .eq(scope.iter().map(String::as_str))
    };
    let mut found = false;
    if scope.is_empty() {
        println!("pressensectl COMMAND [--json]\nUse COMMAND --help for details. [review] requires desktop confirmation. [guided] opens a workflow for you to complete.");
    }
    for (name, options) in [
        ("monitor watch", "--format ndjson [--count 1..60]"),
        ("mcp serve", "--stdio [--policy read-only|request-review]"),
    ] {
        if matches(name) {
            println!("pressensectl {name} {options}");
            found = true;
        }
    }
    for &cmd in Command::ALL
        .iter()
        .filter(|&&cmd| cmd != Command::DeveloperMcp && matches(cmd.name())
            && (available(cmd) || !scope.is_empty()))
    {
        use Command::*;
        let options = match cmd {
            Acquire => " --seconds 1..900",
            Release => " --lease ID",
            ConfigDiff | ConfigPlan | ConfigApply => " --absence-ms 1000..3600000 | --pause-media-on-idle true|false | --media-pause-toggle true|false | --media-resume-on-return true|false",
            AlertPlan | AlertApply => " --lead-seconds 1..3600",
            HdrEdit => " --change JSON (see hdr options and hdr-format.md)",
            OledEdit => " --change JSON (screen, remove_screen, rule, update_rule, remove_rule, policy, app, app_mode, override or shortcut; see oled options and oled.md)",
            InputPlan | Scan | Switch | Cycle => " --slot 1..6",
            ConfigRollback => " --revision NUMBER",
            Decision => " --request ID",
            DeveloperEvents | DeveloperStream => " [--cursor TOKEN]",
            _ => "",
        };
        found = true;
        let review = match cmd.kind() {
            Kind::Handoff => "[guided] ",
            Kind::Proposal => "[review] ",
            _ => "",
        };
        let status = if available(cmd) {
            review
        } else {
            "[unavailable on this platform] "
        };
        println!(
            "  {}{options} [--json]  {status}{}",
            cmd.name(),
            cmd.description()
        )
    }
    found.then_some(()).ok_or(Fault::Invalid)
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
        .find(|c| c.name() == name && *c != Command::DeveloperMcp)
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
        [key, value] if key == "--pause-media-on-idle" => {
            req.edit = Some(Edit::PauseMediaOnIdle(value.parse().map_err(|_| Fault::Invalid)?))
        }
        [key, value] if key == "--media-pause-toggle" => {
            req.edit = Some(Edit::MediaPauseToggle(value.parse().map_err(|_| Fault::Invalid)?))
        }
        [key, value] if key == "--media-resume-on-return" => {
            req.edit = Some(Edit::MediaResumeOnReturn(value.parse().map_err(|_| Fault::Invalid)?))
        }
        [key, value] if key == "--lead-seconds" => {
            req.edit = Some(Edit::LeadSeconds(
                value.parse().map_err(|_| Fault::Invalid)?,
            ))
        }
        [key,value] if command==Command::HdrEdit && key=="--change" && value.len()<=2048=>{
            req.edit=Some(Edit::Hdr(serde_json::from_str(value).map_err(|_|Fault::Invalid)?))
        }
        [key,value] if key=="--change" && value.len()<=2048=>{
            req.edit=Some(Edit::Oled(serde_json::from_str(value).map_err(|_|Fault::Invalid)?))
        }
        [key, value] if key == "--slot" => {
            req.edit = Some(Edit::Slot(value.parse().map_err(|_| Fault::Invalid)?))
        }
        [key, value] if key == "--revision" => {
            req.edit = Some(Edit::Revision(value.parse().map_err(|_| Fault::Invalid)?))
        }
        [key, value] if key == "--request" => req.edit = Some(Edit::ReviewId(value.clone())),
        [key, value] if key == "--cursor" => req.edit = Some(Edit::DeveloperCursor(value.clone())),
        [key, value] if key == "--lease" => req.lease = Some(value.clone()),
        _ => return Err(Fault::Invalid),
    }
    req.validate()?;
    Ok(req)
}
#[test]
fn media_flags_are_explicit_and_scoped() {
    let cli = |s: &str| parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
    assert!(matches!(cli("config apply --pause-media-on-idle true").unwrap().edit, Some(Edit::PauseMediaOnIdle(true))));
    assert!(matches!(cli("config plan --media-pause-toggle false").unwrap().edit, Some(Edit::MediaPauseToggle(false))));
    assert!(matches!(cli("config plan --media-resume-on-return true").unwrap().edit, Some(Edit::MediaResumeOnReturn(true))));
    assert!(cli("monitor start --media-resume-on-return true").is_err());

    assert!(cli("config apply --pause-media-on-idle yes").is_err());
    assert!(cli("config apply --pause-media-on-idle true --media-pause-toggle true").is_err());
    assert!(cli("monitor start --media-pause-toggle true").is_err());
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
    if !structured && (args.is_empty() || args.last().is_some_and(|a| a == "--help")) {
        args.pop();
        usage(&args)?;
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
    let (name, answer) = match parse(&args) {
        Ok(req) => (req.command.name(), execute(req)),
        Err(Fault::Invalid) => {
            let name = match args.as_slice() {
                [group, op, ..] if group == "hdr" && op == "edit" => Command::HdrEdit.name(),
                [group, op, ..] if group == "oled" && op == "edit" => Command::OledEdit.name(),
                [group, op, ..] if group == "review" && op == "status" => Command::Decision.name(),
                _ => return Err(Fault::Invalid),
            };
            (name, Err(Fault::Invalid))
        }
        Err(error) => return Err(error),
    };
    let code = answer.as_ref().err().map_or(0, |e| *e as u8);
    if structured {
        println!("{}", envelope(name, answer))
    } else {
        match answer {
            Ok(value) => {
                if let Some(warning) = setup_warning(&value) {
                    eprintln!("{warning}");
                }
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
            Err(e) => eprintln!("{}", e.message(name)),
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
                eprintln!("{}", e.message("invalid"))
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

#[test]
fn developer_cli_cursor_scope_is_explicit_and_strict() {
    let parse = |s: &str| parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
    assert!(parse("developer events").is_ok());
    assert!(parse("developer stream --cursor 0123456789abcdef0123456789abcdef").is_ok());
    assert!(parse("developer events mcp").is_err());
    assert!(parse("developer events --cursor 012X").is_err());
    assert!(parse("monitor start --cursor 0123456789abcdef0123456789abcdef").is_err());
    assert!(parse("developer events --request 0123456789abcdef0123456789abcdef").is_err());
}

#[test]
fn hdr_cli_edits_are_typed_and_never_accept_remote_paths() {
    let parse_change = |body:&str| parse(&["hdr".into(),"edit".into(),"--change".into(),body.into()]);
    let id = "33333333333333333333333333333333";
    assert!(parse_change(&format!(r#"{{"op":"set_override","revision":"{id}","id":"{id}","mode":"dolby_vision"}}"#)).is_ok());
    for invalid in [
        format!(r#"{{"op":"set_override","revision":"{id}","id":"{id}","mode":"auto"}}"#),
        format!(r#"{{"op":"set_managed","revision":"{id}","id":"{id}","enabled":true,"approved":true}}"#),
        format!(r#"{{"op":"add_rule","revision":"{id}","app_id":"C:/foo.exe","display_id":"{id}","mode":"hdr10","enabled":true}}"#),
    ] {
        assert!(parse_change(&invalid).is_err());
    }
}
