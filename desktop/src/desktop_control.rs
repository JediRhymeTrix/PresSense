use super::{platform::MonitoringMenu, Desktop, Profile, DEFAULT_PROFILE};
use crate::{
    control::{Answer, Command, Fault},
    owner,
};
use eframe::egui;
use serde_json::json;
use std::time::Instant;

pub(super) fn verified_helper(path: &std::path::Path) -> Result<std::fs::File, Fault> {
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
        let answer = if job.expired() {
            Err(Fault::Timeout)
        } else if !owner::active() || self.input_demo || self.closing {
            Err(Fault::Denied)
        } else if matches!(job.request.command, Command::Validate | Command::Replay) {
            ReadTask {
                job,
                agent: self.paths.agent.clone(),
                profile: self
                    .profile_source
                    .clone()
                    .unwrap_or_else(|| DEFAULT_PROFILE.to_owned()),
            }
            .submit();
            return;
        } else {
            use crate::control::Kind;
            match job.request.command.kind() {
                Kind::Proposal | Kind::PlanOnly => self.propose(job.request, ctx),
                _ => self.command(job.request.command, ctx),
            }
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
        let profile = Profile(
            self.profile_source
                .clone()
                .unwrap_or_else(|| DEFAULT_PROFILE.to_owned()),
        );
        let prefs = &self.saved_prefs;
        if matches!(command, Config | Camera | Saver | Lock) {
            let mut summary = crate::profile_fields::summary(&profile.0, command)?;
            summary["source"] = json!("loaded_profile");
            if command == Config {
                summary["dirty"] = json!(self.settings_changed())
            }
            if command == Lock {
                summary["grace_ms"] = json!(prefs.lock_grace_ms)
            }
            return Ok(summary);
        }
        Ok(match command {
            Status | Monitor | Radar | Pause | Resume => {
                json!({"monitor":match self.monitoring_menu(){
            MonitoringMenu::Paused=>"paused",MonitoringMenu::Running=>"running",MonitoringMenu::Stopped=>"stopped"
        },"source":"desktop_request","saved_pause":prefs.paused})
            }
            Desktop => json!({"connected":true,"portable":self.paths.portable}),
            Alert => json!({"rules":prefs.notifications.rules(),"match_theme":self.match_theme}),
            Display | Group => {
                json!({"scope":if !prefs.groups.is_empty(){"group"}else if !prefs.overlay.is_empty(){"single"}else{"default"},"last_list_count":self.displays_checked.then_some(self.display_choices.len()),"live_verified":false})
            }
            Input => {
                let slots: Vec<_> = self
                    .input_targets
                    .iter()
                    .enumerate()
                    .filter_map(|(i, target)| target.active().then_some(i + 1))
                    .collect();
                json!({"configured":slots.len(),"slots":slots})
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

struct ReadTask {
    job: owner::Pending,
    agent: std::path::PathBuf,
    profile: String,
}
impl ReadTask {
    fn submit(self) {
        use std::sync::{mpsc, OnceLock};
        static QUEUE: OnceLock<mpsc::SyncSender<ReadTask>> = OnceLock::new();
        let queue = QUEUE.get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<ReadTask>(1);
            std::thread::spawn(move || {
                for task in rx {
                    let answer = task.execute();
                    let _ = task.job.reply.send(if task.job.expired() {
                        Err(Fault::Timeout)
                    } else {
                        answer
                    });
                }
            });
            tx
        });
        if let Err(mpsc::TrySendError::Full(task) | mpsc::TrySendError::Disconnected(task)) =
            queue.try_send(self)
        {
            let _ = task.job.reply.send(Err(Fault::Conflict));
        }
    }
    fn execute(&self) -> Answer {
        use Command::*;
        let Self {
            job,
            agent,
            profile,
        } = self;
        if job.expired() {
            return Err(Fault::Timeout);
        }
        let _helper = verified_helper(agent)?;
        if job.expired() {
            return Err(Fault::Timeout);
        }
        let run = |cmd: &mut std::process::Command| owner::run_bounded(cmd, job);
        Ok(match job.request.command {
            Validate => {
                super::native::with_profile(profile, |path| {
                    run(super::native::command(agent).arg("validate").arg(path)).map(|_| ())
                })
                .map_err(|_| Fault::Invalid)?;
                json!({"valid":true,"scope":"loaded_profile_syntax"})
            }
            Replay => {
                let events =
                    super::native::replay_bounded(agent, run).map_err(|_| Fault::Unavailable)?;
                json!({"source":"built_in","events":events.len(),"last_ms":events.last().map(|e|e.0)})
            }
            _ => return Err(Fault::Unsupported),
        })
    }
}
