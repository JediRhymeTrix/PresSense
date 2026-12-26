use super::{inputs, native, platform::MonitoringMenu, CameraSetup, Desktop, Preferences};
use crate::{
    control::{Answer, Command, Edit, Fault, Kind, Request},
    owner,
};
use eframe::egui;
use serde_json::json;
use std::time::{Duration, Instant};

pub(super) struct Review {
    id: String,
    request: Request,
    expires: Instant,
    text: String,
    snapshot: Snapshot,
    monitor_owner: Option<std::sync::Weak<std::sync::atomic::AtomicBool>>,
    state: &'static str,
    visible_since: Option<Instant>,
    listed: Option<usize>,
}

#[derive(PartialEq)]
struct Snapshot {
    profile: Option<String>,
    prefs: Preferences,
    epoch: u64,
    monitoring: MonitoringMenu,
    cameras: Vec<(String, String)>,
}

impl Review {
    fn expire(&mut self) {
        if self.state == "pending" && self.expires <= Instant::now() {
            self.state = "expired"
        }
    }
    fn response(&self) -> Answer {
        Ok(
            json!({"request":self.id,"state":self.state,"operation":self.request.command.name(),"count":self.listed}),
        )
    }
}

impl Desktop {
    fn snapshot_for_review(&self) -> Result<Snapshot, Fault> {
        if self.input_demo
            || self.closing
            || self.wizard.open
            || self.tuning.has_live()
            || self.tuning.validation.active()
            || self.replay.is_some()
            || self.camera_task.is_some()
            || self.input_task.is_some()
            || self.input_targets != self.input_draft
            || self.autosave.due.is_some()
            || !self.autosave.error.is_empty()
            || self.settings_changed()
            || self.prefs != self.saved_prefs
            || !owner::active()
        {
            return Err(Fault::Conflict);
        }
        Ok(Snapshot {
            profile: self.profile_source.clone(),
            prefs: self.saved_prefs.clone(),
            epoch: self.input_epoch,
            monitoring: self.monitoring_menu(),
            cameras: self.cameras.clone(),
        })
    }

    pub(super) fn propose(&mut self, request: Request, ctx: &egui::Context) -> Answer {
        use Command::*;
        request.validate()?;
        if let Some(last) = &mut self.review {
            last.expire()
        }
        if let Some(Edit::ReviewId(ref id)) = request.edit {
            return self
                .review
                .as_ref()
                .filter(|last| last.id == *id)
                .ok_or(Fault::Unavailable)?
                .response();
        }
        let snapshot = self.snapshot_for_review()?;
        let text = match (&request.command, &request.edit) {
            (ConfigPlan | ConfigDiff | ConfigApply, Some(Edit::AbsenceMs(ms))) => {
                let current = self.profile.number("absence_ms");
                if request.command != ConfigApply {
                    return Ok(
                        json!({"field":"absence_ms","current":current,"proposed":ms,"changed":current!=u64::from(*ms),"requires_stopped_monitor":true}),
                    );
                }
                if self.live.is_some() || current == u64::from(*ms) {
                    return Err(Fault::Conflict);
                }
                format!("Change the absence delay from {current} ms to {ms} ms? This affects future display and lock timing.")
            }
            (AlertPlan | AlertApply, Some(Edit::LeadSeconds(value))) => {
                let (next, count) = self
                    .alert_draft
                    .with_lead(*value)
                    .ok_or(Fault::Unavailable)?;
                if request.command == AlertPlan {
                    return Ok(
                        json!({"enabled_timers":count,"seconds":value,"changed":next!=self.alert_draft}),
                    );
                }
                if next == self.alert_draft || self.live.is_some() {
                    return Err(Fault::Conflict);
                }
                format!("Set all {count} enabled warnings to {value} seconds? This replaces individual warning times.")
            }
            (Switch | Cycle | Scan | InputPlan, Some(Edit::Slot(number))) => {
                let slot = usize::from(*number) - 1;
                let target = inputs::selected(
                    &self.input_targets,
                    self.input_epoch,
                    self.input_epoch,
                    slot,
                )
                .ok_or(Fault::Unavailable)?;
                let cycle = inputs::cycle_owner(&self.input_targets, slot) == Some(slot);
                let blocked = self.discovery.blocks_switch(target.monitor.trim());
                if request.command == InputPlan {
                    return Ok(
                        json!({"slot":number,"cycle_owner":cycle,"scan_blocked":blocked,"live_verified":false}),
                    );
                }
                if request.command == Scan {
                    if self.input_slot != slot || !self.discovery.has_monitor(&target.monitor) {
                        return Err(Fault::Unavailable);
                    }
                    format!("Read monitor input codes for slot {number} · {}? This will not switch inputs.",target.label)
                } else {
                    if blocked || (request.command == Cycle && !cycle) {
                        return Err(Fault::Denied);
                    }
                    let label = if request.command == Cycle {
                        inputs::cycle_label(&self.input_targets, slot).ok_or(Fault::Denied)?
                    } else {
                        format!("{} ({})", target.label, target.destination)
                    };
                    format!("Use saved monitor input {number} · {label}? You could lose the picture on this computer.")
                }
            }
            (Start, None)
                if self.live.is_none()
                    && self.can_start_from_menu()
                    && self.prefs.port != "auto" =>
            {
                format!(
                    "Start monitoring on {}? Saved camera, lock and display actions may run.",
                    self.prefs.port
                )
            }
            (Stop, None) if self.live.is_some() => {
                "Stop monitoring, clear active display actions and release the radar?".into()
            }
            (Preview, None) if !self.preview_worker().is_some_and(|w| w.previewing()) => {
                "Show a five-second notification preview? A system notification may remain visible."
                    .into()
            }
            (Displays, None) => "Refresh the list of connected displays?".into(),
            (RadarList, None) => "Refresh the list of available radar ports?".into(),
            (Cameras, None) => "Find available cameras? Windows may ask for camera access.".into(),
            (Test, None) => {
                let selected = self.profile.value("camera_device");
                let (_, label) = self
                    .cameras
                    .iter()
                    .find(|(id, _)| id == selected)
                    .ok_or(Fault::Unavailable)?;
                if self.camera_blocker().is_some() {
                    return Err(Fault::Conflict);
                }
                format!("Open {label} briefly for a local presence check? No image will be sent to the console.")
            }
            _ => return Err(Fault::Conflict),
        };
        if request.command.kind() != Kind::Proposal {
            return Err(Fault::Unsupported);
        }
        if self.review.as_ref().is_some_and(|r| r.state == "pending") {
            return Err(Fault::Conflict);
        }
        let mut nonce = [0; 16];
        getrandom::getrandom(&mut nonce).map_err(|_| Fault::Internal)?;
        let review = Review {
            id: hex::encode(nonce),
            request,
            expires: Instant::now() + Duration::from_secs(30),
            text,
            snapshot,
            monitor_owner: self
                .live
                .as_ref()
                .map(|live| std::sync::Arc::downgrade(&live.finished)),
            state: "pending",
            visible_since: None,
            listed: None,
        };
        let result = review.response();
        self.review = Some(review);
        ctx.request_repaint();
        result
    }

    pub(super) fn review_panel(&mut self, ctx: &egui::Context, focused: bool) {
        let Some(review) = &mut self.review else {
            return;
        };
        review.expire();
        if review.state != "pending" {
            return;
        }
        if !focused {
            review.visible_since = None;
        }
        let ready = focused
            && review
                .visible_since
                .get_or_insert_with(Instant::now)
                .elapsed()
                >= Duration::from_secs(1);
        let mut allow = false;
        let mut deny = false;
        egui::TopBottomPanel::top("local-control-review").show(ctx, |ui| {
            ui.strong("Request from the local command line");
            ui.label(&review.text);
            ui.horizontal_wrapped(|ui| {
                deny = ui.button("Decline").clicked();
                allow = ui
                    .add_enabled(ready, egui::Button::new("Allow once"))
                    .clicked();
                ui.weak(format!(
                    "Expires in {} s",
                    review
                        .expires
                        .saturating_duration_since(Instant::now())
                        .as_secs()
                        + 1
                ));
            });
        });
        ctx.request_repaint_after(Duration::from_secs(1));
        if !allow && !deny {
            return;
        }
        let mut decision = self.review.take().unwrap();
        decision.state = if deny || !focused {
            "declined"
        } else {
            match self.commit_review(&decision, ctx) {
                Ok(state) => state,
                Err(_) => "blocked",
            }
        };
        if decision.state == "listed" {
            decision.listed = Some(if decision.request.command == Command::Displays {
                self.display_choices.len()
            } else {
                self.ports.len()
            });
        }
        if decision.state == "blocked" {
            self.notice =
                "Request blocked. Check the saved settings and device status before trying again."
                    .into();
        } else {
            self.notice = format!("Command line request {}.", decision.state);
        }
        self.review = Some(decision);
    }

    fn commit_review(&mut self, r: &Review, ctx: &egui::Context) -> Result<&'static str, Fault> {
        use Command::*;
        let same_owner = match (&r.monitor_owner, &self.live) {
            (None, None) => true,
            (Some(owner), Some(live)) => owner.ptr_eq(&std::sync::Arc::downgrade(&live.finished)),
            _ => false,
        };
        if !same_owner
            || r.state != "pending"
            || r.expires <= Instant::now()
            || self.snapshot_for_review()? != r.snapshot
        {
            return Err(Fault::Conflict);
        }
        let _helper = super::desktop_control::verified_helper(&self.paths.agent)?;
        super::check_preferences_revision(&self.paths.prefs, &r.snapshot.prefs)
            .map_err(|_| Fault::Conflict)?;
        if super::profile_source(&self.paths.profile).map_err(|_| Fault::Conflict)?
            != r.snapshot.profile
        {
            return Err(Fault::Conflict);
        }
        if !owner::active() || r.expires <= Instant::now() {
            return Err(Fault::Denied);
        }
        match (r.request.command, &r.request.edit) {
            (ConfigApply, Some(Edit::AbsenceMs(ms))) if self.live.is_none() => {
                let previous = self.profile.clone();
                self.profile.set("absence_ms", ms);
                self.save(ctx);
                if self.profile_source.as_deref() != Some(&self.profile.0) {
                    self.profile = previous;
                    return Err(Fault::Conflict);
                }
                return Ok("saved");
            }
            (AlertApply, Some(Edit::LeadSeconds(value))) if self.live.is_none() => {
                self.alert_draft = self
                    .alert_draft
                    .with_lead(*value)
                    .ok_or(Fault::Unavailable)?
                    .0;
                self.save(ctx);
                if self.saved_prefs.notifications != self.alert_draft {
                    self.alert_draft = self.saved_prefs.notifications;
                    return Err(Fault::Conflict);
                }
                return Ok("saved");
            }
            (Start, None) if self.live.is_none() && self.can_start_from_menu() => {
                self.toggle_presence(ctx);
                if self.live.is_none() {
                    return Err(Fault::Unavailable);
                }
            }
            (Stop, None) if self.live.is_some() => self.restore(),
            (Displays, None) => {
                self.scan_displays().map_err(|_| Fault::Unavailable)?;
                return Ok("listed");
            }
            (RadarList, None) => {
                self.ports = native::discover(&self.paths.agent).map_err(|_| Fault::Unavailable)?;
                return Ok("listed");
            }
            (Preview, None) if !self.preview_worker().is_some_and(|w| w.previewing()) => self
                .request_alert_preview(ctx)
                .map_err(|_| Fault::Unavailable)?,
            (Cameras, None) => self.begin_camera_task(ctx, CameraSetup::Find),
            (Test, None)
                if self.camera_blocker().is_none()
                    && self
                        .cameras
                        .iter()
                        .any(|(id, _)| id == self.profile.value("camera_device")) =>
            {
                self.begin_camera_task(ctx, CameraSetup::Test)
            }
            (Scan, Some(Edit::Slot(number))) => {
                if self.input_slot != usize::from(*number) - 1
                    || !self
                        .discovery
                        .has_monitor(&self.input_targets[self.input_slot].monitor)
                {
                    return Err(Fault::Conflict);
                }
                self.scan_input(ctx);
                if self.input_task.is_none() {
                    return Err(Fault::Unavailable);
                }
            }
            (Switch | Cycle, Some(Edit::Slot(number))) => {
                if !inputs::load(&self.input_path).is_ok_and(|saved| saved == self.input_targets) {
                    return Err(Fault::Conflict);
                }
                let slot = usize::from(*number) - 1
                    + if r.request.command == Cycle {
                        inputs::SLOTS
                    } else {
                        0
                    };
                self.switch_input(r.snapshot.epoch, slot, ctx);
                if self.input_task.is_none() {
                    return Err(Fault::Denied);
                }
            }
            _ => return Err(Fault::Denied),
        }
        if matches!(r.request.command, Test | Cameras) && self.camera_task.is_none() {
            return Err(Fault::Unavailable);
        }
        Ok("dispatched")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn edit(cmd: Command, ms: u32) -> Request {
        let mut request = Request::new(cmd);
        request.edit = Some(Edit::AbsenceMs(ms));
        request
    }
    #[test]
    fn preview_is_inert_and_changed_or_expired_requests_are_blocked() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let paths = native::Paths::new("absent".into(), root.path().to_owned(), true);
        let mut app = Desktop::new_inner(&ctx, paths.clone(), "unused".into(), true, false, true);
        app.input_demo = false;
        let plan = app.propose(edit(Command::ConfigPlan, 16000), &ctx).unwrap();
        assert_eq!(plan["proposed"], 16000);
        assert!(app.review.is_none());
        let proposed = app
            .propose(edit(Command::ConfigApply, 16000), &ctx)
            .unwrap();
        assert_eq!(proposed["state"], "pending");
        assert_eq!(
            app.propose(Request::new(Command::Cameras), &ctx),
            Err(Fault::Conflict)
        );
        let mut review = app.review.take().unwrap();
        app.input_epoch += 1;
        assert_eq!(app.commit_review(&review, &ctx), Err(Fault::Conflict));
        app.input_epoch -= 1;
        review.expires = Instant::now();
        review.expire();
        assert_eq!(review.state, "expired");
        assert_eq!(app.commit_review(&review, &ctx), Err(Fault::Conflict));
        assert!(!paths.prefs.exists() && !paths.profile.exists() && app.camera_task.is_none());
    }

    #[test]
    fn approved_settings_use_real_transaction_and_reject_external_edits() {
        let Some(agent) = std::env::var_os("PRESSENSE_TEST_AGENT") else {
            return;
        };
        if option_env!("PRESSENSE_HELPER_SHA256").is_none() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let paths = native::Paths::new(agent.into(), root.path().to_owned(), true);
        let ctx = egui::Context::default();
        let legacy = "# retained\nabsence_ms=25000\nanimation=crt\n";
        std::fs::write(&paths.profile, legacy).unwrap();
        let mut app = Desktop::new_inner(&ctx, paths.clone(), "unused".into(), true, false, true);
        app.input_demo = false;
        app.propose(edit(Command::ConfigApply, 16000), &ctx)
            .unwrap();
        let review = app.review.take().unwrap();
        std::fs::write(&paths.profile, "# newer\n").unwrap();
        assert_eq!(app.commit_review(&review, &ctx), Err(Fault::Conflict));
        assert_eq!(
            std::fs::read_to_string(&paths.profile).unwrap(),
            "# newer\n"
        );
        std::fs::write(&paths.profile, legacy).unwrap();
        app.propose(edit(Command::ConfigApply, 17000), &ctx)
            .unwrap();
        let review = app.review.take().unwrap();
        assert_eq!(app.commit_review(&review, &ctx), Ok("saved"));
        let saved = std::fs::read_to_string(&paths.profile).unwrap();
        assert!(
            saved.contains("# retained")
                && saved.contains("animation=crt")
                && saved.contains("absence_ms=17000")
        );
        assert_eq!(app.commit_review(&review, &ctx), Err(Fault::Conflict));
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), saved);
    }
}
