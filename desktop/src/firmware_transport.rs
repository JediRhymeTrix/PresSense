use super::{Board, Path, AtomicBool, Duration, setup_runtime};
use crate::lab::{get, log, set};
use serde_json::{json, Value};
use std::time::Instant;
use setup_runtime::{delay, sha};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const PARTITION_SHA: &str = "7f00b6c042a89b15b0cac534f82ed988caf29278ff5700b0c511eb1b5bb7c820";

pub(super) fn package(root: &Path, board: Board) -> Result<Vec<u8>, String> {
    let read = |name: &str| std::fs::read(root.join(name)).map_err(|_| "A staged firmware resource is missing.");
    let doc: Value = serde_json::from_slice(&read("firmware.json")?).map_err(|_| "Invalid firmware manifest.")?;
    let (chip, size) = if board == Board::S3 { (9, 4194304) } else { (5, 2097152) };
    let files = doc["files"].as_array().ok_or("Missing firmware images.")?;
    if files.len() != 3 || doc["schema"] != 1 || doc["version"] != VERSION ||
        doc["target"] != board.target() || doc["board"] != "supermini-4m" ||
        doc["physical_flash_bytes"] != 4194304 || doc["image_flash_bytes"] != size {
        return Err("The selected board and this firmware package disagree.".into());
    }
    for (offset, name) in [(0,"bootloader/bootloader.bin"),(32768,"partition_table/partition-table.bin"),(65536,"pressense_bridge.bin")] {
        let meta = files.iter().find(|f| f["offset"] == offset && f["path"] == name).ok_or("Unexpected image layout.")?;
        let bytes = read(name)?;
        if meta["size"] != bytes.len() || meta["sha256"] != sha(&bytes) {
            return Err("A firmware image failed its SHA-256 check.".into());
        }
        match offset {
            0 if bytes.len() < 24 || bytes.len() > 32768 || bytes[0] != 0xe9 || bytes[12] != chip ||
                bytes[13] != 0 || bytes[2] != 2 || (bytes[3] >> 4) != (size >> 21) as u8 =>
                return Err("The bootloader does not match the selected board.".into()),
            32768 if bytes.len() != 3072 || sha(&bytes) != PARTITION_SHA =>
                return Err("Expected the intact stock PresSense partition map.".into()),
            65536 if board.verify_app(&bytes,VERSION) => return Ok(bytes),
            _ => {}
        }
    }
    Err("The firmware descriptor does not match the selected board.".into())
}

#[derive(PartialEq)]
struct Factory {
    board: Board,
    state: &'static str,
    version: Option<&'static str>,
}

fn factory() -> Factory {
    let firmware = get("firmware", "ready");
    let board = if firmware == "wrong-board" || get("usb", "ready") == "wrongchip" {Board::C3} else {Board::S3};
    let (state, version) = match firmware.as_str() {
        "blank" => ("blank", None),
        "foreign" | "missing" => ("foreign", None),
        "old" => ("pressense", Some("0.2.0-alpha.12")),
        "newer" => ("pressense", Some("0.2.0-alpha.14")),
        _ => ("pressense", Some(VERSION))
    };
    Factory { board, state, version }
}

fn detached() -> bool {
    !matches!(get("usb","ready").as_str(),"ready"|"multiple"|"manual"|"wrongchip"|"wrongsize"|"busy"|"changed")
        || get("radar","sit") == "unplugged"
}

struct Session<'a> {
    start: Instant,
    limit: Duration,
    cancel: &'a AtomicBool,
    steps: Vec<Value>,
    phase: &'static str,
    write: &'static str,
}

impl Session<'_> {
    fn step(&mut self, phase: &'static str, ms: u64) -> Result<(), String> {
        self.phase = phase;
        self.steps.push(json!({"phase": phase, "ms": self.start.elapsed().as_millis() as u64}));
        log(&format!("firmware {phase} {}",self.write));
        let now = Instant::now();
        loop {
            if detached() { return Err("The selected port changed during setup. Re-identify it before trying again.".into()); }
            if self.start.elapsed() >= self.limit { return Err("The setup step timed out. Check the connection before retrying.".into()); }
            let left = Duration::from_millis(ms).saturating_sub(now.elapsed());
            if left.is_zero() { return Ok(()); }
            delay((left.as_millis() as u64).clamp(1,40),self.cancel)?;
        }
    }

    fn health(&mut self) -> Result<Value, String> {
        self.step("heartbeat",0)?;
        let start = Instant::now();
        let mut heartbeat = None;
        let mut reports = 0;
        let mut next_query = 0;
        let cadence = || get("frame_ms","100").parse::<u64>().unwrap_or(100).clamp(25,2000);
        let mut next_frame = cadence();
        while start.elapsed() < Duration::from_secs(6) {
            let ms = start.elapsed().as_millis() as u64;
            let radar = get("radar","sit");
            let fw = get("firmware","ready");
            let b = factory();
            let running = b.version.is_some() && !matches!(fw.as_str(),"silent"|"invalid");
            let valid = running && fw != "waiting" && !matches!(radar.as_str(),"absent"|"stale"|"invalid"|"basic")
                && !(radar == "interrupted" && ms < 600) && !(radar == "reconnect" && ms < 2000);
            if ms >= next_query {
                next_query = ms + 750;
                if running {
                    heartbeat = Some(json!({"bridge":true,"target":b.board.target(),"version":b.version,
                        "radar_mode":if valid {"ready"} else {"waiting"}}));
                }
            }
            if ms >= next_frame {
                next_frame = ms + cadence();
                if valid { reports += 1; }
            }
            if heartbeat.is_some() && reports >= 2 { break; }
            delay(20,self.cancel)?;
            if detached() { return Err("The selected port changed during setup. Re-identify it before trying again.".into()); }
        }
        let mut response = heartbeat.unwrap_or(json!({"bridge":false}));
        response["reports"] = json!(reports);
        Ok(response)
    }

    fn perform(&mut self, operation:&str, args:&[&str]) -> Result<Value, String> {
        let arg = |key:&str| args.windows(2).find(|s|s[0]==key).map(|s|s[1]);
        let has = |key:&str| args.contains(&key);
        let writing=matches!(operation,"provision"|"recover"|"update");
        if !writing && !matches!(operation,"health"|"inspect") {return Err("Unsupported bridge maintenance operation.".into());}
        self.step("usb_select",35)?;
        if arg("--port") != Some("COM42") {return Err("Refresh the USB list and identify the selected board again.".into());}
        let usb_id=||sha(if get("usb","ready")=="changed"{b"fixture-usb-b"}else{b"fixture-usb-a"});
        let usb=usb_id();
        if writing && arg("--expected-usb")!=Some(&usb) {return Err("The USB interface changed after inspection. Refresh the list and identify the board again.".into());}
        self.step("open_port",40)?;
        if get("usb","ready")=="busy" {return Err("Virtual port busy. Set USB to ready in Virtual workstation and retry.".into());}
        self.step("usb_recheck",15)?;
        if operation=="health" {return self.health()}
        let auto=has("--auto-boot");
        self.step(if auto {"rom_auto"} else {"rom_manual"},if auto {920} else {420})?;
        if auto && get("usb","ready")=="manual" {return Err("Manual entry requested. Choose Retry in BOOT mode for the virtual board.".into());}
        self.step("chip_flash",120)?;
        let b=factory();
        if get("usb","ready")=="wrongsize" {return Err("The ROM did not confirm the expected 4 MiB flash and factory state.".into());}
        let target=b.board.target();
        let device=sha(format!("COM42/{target}/{}/{:?}",b.state,b.version).as_bytes());
        self.step("factory_read",300)?;
        if operation=="inspect" {
            return Ok(json!({"target":target,"flash_mib":4,"state":b.state,"version":b.version,"device":device,"usb":usb}));
        }
        self.step("physical_identity",100)?;
        if !has("--confirm-write") || arg("--target")!=Some(target) || arg("--expected-device")!=Some(&device) ||
           arg("--expected-state")!=Some(b.state) || arg("--expected-version")!=b.version {
            return Err("The current factory image or partition map changed after inspection. No flash was written; identify and confirm again.".into());
        }
        let (offered,image)=if operation=="update" {
            let v=arg("--version").ok_or("Missing version.")?;
            let bytes=std::fs::read(arg("--image").ok_or("Missing image.")?).map_err(|_| "Missing staged image.")?;
            if arg("--sha256")!=Some(&sha(&bytes)) || !b.board.verify_app(&bytes,v) {return Err("The staged app image failed integrity checks.".into());}
            (v,bytes)
        } else {(VERSION,package(Path::new(arg("--package").ok_or("Missing package.")?),b.board)?)};
        let initial=has("--initial-install");
        if operation=="recover" {
            if initial || b.version!=Some(offered) {return Err("Recovery requires the same installed PresSense version as the verified bundle.".into());}
        } else if let Some(v)=b.version {
            let parse=|v:&str|semver::Version::parse(v).map_err(|_|"Invalid firmware version.");
            if initial || parse(offered)?<=parse(v)? {return Err("The installed PresSense firmware is the same version or newer.".into());}
        } else if !initial || operation!="provision" {return Err("Initial installation requires explicit replacement.".into());}
        self.step("ram_loader",430)?;
        self.step("factory_recheck",90)?;
        self.step("flash_preflight",80)?;
        if usb_id()!=usb || factory()!=b {return Err("The selected port changed during setup. Re-identify it before trying again.".into());}
        self.write="may_have_started";
        let ms=get("flash_ms","5000").parse::<u64>().unwrap_or(5000).clamp(100,120000);
        self.step("flash_write",ms/2)?;
        if get("flash","normal")=="interrupt" || usb_id()!=usb {return Err("The selected port changed during setup. Re-identify it before trying again.".into());}
        self.step("flash_verify",ms/2)?;
        let mut simulated_flash=image.clone();
        if get("flash","normal")=="readback" {simulated_flash[40]^=1;}
        self.step("app_readback",240)?;
        if !b.board.verify_app(&simulated_flash,offered) || simulated_flash!=image || factory()!=b || usb_id()!=usb {
            return Err("The recovery app bytes failed readback. Identify the board before retrying.".into());
        }
        self.write="verified";
        self.step("restart",310)?;
        let manual=get("flash","normal")=="reset";
        if manual {self.step("restart_manual",0)?;}
        set("firmware",if manual {"silent"} else if b.board==Board::C3 {"wrong-board"} else {"ready"});
        log("firmware virtual readback complete");
        Ok(json!({"target":target,"flash_mib":4,"version":offered}))
    }
}

pub(super) fn exchange(marker:&Path, operation:&str, args:&[&str], limit:Duration, cancel:&AtomicBool)->Result<Vec<u8>,String>{
    if std::fs::read(marker).ok().as_deref()!=Some(setup_runtime::MARKER) || get("setup","normal")=="broken" {
        return Err("The managed tool is missing a dependency. Reset setup tools and prepare them again.".into());
    }
    delay(45,cancel)?;
    if operation=="runtime-check" {return Ok(br#"{"runtime":"ready"}"#.to_vec());}
    let mut session=Session{start:Instant::now(),limit,cancel,steps:vec![],phase:"package",write:"not_started"};
    let mut result=session.perform(operation,args).unwrap_or_else(|error|json!({"error":error}));
    let reason=match session.phase {
        "open_port"=>"port_busy_or_denied","rom_auto"=>"wrong_boot_mode","usb_select"=>"port_unavailable",
        "flash_write"=>"serial_timeout","app_readback"=>"flash_verify_failed",_=>"guard_refused",
    };
    result["diagnostic"]=json!({"phase":session.phase,"write_state":session.write,"steps":session.steps,"reason":reason});
    serde_json::to_vec(&result).map_err(|_|"The firmware helper returned no result.".into())
}
