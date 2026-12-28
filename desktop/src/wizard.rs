#[cfg(windows)]
#[path = "setup_health_carrier.rs"]
#[allow(dead_code)] // Private process exchange; no native health launch is wired.
pub(crate) mod setup_health_carrier;

#[cfg(test)]
#[path = "setup_owner_adapter.rs"]
mod setup_owner_adapter;
#[cfg(windows)]
#[path = "setup_usb_windows.rs"]
#[allow(dead_code)] // The owner-only provider is not wired to live Setup yet.
pub(crate) mod setup_usb_windows;

#[cfg(any(test, all(windows, any(debug_assertions, pressense_transient))))]
#[path = "view_setup.rs"]
pub(crate) mod view_setup;

#[path = "setup_view.rs"]
pub(crate) mod setup_view;

use std::path::Path;
use std::sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc};
use std::time::Instant;

use eframe::egui;
use semver::Version;

use crate::{firmware::{self, Board, Inspect, Observed}, native, setup_runtime::Assets, updates::Candidate};

enum Job {
    Inspect { port: String, auto: bool },
    Install { port: String, known: Inspect, signed: Option<Candidate>, recovery: bool },
    Health { port: String },
}

enum ResultKind {
    Inspected(Inspect),
    Installed(Board, firmware::VerifiedWrite),
    Health(Observed),
}

enum Event {
    Note(String),
    Done(Box<Result<ResultKind, String>>),
}

struct Task {
    events: mpsc::Receiver<Event>,
    cancel: Arc<AtomicBool>,
    writing: bool,
    started: Instant,
}

// Keep device paths and serial numbers out of reports. A Windows COM name
// identifies a port in the picker, never the chip or firmware.
pub fn port_label(port: &str, index: usize) -> String {
    if port == "simulation" {
        return "Simulated radar bridge".into();
    }
    if let Some(number) = port.strip_prefix("COM") {
        if !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()) {
            return format!("Espressif Serial/JTAG · {port}");
        }
    }
    format!("Espressif USB {}", index + 1)
}

#[derive(Default)]
pub struct Wizard {
    #[cfg(test)]
    recovery_probe: Option<(Board, usize)>,
    pub simulated: bool,
    pub open: bool,
    pub port: String,
    known: Option<Inspect>,
    expected: Option<(Board, String)>,
    task: Option<Task>,
    started: Option<Instant>,
    messages: Vec<String>,
    message: String,
    manual_boot: bool,
    bridge_missing: bool,
    write_unresolved: bool,
    confirmed: bool,
    recovery_confirmed: bool,
    health: Option<bool>,
    heartbeat_only: bool,
    verified: Option<(String, String)>,
}

impl Wizard {
    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn discard_runtime_verification(&mut self) {
        self.verified = None;
        self.health = None;
        self.heartbeat_only = false;
    }

    pub fn source(&self, port: &str) -> crate::validation::Source {
        let verified = if self.health == Some(true) && self.port == port && !self.simulated {
            self.verified.clone()
        } else { None };
        crate::validation::Source { port: port.into(), verified }
    }

    pub fn last_check(&self) -> &'static str {
        match self.health {
            Some(true) if self.simulated => "Last simulated setup check passed. No hardware was checked.",
            Some(false) if self.simulated && self.heartbeat_only =>
                "Simulated heartbeat received, zero fresh radar reports in the example.",
            Some(false) if self.simulated => "The simulated radar check did not pass.",
            Some(true) => "Last setup check passed. The bridge sent a heartbeat and fresh radar reports.",
            Some(false) if self.heartbeat_only => "Radar check failed. Bridge heartbeat received, zero fresh radar reports. Check radar power, common ground, crossed UART and engineering mode.",
            Some(false) => "Last setup check failed. Check the bridge, wiring and radar mode before retrying.",
            None if self.simulated && self.busy() => "Simulated setup is in progress. No hardware is being checked.",
            None if self.simulated => "Choose Validate bridge & radar to practice checking the simulated connection.",
            None if self.busy() => "Setup is in progress. See the current step above.",
            None => "Choose Validate bridge & radar in setup to check the live connection.",
        }
    }

    pub fn busy(&self) -> bool {
        self.task.is_some()
    }

    pub fn start(&mut self, ports: &[String]) {
        *self = Self { simulated: self.simulated, ..Self::default() };
        self.open = true;
        self.started = Some(Instant::now());
        let inventory = if self.simulated { "simulated bridge entries; no USB interfaces checked" }
            else { "matching USB data interfaces" };
        self.log(&format!("PresSense {}; {} {}; {} {inventory}.",
            env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH, ports.len()));
        if let [only] = ports {
            self.port.clone_from(only);
        }
    }

    fn log(&mut self, message: &str) {
        let elapsed = self.started.map(|started| started.elapsed().as_millis()).unwrap_or_default();
        if self.messages.len() == 64 {
            self.messages.remove(1);
        }
        self.messages.push(format!("{elapsed:>7} ms  {message}"));
    }

    fn run(&mut self, job: Job, executable: &Path, root: &Path, ctx: &egui::Context) {
        let writing = matches!(job, Job::Install { .. });
        let (send, events) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        if self.simulated {
            let version = env!("CARGO_PKG_VERSION").to_owned();
            #[cfg(test)]
            if let Some((board, count)) = &mut self.recovery_probe {
                if let Job::Install { port, known, signed, recovery } = &job {
                    assert_eq!(port, "simulation");
                    assert!(*recovery && signed.is_none());
                    known.assert_fixture_binding(*board);
                    *count += 1;
                }
            }
            let result = match job {
                #[cfg(test)]
                Job::Inspect { .. } if self.recovery_probe.is_some() =>
                    ResultKind::Inspected(Inspect::bound_fixture(self.recovery_probe.unwrap().0)),
                #[cfg(test)]
                Job::Install { known, .. } if self.recovery_probe.is_some() =>
                    ResultKind::Installed(known.board, firmware::VerifiedWrite { version, manual_reset: false }),
                Job::Inspect { .. } => ResultKind::Inspected(Inspect::simulated()),
                Job::Install { .. } => ResultKind::Installed(Board::S3, firmware::VerifiedWrite { version, manual_reset: false }),
                Job::Health { .. } => ResultKind::Health(Observed {
                    target: Some(self.expected.as_ref().map_or(Board::S3, |(board, _)| *board).target().into()),
                    version: Some(version), bridge: Some(true),
                    radar_mode: Some("ready".into()), reports: Some(2), state: None, device: None,
                    usb: None, diagnostic: None, error: None, runtime: None, flash_mib: None,
                }),
            };
            self.log("Simulation only. No USB, capture or firmware access.");
            let _ = send.send(Event::Done(Box::new(Ok(result))));
            self.task = Some(Task { events, cancel, writing, started: Instant::now() });
            ctx.request_repaint();
            return;
        }
        let pending = Arc::clone(&cancel);
        let repaint = ctx.clone();
        let executable = executable.to_owned();
        let root = root.to_owned();
        let spawn = std::thread::Builder::new().name("pressense-setup".into()).spawn(move || {
            let mut report = |message: &str| {
                let _ = send.send(Event::Note(message.to_owned()));
                repaint.request_repaint();
            };
            let result = (|| {
                let assets = Assets::open(&executable)?;
                report("Verified setup index against the packaged desktop.");
                let python = assets.python(&root, &pending, &mut report)?;
                match job {
                    Job::Inspect { port, auto } => firmware::inspect(&python, &port, auto, &pending, &mut report)
                        .map(ResultKind::Inspected),
                    Job::Install { port, known, signed, recovery } => {
                        let files = assets.stage_firmware(known.board)?;
                        report("Verified selected firmware resources. Rechecking this chip, flash size and factory state.");
                        let write = firmware::program(&python, &port, &known, files.path(), signed.as_ref(), recovery, &pending, &mut report)?;
                        Ok(ResultKind::Installed(known.board, write))
                    }
                    Job::Health { port } => firmware::health(&python, &port, &pending, &mut report).map(ResultKind::Health),
                }
            })();
            let _ = send.send(Event::Done(Box::new(result)));
            repaint.request_repaint();
        });
        if spawn.is_ok() {
            self.task = Some(Task { events, cancel, writing, started: Instant::now() });
        } else {
            self.message = "Could not start the local setup worker.".into();
            self.log("Could not start the local setup worker.");
        }
    }

    fn inspect(&mut self, executable: &Path, root: &Path, auto: bool, ctx: &egui::Context) {
        self.known = None;
        self.expected = None;
        self.health = None;
        self.confirmed = false;
        self.recovery_confirmed = false;
        self.manual_boot = true;
        self.message = "Preparing tools and reading the ROM. No firmware is written in this step.".into();
        self.log(if auto { "Read-only ROM inspection requested with automatic BOOT entry." }
            else { "Read-only ROM inspection retry in existing BOOT mode." });
        self.run(Job::Inspect { port: self.port.clone(), auto }, executable, root, ctx);
    }

    fn validate(&mut self, executable: &Path, root: &Path, ctx: &egui::Context) {
        if self.bridge_missing || self.write_unresolved {
            return;
        }
        self.confirmed = false;
        self.recovery_confirmed = false;
        self.health = None;
        self.message = "Waiting for a new bridge heartbeat and fresh LD2410C reports.".into();
        self.log("Expected a matching bridge heartbeat and at least two fresh engineering reports.");
        self.run(Job::Health { port: self.port.clone() }, executable, root, ctx);
    }

    fn install(&mut self, candidate: Option<Candidate>, recovery: bool, executable: &Path, root: &Path, ctx: &egui::Context) {
        let authorized = if recovery {
            self.recovery_confirmed && candidate.is_none() &&
                self.known.as_ref().is_some_and(Inspect::recovery_eligible)
        } else { self.confirmed };
        if !authorized || self.port.is_empty() || self.busy() {
            return;
        }
        let Some(known) = self.known.take() else { return };
        self.write_unresolved = true;
        self.health = None;
        self.confirmed = false;
        self.recovery_confirmed = false;
        self.message = "Writing and verifying firmware. Keep the USB data cable connected.".into();
        let version = candidate.as_ref().map(|item| item.version.to_string())
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").into());
        self.log(&format!("Owner confirmed {} on {}. Expected readback {version}.",
            if recovery { "same-version recovery" } else { "write" }, known.board.label()));
        self.run(Job::Install { port: self.port.clone(), known, signed: candidate, recovery }, executable, root, ctx);
    }

    pub fn advance(&mut self) {
        loop {
            let Some(task) = self.task.as_ref() else { return };
            let result = match task.events.try_recv() {
                Ok(Event::Note(note)) => {
                    self.message.clone_from(&note);
                    self.log(&note);
                    continue;
                }
                Ok(Event::Done(result)) => *result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Err("The setup worker closed before returning a result.".into()),
            };
            let elapsed = task.started.elapsed().as_millis();
            self.task = None;
            self.log(&format!("Step finished after {elapsed} ms."));
            self.message = match result {
                Err(error) => {
                    if self.write_unresolved {
                        self.manual_boot = true;
                    }
                    error
                }
                Ok(ResultKind::Inspected(known)) => {
                    let message = if self.simulated {
                        format!("Simulated {} board identified. Choose Validate bridge & radar to practice a heartbeat check.", known.board.label())
                    } else { format!("ROM verified {} · 4 MiB · {}. ROM identification does not verify a running heartbeat. If BOOT is active, tap RESET without holding BOOT before Validate.", known.board.label(),
                        match (known.state.as_str(), &known.version) {
                            ("pressense", Some(version)) => format!("installed PresSense {version}"),
                            ("blank", _) => "blank factory app".into(),
                            _ => "different firmware".into(),
                        }) };
                    self.bridge_missing = known.state != "pressense";
                    self.write_unresolved = false;
                    self.known = Some(known);
                    self.manual_boot = false;
                    message
                }
                Ok(ResultKind::Installed(board, write)) => {
                    let version = write.version;
                    self.bridge_missing = false;
                    self.write_unresolved = false;
                    self.expected = Some((board, version.clone()));
                    if self.simulated {
                        format!("Practice write for {version} completed. No firmware was written. Continue to the simulated validation.")
                    } else if write.manual_reset {
                        format!("Firmware {version} passed flash readback. Automatic restart failed. Tap RESET without holding BOOT, then validate the bridge and radar. No rewrite is needed.")
                    } else {
                        format!("Firmware {version} passed flash readback. If the board is still in BOOT mode, tap RESET. Reconnect the radar safely, then select Validate bridge & radar.")
                    }
                }
                Ok(ResultKind::Health(observed)) => self.health_result(observed),
            };
            let message = self.message.clone();
            self.log(&message);
        }
    }

    fn health_result(&mut self, observed: Observed) -> String {
        self.heartbeat_only = false;
        let count = observed.reports.unwrap_or(0);
        let Some(target) = observed.target.as_deref().and_then(Board::from_target) else {
            self.health = Some(false);
            if self.simulated {
                return format!("The simulated bridge did not report a heartbeat. Observed {count} example reports.");
            }
            return format!("No bridge heartbeat. Observed {count} valid radar reports. If the device is in BOOT mode, tap RESET. Check the USB data path and firmware version.");
        };
        let Some(version) = observed.version.filter(|value| Version::parse(value).is_ok()) else {
            self.health = Some(false);
            return "Bridge replied with an unrecognized firmware version.".into();
        };
        if self.expected.as_ref().is_some_and(|value| value != &(target, version.clone())) {
            self.health = Some(false);
            return format!("Unexpected bridge. Observed {} firmware {version}. Select the board just set up.", target.label());
        }
        let ready = observed.bridge == Some(true) && count >= 2;
        self.heartbeat_only = count == 0;
        self.health = Some(ready);
        self.verified = ready.then(|| (target.target().to_owned(), version.clone()));
        if self.simulated {
            if ready { format!("Simulated validation passed with {count} example radar reports. No hardware was checked.") }
            else { format!("The simulated radar check failed. Observed {count} fresh radar reports in the example.") }
        } else if ready {
            format!("Verified {} firmware {version} and {count} fresh radar reports. Display settings were not exercised.", target.label())
        } else {
            let reason = if observed.radar_mode.as_deref() == Some("waiting") {
                "The bridge is waiting for fresh engineering-mode data. Check radar power, shared ground and crossed UART connections."
            } else {
                "Radar reports are missing or stale. Check radar power, data wiring and shared ground."
            };
            format!("Bridge heartbeat received · {} firmware {version}. Observed {count} fresh radar reports. {reason}", target.label())
        }
    }

    fn clear_port_draft(&mut self, changed_port: bool) {
        self.known = None;
        self.confirmed = false;
        self.recovery_confirmed = false;
        self.health = None;
        self.message.clear();
        if changed_port {
            self.bridge_missing = false;
            self.expected = None;
            self.manual_boot = false;
        }
    }

    pub fn draw(
        &mut self, ui: &mut egui::Ui, ctx: &egui::Context, executable: &Path, root: &Path,
        ports: &[String], signed: &mut Option<Candidate>, refresh: &mut bool,
    ) -> Option<String> {
        if !self.open { return None; }
        let busy = self.busy();
        *refresh = false;
        for intent in setup_view::port_selector(ui, ports, &self.port, busy, self.simulated).into_iter().flatten() {
            match intent {
                setup_view::PortIntent::Select(index) => {
                    if let Some(port) = ports.get(index).filter(|port| **port != self.port) {
                        self.port.clone_from(port);
                        self.clear_port_draft(true);
                    }
                }
                setup_view::PortIntent::Refresh => {
                    *refresh = true;
                    self.clear_port_draft(false);
                }
            }
        }
        if !self.simulated {
            setup_view::identification_help(ui, busy, self.known.is_some(), self.write_unresolved,
                self.health.is_some(), !ports.is_empty(), self.manual_boot);
        }
        let selected = ports.contains(&self.port);
        if self.expected.is_some() && !busy && !self.simulated {
            ui.label("Unplug power before reconnecting radar wiring. Apply power after checking GPIO4 RX, GPIO5 TX, common ground and a stable 5 V radar supply. Tap RESET if the board stayed in BOOT mode.");
        }
        if self.write_unresolved && !busy {
            ui.label("The last write was not verified. Identify the board again before writing or testing the radar.");
        } else if self.bridge_missing && !busy {
            ui.label("The inspected board has no PresSense bridge firmware. Complete the firmware install before testing the radar.");
        }
        let mut use_port = None;
        if let Some(task) = &self.task {
            ui.spinner();
            if task.writing {
                ui.label(if self.simulated { "Simulating a firmware write. No device is connected." }
                    else { "A write may be in progress. Leave the board connected until readback completes." });
            } else if ui.button("Cancel check").clicked() {
                task.cancel.store(true, Ordering::Release);
            }
        }
        if !self.message.is_empty() {
            let color = match self.health {
                Some(true) => egui::Color32::from_rgb(123, 228, 198),
                Some(false) => egui::Color32::from_rgb(249, 196, 122),
                None => ui.visuals().text_color(),
            };
            ui.label(egui::RichText::new(&self.message).strong().color(color));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(selected && !busy, egui::Button::new("Identify and check board")).clicked() {
                self.inspect(executable, root, true, ctx);
            }
            if self.manual_boot && ui.add_enabled(selected && !busy, egui::Button::new(
                if self.simulated { "Retry simulated identification" } else { "Retry in BOOT mode" })).clicked() {
                self.inspect(executable, root, false, ctx);
            }
            if ui.add_enabled(selected && !busy && !self.bridge_missing && !self.write_unresolved,
                egui::Button::new("Validate bridge & radar")).clicked() {
                self.validate(executable, root, ctx);
            }
            if self.health == Some(true) && ui.add_enabled(selected && !busy, egui::Button::new("Use this bridge")).clicked() {
                use_port = Some(self.port.clone());
            }
        });
        if let Some(known) = &self.known {
            let bundled = Version::parse(env!("CARGO_PKG_VERSION")).expect("desktop manifest version");
            let installed = known.installed();
            let is_update = known.state == "pressense";
            let begun = !is_update || installed.as_ref().is_some_and(|version| version < &bundled);
            let signed_available = signed.as_ref().is_some_and(|item|
                item.channel == crate::updates::Channel::Firmware && item.target == known.board.target() &&
                installed.as_ref().is_some_and(|version| version < &item.version));
            ui.label(if self.simulated { "This is a firmware practice scenario. Nothing is written to a real device." }
            else { match known.state.as_str() {
                "blank" => "Initial install writes the bootloader, factory partition table and bridge app.",
                "foreign" => "Initial install replaces the existing factory firmware. Copy it with its own tools first if you need to preserve it.",
                _ => "An update replaces only the PresSense factory app. The layout and current version are verified again.",
            } });
            let recovery_available = known.recovery_eligible();
            if begun || signed_available {
                ui.add_enabled(!busy, egui::Checkbox::new(&mut self.confirmed,
                    if self.simulated { "Confirm the simulated firmware write." }
                    else { "I confirm this board and firmware write. The radar is disconnected and the USB connection is secure." }));
            } else {
                ui.label(if self.simulated { "The simulated version is current. Practice validation without a write." }
                    else { "The installed version is equal or newer. Tap RESET and validate without writing." });
            }
            if begun && ui.add_enabled(self.confirmed && selected && !busy,
                egui::Button::new(if self.simulated { format!("Practice write of {bundled}") }
                    else { format!("Write bundled {bundled}") })).clicked()
            {
                self.install(None, false, executable, root, ctx);
            }
            if signed_available && ui.add_enabled(self.confirmed && selected && !busy,
                egui::Button::new(if self.simulated { "Practice update" } else { "Apply verified signed update" })).clicked()
            {
                self.install(signed.take(), false, executable, root, ctx);
            }
            if recovery_available {
                ui.collapsing("Advanced firmware recovery", |ui| {
                    ui.label(if self.simulated { "Practice recovering the simulated bridge. No firmware will be written." }
                        else { "Rewrites only the matching factory app. A working bridge with no fresh radar reports can still have a wiring or radar-mode problem." });
                    ui.add_enabled(!busy, egui::Checkbox::new(&mut self.recovery_confirmed,
                        if self.simulated { "Confirm the simulated same-version recovery." }
                        else { "I confirm a same-version recovery write to this board. The radar is disconnected and USB is secure." }));
                    if ui.add_enabled(self.recovery_confirmed && selected && !busy,
                        egui::Button::new(if self.simulated { "Practice recovery write" } else { "Reflash current firmware" })).clicked() {
                        self.install(None, true, executable, root, ctx);
                    }
                });
            }
        }
        ui.collapsing("Setup report", |ui| {
            let report = format!("{}PresSense setup\n{}\n", if self.simulated { "SIMULATION · " } else { "" }, self.messages.join("\n"));
            if ui.button("Copy redacted report").clicked() {
                ctx.copy_text(report.clone());
            }
            if ui.button("Save redacted report").clicked() {
                self.message = match native::save_file(&root.join("setup-report.txt"), report.as_bytes()) {
                    Ok(()) => "Saved setup-report.txt in the local PresSense profile.".into(),
                    Err(_) => "The setup report could not be saved. Copy it from this screen instead.".into(),
                };
            }
            ui.label("The report excludes USB identifiers, file paths and raw radar readings.");
            ui.add(egui::Label::new(egui::RichText::new(report).monospace()).wrap());
        });
        if !self.simulated && ui.add_enabled(!busy, egui::Button::new("Reset setup tools")).clicked() {
            self.message = match crate::setup_runtime::reset(root) {
                Ok(()) => "The app-managed environment was reset. The next check will prepare it again.".into(),
                Err(error) => error,
            };
            self.known = None;
            self.confirmed = false;
            self.recovery_confirmed = false;
        }
        use_port
    }
}

pub fn packaged_smoke(executable: &Path, root: &Path) -> Result<(), String> {
    let assets = Assets::open(executable)?;
    let s3 = assets.stage_firmware(Board::S3)?;
    let c3 = assets.stage_firmware(Board::C3)?;
    let cancel = AtomicBool::new(false);
    let python = assets.python(root, &cancel, &mut |note| println!("{note}"))?;
    firmware::runtime_check(&python, &cancel)?;
    firmware::contract_test(&python, s3.path(), c3.path(), &cancel)?;
    println!("Packaged setup verified both firmware targets, its runtime and the Espressif flash contract");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unverified_setup_and_inventory_distinguish_practice_from_live() {
        let mut simulated = Wizard { simulated: true, ..Wizard::default() };
        let mut live = Wizard::default();
        let original = "Choose Validate bridge & radar in setup to check the live connection.";
        let practice = "Choose Validate bridge & radar to practice checking the simulated connection.";
        assert_eq!(live.last_check(), original);
        assert_eq!(simulated.last_check(), practice);
        live.start(&["fixture".into()]);
        simulated.start(&["simulation".into()]);
        assert!(live.messages[0].ends_with("1 matching USB data interfaces."));
        assert!(simulated.messages[0].ends_with("1 simulated bridge entries; no USB interfaces checked."));
        simulated.validate(Path::new("unused"), Path::new("unused"), &egui::Context::default());
        assert_eq!(simulated.last_check(), "Simulated setup is in progress. No hardware is being checked.");
        simulated.advance();
        assert!(simulated.last_check().contains("No hardware was checked"));
        // Refresh uses this same reset and must not return to live guidance.
        simulated.clear_port_draft(false);
        assert_eq!(simulated.last_check(), practice);
        assert_eq!(live.last_check(), original);
    }

    fn reading(bridge: bool, reports: u16, target: Option<&str>) -> Observed {
        Observed {
            target: target.map(str::to_owned), flash_mib: None,
            version: Some("0.2.0-alpha.7".into()), state: None, device: None,
            usb: None, diagnostic: None, error: None, runtime: None, bridge: Some(bridge),
            radar_mode: Some("waiting".into()), reports: Some(reports),
        }
    }

    impl Wizard {
        pub(crate) fn fixture_verified_source(&mut self, port: &str, board: &str, version: &str) {
            assert!(!self.busy());
            self.port = port.into();
            self.verified = Some((board.into(), version.into()));
            self.health = Some(true);
        }

        pub(crate) fn mock_rom(&mut self, board: Board) {
            assert!(self.simulated && !self.busy());
            self.recovery_probe = Some((board, 0));
        }

        pub(crate) fn assert_recoveries(&self, count: usize) {
            let (board, observed) = self.recovery_probe.unwrap();
            assert_eq!(observed, count);
            if count != 0 && !self.busy() {
                assert_eq!(self.expected, Some((board, env!("CARGO_PKG_VERSION").to_owned())));
                self.assert_recovery_cleared();
            }
        }

        pub(crate) fn assert_recovery_armed(&self) {
            assert!(self.simulated && self.recovery_confirmed && !self.busy());
            assert!(self.known.as_ref().is_some_and(Inspect::recovery_eligible));
        }

        pub(crate) fn assert_recovery_cleared(&self) {
            assert!(!self.recovery_confirmed && !self.confirmed && self.known.is_none());
        }

        pub(crate) fn replace_simulated_health_with_heartbeat_only(&mut self) {
            assert!(self.simulated);
            let task = self.task.as_mut().unwrap();
            assert!(matches!(task.events.try_recv(), Ok(Event::Done(result))
                if matches!(*result, Ok(ResultKind::Health(_)))));
            let (send, events) = mpsc::channel();
            let mut observed = reading(true, 0, Some("esp32s3"));
            observed.version = Some(env!("CARGO_PKG_VERSION").into());
            send.send(Event::Done(Box::new(Ok(ResultKind::Health(observed))))).unwrap();
            task.events = events;
        }
    }

    #[test]
    fn simulated_wizard_uses_production_consent_without_a_runtime() {
        let mut wizard = Wizard { simulated: true, ..Default::default() };
        let ctx = egui::Context::default();
        let absent = Path::new("no-device-or-runtime");
        wizard.start(&["simulation".into()]);
        wizard.inspect(absent, absent, true, &ctx);
        wizard.advance();
        assert!(wizard.known.as_ref().is_some_and(Inspect::recovery_eligible));
        wizard.install(None, true, absent, absent, &ctx);
        assert!(!wizard.busy());
        wizard.recovery_confirmed = true;
        wizard.install(None, true, absent, absent, &ctx);
        wizard.advance();
        assert!(!wizard.write_unresolved && wizard.expected.is_some());
        wizard.validate(absent, absent, &ctx);
        wizard.advance();
        assert_eq!(wizard.health, Some(true));
    }

    #[test]
    fn setup_selects_a_unique_port_without_starting_rom_entry() {
        let mut wizard = Wizard::default();
        wizard.start(&["one".into()]);
        assert_eq!(wizard.port, "one");
        assert!(wizard.open && !wizard.busy() && !wizard.manual_boot);
        wizard.start(&["one".into(), "two".into()]);
        assert!(wizard.port.is_empty() && !wizard.busy());
        wizard.start(&[]);
        assert!(wizard.port.is_empty() && !wizard.busy());
    }

    #[test]
    fn recovery_requires_a_separate_confirmation_and_identified_board() {
        let mut wizard = Wizard { port: "fixture".into(), confirmed: true, ..Wizard::default() };
        let ctx = egui::Context::default();
        wizard.install(None, true, Path::new("unreachable"), Path::new("unreachable"), &ctx);
        assert!(!wizard.busy() && !wizard.write_unresolved);
        wizard.recovery_confirmed = true;
        wizard.install(None, true, Path::new("unreachable"), Path::new("unreachable"), &ctx);
        assert!(!wizard.busy() && !wizard.write_unresolved);
    }

    #[test]
    fn failed_restart_preserves_verified_write_and_requests_reset() {
        let (send, events) = mpsc::channel();
        let write = firmware::VerifiedWrite { version: "0.2.0-alpha.8".into(), manual_reset: true };
        send.send(Event::Done(Box::new(Ok(ResultKind::Installed(Board::S3, write))))).unwrap();
        let mut wizard = Wizard {
            write_unresolved: true,
            bridge_missing: true,
            task: Some(Task {
                events,
                cancel: Arc::new(AtomicBool::new(false)),
                writing: true,
                started: Instant::now(),
            }),
            ..Wizard::default()
        };
        wizard.advance();
        assert!(!wizard.write_unresolved && !wizard.bridge_missing && !wizard.confirmed);
        assert_eq!(wizard.expected, Some((Board::S3, "0.2.0-alpha.8".into())));
        assert!(wizard.message.contains("Tap RESET"));
        assert!(wizard.health.is_none());
    }

    #[test]
    fn port_labels_follow_com_names_across_reordering() {
        assert_eq!(port_label("COM9", 0), port_label("COM9", 2));
        assert_eq!(port_label("COM19", 0), "Espressif Serial/JTAG · COM19");
        assert!(!port_label("/dev/serial/by-id/private", 0).contains("private"));
        assert_eq!(port_label("simulation", 0), "Simulated radar bridge");
    }

    #[test]
    fn legacy_ready_status_still_requires_fresh_reports() {
        let mut wizard = Wizard::default();
        for count in [0, 1, 2] {
            let mut old = reading(true, count, Some("esp32s3"));
            old.radar_mode = Some("ready".into());
            let message = wizard.health_result(old);
            assert_eq!(wizard.health, Some(count >= 2));
            assert!(!message.contains("acknowledged"));
            assert_eq!(message.contains("Verified"), count >= 2);
        }
    }

    #[test]
    fn setup_reports_bridge_and_radar_as_separate_outcomes() {
        let mut wizard = Wizard {
            expected: Some((Board::S3, "0.2.0-alpha.7".into())),
            ..Wizard::default()
        };
        wizard.port = "A".into();
        assert!(wizard.health_result(reading(false, 3, None)).contains("No bridge heartbeat"));
        assert_eq!(wizard.health, Some(false));
        assert!(wizard.health_result(reading(true, 3, Some("esp32c3"))).contains("Unexpected bridge"));
        assert_eq!(wizard.health, Some(false));
        assert!(wizard.health_result(reading(true, 0, Some("esp32s3"))).contains("waiting for fresh engineering-mode data"));
        assert_eq!(wizard.health, Some(false));
        assert!(wizard.last_check().contains("failed"));
        assert!(wizard.last_check().contains("heartbeat received, zero fresh"));
        wizard.health_result(reading(false, 0, None));
        assert!(!wizard.last_check().contains("heartbeat received"));
        assert!(wizard.health_result(reading(true, 2, Some("esp32s3"))).contains("fresh radar reports"));
        assert_eq!(wizard.source("A").verified, Some(("esp32s3".into(), "0.2.0-alpha.7".into())));
        assert!(wizard.source("B").verified.is_none());
        assert_eq!(wizard.health, Some(true));
        assert!(wizard.last_check().contains("passed"));
        wizard.start(&["A".into()]);
        assert!(wizard.source("A").verified.is_none());
    }
}
