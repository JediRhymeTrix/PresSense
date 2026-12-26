use super::{platform::MonitoringMenu, Desktop, Profile, DEFAULT_PROFILE};
use crate::{
    control::{Answer, Command, Fault},
    owner,
};
use eframe::egui;
use serde_json::json;
use std::time::Instant;

fn verified_helper(path: &std::path::Path) -> Result<std::fs::File, Fault> {
    use sha2::{Digest, Sha256};
    use std::os::windows::fs::OpenOptionsExt;
    let expected = option_env!("PRESSENSE_HELPER_SHA256").ok_or(Fault::Mismatch)?;
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(Fault::Mismatch);
    }
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|_| Fault::Unavailable)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).map_err(|_| Fault::Mismatch)?;
    if hex::encode(hash.finalize()) != expected {
        return Err(Fault::Mismatch);
    }
    Ok(file)
}

fn needs_toggle(state: MonitoringMenu, pause: bool) -> Result<bool, Fault> {
    match state {
        MonitoringMenu::Stopped => Err(Fault::Unavailable),
        MonitoringMenu::Paused => Ok(!pause),
        MonitoringMenu::Running => Ok(pause),
    }
}
impl Desktop {
    pub(crate) fn start_control(&mut self, ctx: &egui::Context) {
        self.control = Some(owner::start(ctx.clone(), self.window_route.clone()));
    }
    pub(super) fn service_control(&mut self, ctx: &egui::Context) {
        let Some(job) = self.control.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        let answer = if Instant::now() >= job.until {
            Err(Fault::Timeout)
        } else if !owner::active() || self.input_demo || self.closing {
            Err(Fault::Denied)
        } else {
            self.command(job.request.command, ctx)
        };
        let _ = job.reply.send(answer);
    }
    fn command(&mut self, command: Command, ctx: &egui::Context) -> Answer {
        use Command::*;
        if matches!(command, Pause | Resume) {
            let pause = command == Pause;
            if needs_toggle(self.monitoring_menu(), pause)? {
                if self.wizard.open
                    || self.autosave.due.is_some()
                    || self.settings_changed()
                    || !self.autosave.error.is_empty()
                {
                    return Err(Fault::Conflict);
                }
                self.toggle_presence(ctx);
                if self.live.is_none()
                    || self.prefs.paused != pause
                    || self.saved_prefs.paused != pause
                {
                    return Err(Fault::Unknown);
                }
            }
        }
        // Keep the verified helper open without write/delete sharing through dispatch.
        let _helper = if matches!(command, Validate | Replay) {
            Some(verified_helper(&self.paths.agent)?)
        } else {
            None
        };
        let profile = Profile(
            self.profile_source
                .clone()
                .unwrap_or_else(|| DEFAULT_PROFILE.to_owned()),
        );
        let number = |k| profile.value(k).parse::<u64>().ok();
        let enabled = |k| profile.value(k) == "true";
        let prefs = &self.saved_prefs;
        let action = match profile.value("away_action") {
            a @ ("sleep" | "system_screensaver" | "software_shade" | "os_idle") => a,
            _ => "other",
        };
        Ok(match command {
            Status | Monitor | Radar | Pause | Resume => {
                json!({"monitor":match self.monitoring_menu(){
            MonitoringMenu::Paused=>"paused",MonitoringMenu::Running=>"running",MonitoringMenu::Stopped=>"stopped"
        },"source":"desktop_request","saved_pause":prefs.paused})
            }
            Desktop => json!({"connected":true,"portable":self.paths.portable}),
            Config => {
                json!({"absence_ms":number("absence_ms"),"return_ms":number("return_ms"),"stale_ms":number("stale_ms"),"hysteresis":number("hysteresis"),"away_action":action,"dirty":self.settings_changed()})
            }
            Alert => json!({"rules":prefs.notifications.rules(),"match_theme":self.match_theme}),
            Camera => {
                json!({"enabled":enabled("camera_master"),"configured":!profile.value("camera_device").is_empty(),"before_sleep":enabled("camera_pre_sleep"),"before_wake":enabled("camera_pre_wake")})
            }
            Lock => json!({"auto_lock_ms":number("auto_lock_ms"),"grace_ms":prefs.lock_grace_ms}),
            Saver => json!({"away_action":action}),
            Display | Group => {
                json!({"scope":if !prefs.groups.is_empty(){"group"}else if !prefs.overlay.is_empty(){"single"}else{"default"},"last_list_count":self.displays_checked.then_some(self.display_choices.len()),"live_verified":false})
            }
            Input => {
                json!({"configured":self.input_targets.iter().filter(|target|target.active()).count()})
            }
            Plan | Wake => {
                json!({"configured_policy":profile.display_policy(prefs,true),"sleep_route_configured":profile.screen_sleep(prefs),"live_verified":false})
            }
            Open => {
                self.window_route.wake(super::Action::Open);
                self.pending_tray_reopen = true;
                ctx.request_repaint();
                json!({"requested":true})
            }
            Validate => {
                super::native::with_profile(&profile.0, |path| {
                    super::native::output(
                        super::native::command(&self.paths.agent)
                            .arg("validate")
                            .arg(path),
                    )
                    .map(|_| ())
                })
                .map_err(|_| Fault::Invalid)?;
                json!({"valid":true,"scope":"loaded_profile_syntax"})
            }
            Replay => {
                let events =
                    super::native::replay(&self.paths.agent).map_err(|_| Fault::Unavailable)?;
                json!({"source":"built_in","events":events.len(),"last_ms":events.last().map(|e|e.0)})
            }
            Verify => {
                let bundle = crate::setup_runtime::Assets::open(&self.executable)
                    .map_err(|_| Fault::Mismatch)?;
                for board in [crate::firmware::Board::S3, crate::firmware::Board::C3] {
                    bundle.stage_firmware(board).map_err(|_| Fault::Mismatch)?;
                }
                json!({"payloads_verified":["esp32s3","esp32c3"],"board_probed":false})
            }
            Firmware => {
                crate::setup_runtime::Assets::open(&self.executable)
                    .map_err(|_| Fault::Mismatch)?;
                json!({"index_verified":true,"board_probed":false})
            }
            _ => return Err(Fault::Unsupported),
        })
    }
}
#[test]
fn prepaused_is_not_a_toggle_and_stopped_never_starts() {
    use MonitoringMenu::*;
    assert_eq!(needs_toggle(Paused, true), Ok(false));
    assert_eq!(needs_toggle(Running, false), Ok(false));
    assert_eq!(needs_toggle(Running, true), Ok(true));
    assert_eq!(needs_toggle(Paused, false), Ok(true));
    for pause in [false, true] {
        assert_eq!(needs_toggle(Stopped, pause), Err(Fault::Unavailable))
    }
}

#[test]
fn paired_transport_fixture() {
    if std::env::var_os("PRESSENSE_TEST_CONTROL").is_none() {
        return;
    }
    let exe = std::env::current_exe().unwrap();
    assert!(exe.ends_with("pressense-desktop.exe"));
    let root = tempfile::tempdir().unwrap();
    let paths = super::Paths::new(
        exe.with_file_name("pressense.exe"),
        root.path().into(),
        true,
    );
    let ctx = egui::Context::default();
    let mut app = Desktop::new_inner(&ctx, paths, exe, true, false, true);
    app.input_demo = false;
    let log = root.path().join("sink");
    app.live = Some(super::native::Live::control_fixture(
        &app.prefs, "OS idle", &log,
    ));
    app.start_control(&ctx);
    println!("fixture ready");
    let start = Instant::now();
    let stop = std::env::current_dir().unwrap().join("finish");
    while start.elapsed().as_secs() < 60 && !stop.exists() {
        app.service_control(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.live = None;
    assert_eq!(std::fs::read_to_string(log).unwrap(), "P\nR\n");
    assert!(!super::local_preferences(&app.paths.prefs).unwrap().paused);
}
