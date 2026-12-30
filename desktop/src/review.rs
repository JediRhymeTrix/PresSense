use super::prepared::{Prepared, Running};
use crate::profile_fields::{MEDIA_ENABLED, MEDIA_RESUME, MEDIA_RESUME_SUPPORTED, MEDIA_TOGGLE};

fn media_change(profile: &super::Profile, key: &str, value: bool) -> String {
    let state = if value { "on" } else { "off" };
    let label = match key {
        MEDIA_ENABLED => "Pause media when away",
        MEDIA_RESUME => "Resume media on return",
        _ => "Toggle playback instead",
    };
    let warning = if value && (key == MEDIA_TOGGLE || profile.value(MEDIA_TOGGLE) == "true") {
        " Play/Pause can start paused media."
    } else { "" };
    format!("Turn {state} “{label}” for future confirmed absences?{warning}")
}

pub(super) struct Undo {
    revision: u64,
    before: String,
    after: String,
    consumed: bool,
}

fn guide(command: Command) -> &'static str {
    use Command::*;
    match command {
        GroupApply => "choose a display group in Settings",
        Capture => "connect preview and start a capture",
        Compare => "fit the captures and choose Compare as draft",
        Check => "run a new independent verification",
        Apply => "review the verification result and apply an eligible draft",
        Identify => "identify and check the board",
        Recover => "review advanced recovery eligibility",
        Flash => "verify board identity and review the firmware installation",
        _ => "continue in the desktop",
    }
}

use super::{inputs, platform::MonitoringMenu, CameraSetup, Desktop, Preferences};
#[cfg(test)]
use super::native;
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
    running: Option<Running>,
    revision: Option<u64>,
}

#[derive(PartialEq)]
struct Snapshot {
    oled: crate::oled::Settings,
    profile: Option<String>,
    prefs: Preferences,
    radar_port: String,
    epoch: u64,
    monitoring: MonitoringMenu,
    cameras: Vec<(String, String)>,
}

impl Review {
    fn expire(&mut self) {
        if matches!(self.state, "pending" | "checking") && self.expires <= Instant::now() {
            self.running = None;
            self.state = "expired"
        }
    }
    fn response(&self) -> Answer {
        Ok(
            json!({"request":self.id,"state":self.state,"operation":self.request.command.name(),"count":self.listed,"rollback_revision":self.revision}),
        )
    }
}

impl Desktop {
    pub(super) fn ready_for_profile_change(&self) -> bool {
        !(self.input_demo
            || !self.display_group_prefs_current()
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
            || !owner::active())
    }

    fn snapshot_for_review(&self) -> Result<Snapshot, Fault> {
        if !self.ready_for_profile_change() || self.display_save.is_some() {
            return Err(Fault::Conflict);
        }
        Ok(Snapshot {
            oled: self.oled.settings.clone(),
            profile: self.profile_source.clone(),
            prefs: self.saved_prefs.clone(),
            radar_port: self.radar_port().to_owned(),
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
            (OledEdit,Some(Edit::Oled(change)))=>self.oled_proposal(change)?.text,
            (HdrEdit,Some(Edit::Hdr(change)))=>self.hdr_format.proposal(change)?,
            (HdrSetup,None)=>"Open Monitors to check or manage the Windows HDR format preference? No display setting changes are made by opening this view.".into(),
            (OledSetup,None)=>"Open OLED protection in Settings? Choose your screens, timing and app rules there.".into(),
            (OledOn,None) if !self.oled.settings.armed() && self.oled.settings.screens.iter().any(|s|s.enabled)=>{
                let screens=self.oled.settings.screens.iter().filter(|s|s.enabled).count();
                let hardware=self.oled.settings.may_dim();
                format!("Enable OLED protection on {screens} selected screen(s)? Idle screens can go black. {}",if hardware{"This includes hardware brightness changes via DDC/CI."}else{""})
            }
            (OledOff,None) if self.oled.settings.armed()=>"Turn off OLED protection and restore the affected screens?".into(),
            (ConfigRollback,Some(Edit::Revision(number)))=>{
                if self.live.is_some() || self.rollback_revision()!=Some(*number){return Err(Fault::Conflict)}
                let undo=self.undo.as_ref().ok_or(Fault::Unavailable)?;
                let prior = super::Profile(undo.before.clone());
                let change = [MEDIA_ENABLED, MEDIA_TOGGLE, MEDIA_RESUME].into_iter()
                    .find(|key| prior.value(key) != self.profile.value(key))
                    .map(|key| media_change(&prior, key, prior.value(key) == "true"))
                    .unwrap_or_else(|| format!("Restore your previous absence delay of {} ms?", prior.number("absence_ms")));
                format!("{change} This consumes the last console backup.")
            }
            (Record,None) if self.show_overview_debug() && self.monitoring_menu()==MonitoringMenu::Running && self.page==super::Page::Live =>
                "Trace local radar reports for 15 seconds? Stay on Overview. Leaving clears the trace, and no readings go to the console.".into(),
            (Capture|Compare|Check|Apply,None) if self.live.is_none()=>format!("Open Tune to {}? Complete the steps in PresSense. Nothing will be captured or applied automatically.",guide(request.command)),
            (GroupApply,None) if self.live.is_none()=> "Open display selection in Settings? Review the connected screens and choose the group there.".into(),
            (Identify|Recover|Flash,None) if self.live.is_none()=>format!("Open Devices to {}? This only opens setup. Identification and firmware changes require separate choices.",guide(request.command)),
            (EffectPreview,None)=>"Show the saved effect on a synthetic ramp in Effects?".into(),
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
            (ConfigPlan | ConfigDiff | ConfigApply, Some(Edit::PauseMediaOnIdle(proposed) | Edit::MediaPauseToggle(proposed) | Edit::MediaResumeOnReturn(proposed))) => {
                let key = match request.edit {
                    Some(Edit::PauseMediaOnIdle(_)) => MEDIA_ENABLED,
                    Some(Edit::MediaResumeOnReturn(_)) => MEDIA_RESUME,
                    _ => MEDIA_TOGGLE,
                };
                let proposed = *proposed;
                let current = self.profile.value(key) == "true";
                if key == MEDIA_RESUME && proposed && (!MEDIA_RESUME_SUPPORTED ||
                    self.profile.value(MEDIA_ENABLED) != "true" || self.profile.value(MEDIA_TOGGLE) == "true") {
                    return Err(Fault::Unavailable);
                }
                if request.command != ConfigApply {
                    return Ok(json!({"field":key,"current":current,"proposed":proposed,
                        "changed":current!=proposed,"requires_stopped_monitor":true}));
                }
                if self.live.is_some() || current == proposed { return Err(Fault::Conflict); }
                media_change(&self.profile, key, proposed)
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
                    && self.radar_port() != "auto" =>
            {
                format!(
                    "Start monitoring on {}? Saved camera, lock, media and display actions may run.",
                    self.radar_port()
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
        if !matches!(request.command.kind(), Kind::Proposal | Kind::Handoff) {
            return Err(Fault::Unsupported);
        }
        if self
            .review
            .as_ref()
            .is_some_and(|r| r.state == "pending" || r.running.is_some())
        {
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
            running: None,
            revision: None,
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
            ui.strong("Local request from the console or MCP");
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
            match self.queue_review(&decision, ctx) {
                Ok(task) => {
                    decision.running = Some(task);
                    "checking"
                }
                Err(_) => "blocked",
            }
        };
        self.notice = format!("Command line request {}.", decision.state);
        self.review = Some(decision);
    }

    pub(super) fn rollback_revision(&self) -> Option<u64> {
        self.undo
            .as_ref()
            .filter(|u| !u.consumed && self.profile_source.as_ref() == Some(&u.after))
            .map(|u| u.revision)
    }

    fn draft_for_review(&self, r: &Review) -> Result<super::Profile, Fault> {
        let mut draft = self.profile.clone();
        match (r.request.command, &r.request.edit) {
            (Command::ConfigApply, Some(Edit::AbsenceMs(value))) => draft.set("absence_ms", value),
            (Command::ConfigApply, Some(Edit::PauseMediaOnIdle(value))) => draft.set(MEDIA_ENABLED, value),
            (Command::ConfigApply, Some(Edit::MediaPauseToggle(value))) => draft.set(MEDIA_TOGGLE, value),
            (Command::ConfigApply, Some(Edit::MediaResumeOnReturn(value))) => {
                if *value && (!MEDIA_RESUME_SUPPORTED || self.profile.value(MEDIA_ENABLED) != "true" ||
                    self.profile.value(MEDIA_TOGGLE) == "true") {
                    return Err(Fault::Unavailable);
                }
                draft.set_resume_on_return(*value)
            },
            (Command::ConfigRollback, Some(Edit::Revision(revision))) => {
                if self.rollback_revision() != Some(*revision) {
                    return Err(Fault::Conflict);
                }
                draft.0 = self.undo.as_ref().ok_or(Fault::Unavailable)?.before.clone();
            }
            _ => {}
        }
        Ok(draft)
    }
    fn queue_review(&self, r: &Review, ctx: &egui::Context) -> Result<Running, Fault> {
        self.check_review(r)?;
        let draft = self.draft_for_review(r)?;
        Running::launch(
            self.profile_check_for(r.request.command, &draft),
            self.paths.agent.clone(),
            draft,
            r.snapshot.prefs.clone(),
            self.worker_context(ctx),
        )
    }

    pub(super) fn reset_view_review(&mut self) {
        let Some(review) = &mut self.review else { return };
        review.expire();
        review.visible_since = None;
        if review.running.take().is_some() {
            review.state = "blocked";
            self.notice = "Request canceled because the review window closed. Ask again to review it.".into();
        }
    }

    pub(super) fn finish_review(&mut self, ctx: &egui::Context) {
        let Some(task) = self.review.as_ref().and_then(|r| r.running.as_ref()) else {
            return;
        };
        let Some(result) = task.poll() else { return };
        let mut r = self.review.take().unwrap();
        r.running = None;
        let result = result.and_then(|proof| {
            if self.hidden || !ctx.input(|input| {
                let view = input.viewport();
                view.focused.unwrap_or(input.focused) && !view.close_requested()
                    && !view.minimized.unwrap_or(false)
            }) {
                return Err(Fault::Denied);
            }
            self.commit_checked(&r, ctx, proof)
        });
        r.state = match result {
            Ok(state) => state,
            Err(Fault::Timeout) => "expired",
            Err(_) => "blocked",
        };
        if r.state == "listed" {
            r.listed = Some(if r.request.command == Command::Displays {
                self.display_choices.len()
            } else {
                self.ports.len()
            });
        }
        if r.state == "saved" {
            r.revision = self.rollback_revision()
        }
        self.notice = match r.state {
            "blocked" => "Request blocked. Review the current settings and device state.".into(),
            "handed_off" => format!(
                "Continue in PresSense to {}. No changes were applied.",
                guide(r.request.command)
            ),
            _ => format!("Command line request {}.", r.state),
        };
        self.review = Some(r);
    }

    #[cfg(test)]
    fn commit_review(&mut self, r: &Review, ctx: &egui::Context) -> Result<&'static str, Fault> {
        self.check_review(r)?;
        let draft = self.draft_for_review(r)?;
        let proof = Prepared::load(
            self.profile_check_for(r.request.command, &draft),
            self.paths.agent.clone(),
            draft,
            self.prefs.clone(),
            r.expires,
            &Default::default(),
        )?;
        self.commit_checked(r, ctx, proof)
    }

    fn check_review(&self, r: &Review) -> Result<(), Fault> {
        let same_owner = match (&r.monitor_owner, &self.live) {
            (None, None) => true,
            (Some(owner), Some(live)) => owner.ptr_eq(&std::sync::Arc::downgrade(&live.finished)),
            _ => false,
        };
        if !same_owner
            || (r.request.command == Command::Record && !self.show_overview_debug())
            || !matches!(r.state, "pending" | "checking")
            || r.expires <= Instant::now()
            || self.snapshot_for_review()? != r.snapshot
        {
            return Err(Fault::Conflict);
        }
        Ok(())
    }

    pub(super) fn store_checked(&mut self, proof: &Prepared) -> Result<(), Fault> {
        let text = &proof.profile.0;
        let edit = super::ProfileEdit {
            draft: text,
            expected: self.profile_source.as_deref(),
        };
        super::save_settings(
            &self.paths,
            Some(edit),
            &self.saved_prefs,
            |path, groups| proof.check_draft(path, groups),
            |_| super::check_preferences_revision(&self.paths.prefs, &self.saved_prefs),
        )
        .map_err(|_| Fault::Conflict)?;
        self.profile_source = Some(text.clone());
        self.profile = proof.profile.clone();
        Ok(())
    }

    fn commit_checked(
        &mut self,
        r: &Review,
        ctx: &egui::Context,
        mut proof: Prepared,
    ) -> Result<&'static str, Fault> {
        use Command::*;
        self.check_review(r)?;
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
        proof.check_scope(self)?;
        match (r.request.command, &r.request.edit) {
            (OledEdit,Some(Edit::Oled(change)))=> {
                self.commit_oled(change,&r.text,ctx)?;
                return Ok("saved")
            }
            (HdrEdit,Some(Edit::Hdr(change)))=>{
                let owner = self.worker_context(ctx);
                self.hdr_format.commit(&owner, &self.paths, change, &r.text)?;
                return Ok("queued")
            }
            (HdrSetup,None)=>{
                self.navigate(super::Page::Monitors);
                return Ok("handed_off")
            }
            (OledSetup,None)=>{
                self.navigate(super::Page::Settings);
                self.oled.focus=true;
                return Ok("handed_off")
            }
            (OledOn|OledOff,None)=>{
                self.oled.set_enabled(&self.paths,&self.worker_context(ctx),r.request.command==OledOn).map_err(|_|Fault::Conflict)?;
                self.refresh_tray();
                return Ok("saved")
            }
            (ConfigApply, Some(Edit::AbsenceMs(_) | Edit::PauseMediaOnIdle(_) | Edit::MediaPauseToggle(_) | Edit::MediaResumeOnReturn(_))) if self.live.is_none() => {
                let before = self.profile.0.clone();
                let revision = self
                    .undo
                    .as_ref()
                    .map_or(1, |u| u.revision.saturating_add(1));
                self.store_checked(&proof)?;
                self.refresh_tray();
                self.undo = Some(Undo {
                    revision,
                    before,
                    after: self.profile.0.clone(),
                    consumed: false,
                });
                return Ok("saved");
            }
            (ConfigRollback, Some(Edit::Revision(revision)))
                if self.live.is_none() && self.rollback_revision() == Some(*revision) =>
            {
                self.store_checked(&proof)?;
                self.undo.as_mut().unwrap().consumed = true;
                self.refresh_tray();
                return Ok("saved");
            }
            (Record, None)
                if self.page == super::Page::Live
                    && self.monitoring_menu() == MonitoringMenu::Running =>
            {
                let live = self.live.as_ref().ok_or(Fault::Unavailable)?;
                let mut inbox = live.inbox.lock().map_err(|_| Fault::Unavailable)?;
                if inbox.trace.recording(Instant::now()) {
                    return Err(Fault::Conflict);
                }
                inbox.trace.begin(Instant::now());
                return Ok("recording");
            }
            (Capture | Compare | Check | Apply, None) if self.live.is_none() => {
                self.open_tuning();
                return Ok("handed_off");
            }
            (GroupApply, None) if self.live.is_none() => {
                self.navigate(super::Page::Settings);
                return Ok("handed_off");
            }
            (Identify | Recover | Flash, None) if self.live.is_none() => {
                self.ports = proof.ports.take().ok_or(Fault::Unavailable)?;
                self.navigate(super::Page::Devices);
                self.begin_setup();
                return Ok("handed_off");
            }
            (EffectPreview, None) => {
                self.navigate(super::Page::Effects);
                self.play_effect(proof.preview.take().ok_or(Fault::Unavailable)?);
                return Ok("previewing");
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
                if self.profile_source.is_none() {
                    self.store_checked(&proof)?
                }
                let was_paused = self.prefs.paused;
                self.prefs.paused = false;
                let result = self.launch_monitor(ctx);
                self.attach_monitor(result);
                if self.live.is_none() {
                    self.prefs.paused = was_paused;
                    let _ = self.save_preferences();
                }
                if self.live.is_none() {
                    return Err(Fault::Unavailable);
                }
            }
            (Stop, None) if self.live.is_some() => self.restore(),
            (Displays, None) => {
                return Ok("listed");
            }
            (RadarList, None) => {
                self.ports = proof.ports.take().ok_or(Fault::Unavailable)?;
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
    fn media_plan_and_review_preserve_other_fields_and_require_consent() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let paths = native::Paths::new("unused".into(), root.path().to_owned(), true);
        let legacy = "# retained\nabsence_ms=25000\nmedia_pause_toggle=true\n";
        std::fs::write(&paths.profile, legacy).unwrap();
        let mut app = Desktop::new_inner(&ctx, paths.clone(), "unused".into(), true, false, true);
        app.input_demo = false;
        let mut req = Request::new(Command::ConfigPlan);
        req.edit = Some(Edit::PauseMediaOnIdle(true));
        let plan = app.propose(req.clone(), &ctx).unwrap();
        assert_eq!(plan["field"], MEDIA_ENABLED);
        assert_eq!(plan["current"], false);
        assert!(app.review.is_none());
        req.command = Command::ConfigApply;
        app.propose(req, &ctx).unwrap();
        let review = app.review.take().unwrap();
        assert!(review.text.contains("can start paused media"));
        let draft = app.draft_for_review(&review).unwrap();
        assert_eq!(draft.0, format!("{legacy}pause_media_on_idle=true\n"));
        assert_eq!(std::fs::read_to_string(paths.profile).unwrap(), legacy);
        assert!(app.live.is_none());
    }

    #[test]
    fn media_approved_profile_reloads_and_rolls_back_with_the_paired_helper() {
        let Some(agent) = std::env::var_os("PRESSENSE_TEST_AGENT") else { return };
        if option_env!("PRESSENSE_HELPER_SHA256").is_none() { return; }
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let paths = native::Paths::new(agent.into(), root.path().to_owned(), true);
        let legacy = "# retained\nabsence_ms=25000\naway_action=system_screensaver\n";
        std::fs::write(&paths.profile, legacy).unwrap();
        let mut app = Desktop::new_inner(&ctx, paths.clone(), "unused".into(), true, false, true);
        app.input_demo = false;
        assert!(app.profile.requires_coverage(&app.prefs) && !app.displays_checked);
        let mut mixed = app.profile.clone();
        mixed.set(MEDIA_ENABLED, true);
        assert!(matches!(app.profile_check_for(Command::ConfigApply, &mixed), super::super::prepared::Check::MediaOnly { .. }));
        mixed.set("away_action", "sleep");
        assert!(matches!(app.profile_check_for(Command::ConfigApply, &mixed), super::super::prepared::Check::Action(Command::ConfigApply)));
        for edit in [Edit::PauseMediaOnIdle(true), Edit::MediaPauseToggle(true)] {
            let mut request = Request::new(Command::ConfigApply);
            request.edit = Some(edit);
            app.propose(request, &ctx).unwrap();
            let review = app.review.take().unwrap();
            assert_eq!(app.commit_review(&review, &ctx), Ok("saved"));
            assert_eq!(app.profile.value(MEDIA_ENABLED), "true");
            assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), app.profile.0);
        }
        let mut restore = Request::new(Command::ConfigRollback);
        restore.edit = Some(Edit::Revision(app.rollback_revision().unwrap()));
        app.propose(restore, &ctx).unwrap();
        let undo = app.review.take().unwrap();
        assert!(undo.text.contains("Toggle playback instead"));
        assert_eq!(app.commit_review(&undo, &ctx), Ok("saved"));
        assert_eq!(app.rollback_revision(), None);
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), format!("{legacy}pause_media_on_idle=true\n"));
        app.toggle_feature(crate::shortcuts::MEDIA, &ctx);
        assert!(app.display_save.is_some(), "{}", app.notice);
        assert_eq!(app.profile.value(MEDIA_ENABLED), "true");
        app.toggle_feature(crate::shortcuts::MEDIA, &ctx);
        assert!(app.notice.contains("already"));
        let limit = Instant::now() + Duration::from_secs(5);
        while app.display_save.is_some() && Instant::now() < limit {
            app.poll_display_save(&ctx);
            std::thread::yield_now();
        }
        assert!(app.display_save.is_none());
        assert_eq!(app.profile.value(MEDIA_ENABLED), "false", "{}", app.notice);
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), app.profile.0);
        assert_eq!(app.profile.value(MEDIA_TOGGLE), "false");
        assert!(app.live.is_none());

        assert!(!app.displays_checked);
        assert_eq!(app.profile.value("away_action"), "system_screensaver");
        let original = app.profile.0.clone();
        app.profile.set("absence_ms", 25252);
        app.toggle_feature(crate::shortcuts::MEDIA, &ctx);
        assert!(app.display_save.is_none());
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), original);
        app.profile.0 = original.clone();
        app.toggle_feature(crate::shortcuts::MEDIA, &ctx);
        assert!(app.display_save.is_some());
        let newer = format!("{original}# external revision\n");
        std::fs::write(&paths.profile, &newer).unwrap();
        let limit = Instant::now() + Duration::from_secs(5);
        while app.display_save.is_some() && Instant::now() < limit {
            app.poll_display_save(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.display_save.is_none());
        assert!(app.notice.contains("changed"), "{}", app.notice);
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), newer);
        assert_eq!(app.profile.0, original);
    }

    #[test]
    fn diagnostics_review_cannot_rearm_radar_after_withdrawal() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let paths = native::Paths::new(dir.path().join("unused-helper"), dir.path().into(), true);
        let mut app = Desktop::new_inner(&ctx, paths, "unused".into(), false, false, true);
        app.live = Some(native::Live::control_fixture(&app.prefs, "OS idle", &dir.path().join("commands")));
        assert_eq!(app.propose(Request::new(Command::Record), &ctx), Err(Fault::Conflict));
        app.save_overview_debug(true).unwrap();
        app.propose(Request::new(Command::Record), &ctx).unwrap();
        let review = app.review.take().unwrap();
        assert!(app.check_review(&review).is_ok());
        app.save_overview_debug(false).unwrap();
        assert_eq!(app.check_review(&review), Err(Fault::Conflict));
        assert!(!app.live.as_ref().unwrap().inbox.lock().unwrap().trace.recording(Instant::now()));
    }

    #[test]
    fn reopen_does_not_inherit_focus_time_or_started_approval() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let paths = native::Paths::new(dir.path().join("unused-helper"), dir.path().into(), true);
        let mut app = Desktop::new_inner(&ctx, paths, "unused".into(), false, false, true);
        app.propose(edit(Command::ConfigApply, 12345), &ctx).unwrap();
        let review = app.review.as_mut().unwrap();
        review.visible_since = Some(Instant::now() - Duration::from_secs(2));
        app.reset_view_review();
        let review = app.review.as_mut().unwrap();
        assert_eq!(review.state, "pending");
        assert!(review.visible_since.is_none());
        review.state = "checking";
        review.running = Some(Running::pending_fixture());
        app.reset_view_review();
        let review = app.review.as_ref().unwrap();
        assert_eq!(review.state, "blocked");
        assert!(review.running.is_none() && review.visible_since.is_none());
        assert!(app.profile_source.is_none());
    }

    #[test]
    fn one_port_suggestion_does_not_dirty_or_persist_during_oled_review() {
        let dir=tempfile::tempdir().unwrap();
        let ctx=egui::Context::default();
        let agent=std::env::var_os("PRESSENSE_TEST_AGENT");
        let paths=native::Paths::new(agent.clone().unwrap_or_default().into(),dir.path().to_owned(),true);
        let mut app=Desktop::new_inner(&ctx,paths.clone(),"unused".into(),false,false,false);
        app.ports=vec!["COM42".into()];
        assert_eq!(app.radar_port(),"COM42");
        assert!(app.prefs.port.is_empty() && app.saved_prefs.port.is_empty());
        assert!(!app.settings_changed() && app.autosave.due.is_none());
        let mut request=Request::new(Command::OledEdit);
        request.edit=Some(Edit::Oled(crate::control::OledChange::Rule{
            exe:"player.exe".into(),foreground:true,pause:true,playback:None,
        }));
        app.prefs.port="COM42".into();
        assert_eq!(app.propose(request.clone(),&ctx),Err(Fault::Conflict));
        app.prefs.port.clear();
        app.prefs.tray=!app.prefs.tray;
        assert_eq!(app.propose(request.clone(),&ctx),Err(Fault::Conflict));
        app.prefs.tray=app.saved_prefs.tray;
        assert_eq!(app.propose(request.clone(),&ctx).unwrap()["state"],"pending");
        let mut denied=app.review.take().unwrap();
        denied.state="declined";
        assert!(app.commit_review(&denied,&ctx).is_err());
        assert!(!paths.root.join("oled.json").exists() && !paths.prefs.exists() && !paths.profile.exists());
        assert_eq!(app.propose(request.clone(),&ctx).unwrap()["state"],"pending");
        let stale=app.review.take().unwrap();
        app.ports.push("COM43".into());
        assert!(app.radar_port().is_empty());
        assert!(app.commit_review(&stale,&ctx).is_err());
        app.ports.pop();
        if agent.is_none() { return; } // Commit requires the paired helper digest.
        app.propose(request,&ctx).unwrap();
        let approved=app.review.take().unwrap();
        assert_eq!(app.commit_review(&approved,&ctx),Ok("saved"));
        assert_eq!(app.oled.settings.apps.len(),1);
        assert!(paths.root.join("oled.json").exists());
        assert!(!paths.prefs.exists() && !paths.profile.exists());
        app.prefs.port="COM42".into();
        app.save_preferences().unwrap();
        app.ports=vec!["COM43".into()];
        assert_eq!(app.radar_port(),"COM42");
        assert_eq!(super::super::local_preferences(&paths.prefs).unwrap().port,"COM42");
    }

    #[test]
    fn oled_capacity_hides_names_and_preserves_targeted_review() {
        use crate::control::OledChange;
        let Some(agent)=std::env::var_os("PRESSENSE_TEST_AGENT") else{return};
        let dir=tempfile::tempdir().unwrap();
        let ctx=egui::Context::default();
        let paths=native::Paths::new(agent.into(),dir.path().to_owned(),true);
        let mut app=Desktop::new_inner(&ctx,paths.clone(),"unused".into(),true,false,true);
        app.input_demo=false;
        let path=paths.root.join("oled.json");
        let mut settings=crate::oled::Settings::default();
        settings.apps=(0..32).map(|i|crate::oled::Rule{
            exe:format!("private{i}.exe"),foreground:true,action:crate::oled::Action::Off, playback: Default::default(),overrides:Default::default()
        }).collect();
        app.oled.update(&paths,&ctx,settings.clone()).unwrap();
        let before=std::fs::read(&path).unwrap();
        let request=|op|{
            let mut r=Request::new(Command::OledEdit);
            r.edit=Some(Edit::Oled(op));r
        };
        let by_name=|name:&str|request(OledChange::Rule{exe:name.into(),foreground:false,pause:false,playback:None});
        for name in ["private0.exe","unknown0.exe"] {
            assert_eq!(app.propose(by_name(name),&ctx),Err(Fault::Conflict));
            assert!(app.review.is_none());
        }
        let options=app.oled_options().unwrap();
        assert!(!options.to_string().contains("private"));
        let target=options["rules"][7]["target"].as_str().unwrap().to_owned();
        let change=request(OledChange::UpdateRule{target,foreground:false,pause:false,playback:None});
        let reply=app.propose(change.clone(),&ctx).unwrap();
        assert!(!reply.to_string().contains("private"));
        let mut denied=app.review.take().unwrap();
        denied.state="declined";
        assert!(app.commit_review(&denied,&ctx).is_err());
        assert_eq!(before,std::fs::read(&path).unwrap());
        app.propose(change,&ctx).unwrap();
        let approved=app.review.take().unwrap();
        assert!(approved.text.contains("private7.exe"));
        assert_eq!(app.commit_review(&approved,&ctx),Ok("saved"));
        settings.apps[7].foreground=false;
        settings.apps[7].action=crate::oled::Action::Only;
        assert_eq!(app.oled.settings,settings);
        assert_eq!(serde_json::from_slice::<crate::oled::Settings>(&std::fs::read(&path).unwrap()).unwrap(),settings);
        settings.apps.pop();
        app.oled.update(&paths,&ctx,settings).unwrap();
        let prior=std::fs::read(&path).unwrap();
        for name in ["private0.exe","unknown0.exe"] {
            let reply=app.propose(by_name(name),&ctx).unwrap();
            assert_eq!(reply["state"],"pending");
            assert!(!reply.to_string().contains(name));
            app.review=None;
            assert_eq!(prior,std::fs::read(&path).unwrap());
        }
    }

    #[test]
    fn oled_large_saved_rule_set_returns_a_specific_fault() {
        let temp=tempfile::tempdir().unwrap();
        let paths=crate::native::Paths::new("unused".into(),temp.path().to_owned(),true);
        let ctx=eframe::egui::Context::default();
        let mut app=Desktop::new_inner(&ctx,paths.clone(),"unused".into(),true,false,true);
        let mut settings=crate::oled::Settings::default();
        settings.screens=(0..16).map(|i|crate::oled::Screen::new(format!("{i:060}"))).collect();
        let overrides=settings.screens.iter().map(|s|(s.id.clone(),crate::oled::Overrides{seconds:Some(60),..Default::default()})).collect::<std::collections::BTreeMap<_,_>>();
        settings.apps=(0..32).map(|i|crate::oled::Rule{exe:format!("a{i}.exe"),foreground:true,action:crate::oled::Action::Inherit, playback: Default::default(),overrides:overrides.clone()}).collect();
        app.oled.update(&paths,&ctx,settings).unwrap();
        assert_eq!(app.oled_options(),Err(crate::control::Fault::TooLarge));
    }
    #[test]
    fn oled_changes_are_opaque_reviewed_and_revalidated() {
        use crate::control::OledChange;
        let Some(agent)=std::env::var_os("PRESSENSE_TEST_AGENT") else{return};
        let dir=tempfile::tempdir().unwrap();
        let ctx=egui::Context::default();
        let paths=native::Paths::new(agent.into(),dir.path().to_owned(),true);
        let mut app=Desktop::new_inner(&ctx,paths.clone(),"unused".into(),true,false,true);
        app.input_demo=false;
        let path=paths.root.join("oled.json");
        let listed=vec![("Private screen  SDR".into(),"Private-id".into()),("Second  advanced color or unknown".into(),"B".into()),
            ("Third  Advanced color (blackout only)".into(),"C".into())];
        app.install_displays(listed.clone());
        let choices=app.oled_options().unwrap();
        assert!(!choices.to_string().contains("Private"));
        assert_eq!(choices["screens"][1]["listed_sdr"],false);
        let req=|payload:serde_json::Value|{
            let mut r=Request::new(Command::OledEdit);
            r.edit=Some(Edit::Oled(serde_json::from_value::<OledChange>(payload).unwrap()));
            r
        };
        let screen=|i:usize,seconds:u32|req(json!({"op":"screen","target":choices["screens"][i]["target"],"enabled":true,"seconds":seconds,
                "pointer":true,"focus":true,"input":false,"blackout":false,"brightness":15}));
        assert_eq!(app.propose(screen(1,5),&ctx),Err(Fault::Unavailable));
        assert_eq!(choices["screens"][2]["software_blackout_only"],true);
        assert_eq!(app.propose(screen(2,5),&ctx),Err(Fault::Unavailable));
        let blackout=|i:usize,brightness:Option<u8>|req(json!({"op":"screen","target":choices["screens"][i]["target"],"enabled":true,"seconds":5,
                "pointer":true,"focus":true,"input":false,"blackout":true,"brightness":brightness}));
        assert_eq!(app.propose(blackout(1,None),&ctx),Err(Fault::Unavailable));
        assert_eq!(app.propose(blackout(2,Some(0)),&ctx),Err(Fault::Unavailable));
        assert_eq!(app.propose(blackout(2,None),&ctx).unwrap()["state"],"pending");
        app.review=None;
        assert!(!path.exists());
        assert_eq!(app.propose(screen(0,0),&ctx),Err(Fault::Invalid));
        app.propose(screen(0,5),&ctx).unwrap();
        let stale=app.review.take().unwrap();
        assert!(stale.text.contains("DDC/CI") && !path.exists());
        app.install_displays(vec![]);
        assert!(app.commit_review(&stale,&ctx).is_err());
        assert!(!path.exists());
        app.install_displays(listed);
        let commit=|app:&mut Desktop,r:Request|{
            assert_eq!(app.propose(r,&ctx).unwrap()["state"],"pending");
            let decision=app.review.take().unwrap();
            assert_eq!(app.commit_review(&decision,&ctx),Ok("saved"));
        };
        commit(&mut app,screen(0,7));
        assert!(!app.oled.settings.enabled);
        assert_eq!(app.oled.settings.screens[0].seconds,7);
        commit(&mut app,req(json!({"op":"rule","exe":"Player.exe","foreground":true,"pause":true})));
        let summary=app.oled_options().unwrap();
        assert!(!summary.to_string().contains("player"));
        let id=&summary["rules"][0]["target"];
        commit(&mut app,req(json!({"op":"update_rule","target":id,"foreground":false,"pause":false})));
        let disk:crate::oled::Settings=serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(!disk.apps[0].foreground && disk.apps[0].action==crate::oled::Action::Only);
        commit(&mut app,req(json!({"op":"policy","enabled":false,"mode":"force_off"})));
        commit(&mut app,req(json!({"op":"app_mode","target":id,"action":"on","foreground":true})));
        assert!(!app.oled.settings.armed());
        commit(&mut app,blackout(2,None));
        let customize=|i:usize,settings:serde_json::Value|req(json!({"op":"override","target":id,
            "screen":choices["screens"][i]["target"],"settings":settings}));
        assert_eq!(app.propose(customize(2,json!({"method":{"dim":20}})),&ctx),Err(Fault::Unavailable));
        assert_eq!(app.propose(customize(0,json!({"seconds":0})),&ctx),Err(Fault::Invalid));
        let before=std::fs::read(&path).unwrap();
        app.propose(customize(0,json!({"method":{"dim":20}})),&ctx).unwrap();
        assert!(app.review.take().unwrap().text.contains("20%"));
        assert_eq!(before,std::fs::read(&path).unwrap());
        commit(&mut app,customize(2,json!({"method":"blackout","seconds":19})));
        let options=app.oled_options().unwrap();
        assert_eq!(options["rules"][0]["overrides"][0]["settings"]["seconds"],19);
        assert!(!options.to_string().contains("Private") && !options.to_string().contains("player"));
        commit(&mut app,req(json!({"op":"remove_screen","target":choices["screens"][2]["target"]})));
        assert!(app.oled.settings.apps[0].overrides.is_empty());
        commit(&mut app,req(json!({"op":"policy","enabled":false,"mode":"follow"})));
        assert!(app.oled.settings.armed() && !app.oled.settings.enabled);
        commit(&mut app,req(json!({"op":"remove_rule","target":id})));
        commit(&mut app,req(json!({"op":"remove_screen","target":choices["screens"][0]["target"]})));
        assert!(app.oled.settings.apps.is_empty() && app.oled.settings.screens.is_empty());
        let key=req(json!({"op":"shortcut","chord":"Ctrl+Alt+K"}));
        app.propose(key.clone(),&ctx).unwrap();
        let pending=app.review.take().unwrap();
        assert!(pending.text.contains("Ctrl+Alt+K"));
        assert!(!paths.prefs.exists());
        app.shortcut_draft.insert("pause".into(),"Ctrl+Alt+K".into());
        assert_eq!(app.commit_review(&pending,&ctx),Err(Fault::Conflict));
        assert!(matches!(app.oled_proposal(&OledChange::Shortcut{chord:"Ctrl+Alt+K".into()}),Err(Fault::Invalid)));
        assert!(!paths.prefs.exists());
        // Exercise the existing simulation save adapter, never register a real shortcut.
        app.input_demo=true;
        app.shortcut_draft.clear();
        app.commit_oled(&OledChange::Shortcut{chord:"Ctrl+Alt+K".into()},&pending.text,&ctx).unwrap();
        assert_eq!(super::super::local_preferences(&paths.prefs).unwrap().shortcuts["oled"],"Ctrl+Alt+K");
        let clear=OledChange::Shortcut{chord:String::new()};
        let text=app.oled_proposal(&clear).unwrap().text;
        app.commit_oled(&clear,&text,&ctx).unwrap();
        assert_eq!(super::super::local_preferences(&paths.prefs).unwrap().shortcuts["oled"],"");
    }

    #[test]
    fn oled_review_is_explicit_and_bound_to_the_selected_screens(){
        let Some(agent)=std::env::var_os("PRESSENSE_TEST_AGENT") else{return};
        let dir=tempfile::tempdir().unwrap();
        let ctx=egui::Context::default();
        let paths=native::Paths::new(agent.into(),dir.path().to_owned(),true);
        let mut app=Desktop::new_inner(&ctx,paths.clone(),"unused".into(),true,false,true);
        app.input_demo=false;
        let mut settings=crate::oled::Settings::default();
        settings.screens.push(crate::oled::Screen::new("A".into()));
        app.oled.update(&paths,&ctx,settings.clone()).unwrap();
        let pending=app.propose(Request::new(Command::OledOn),&ctx).unwrap();
        assert_eq!(pending["state"],"pending");
        assert!(!app.oled.settings.enabled);
        let stale=app.review.take().unwrap();
        settings.screens[0].seconds=120;
        app.oled.update(&paths,&ctx,settings).unwrap();
        assert_eq!(app.commit_review(&stale,&ctx),Err(Fault::Conflict));
        for (cmd,expected) in [(Command::OledOn,true),(Command::OledOff,false)]{
            app.propose(Request::new(cmd),&ctx).unwrap();
            let review=app.review.take().unwrap();
            assert_eq!(app.commit_review(&review,&ctx),Ok("saved"));
            assert_eq!(app.oled.settings.enabled,expected);
        }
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
    fn guided_actions_open_the_existing_route_without_producing_evidence() {
        let Some(agent) = std::env::var_os("PRESSENSE_TEST_AGENT") else {
            return;
        };
        if option_env!("PRESSENSE_HELPER_SHA256").is_none() {
            return;
        }
        use Command::*;
        for (cmd, dest) in [
            (Capture, super::super::Page::Tune),
            (Compare, super::super::Page::Tune),
            (Check, super::super::Page::Tune),
            (Apply, super::super::Page::Tune),
            (GroupApply, super::super::Page::Settings),
            (Identify, super::super::Page::Devices),
            (Recover, super::super::Page::Devices),
            (Flash, super::super::Page::Devices),
        ] {
            let root = tempfile::tempdir().unwrap();
            let paths = native::Paths::new(agent.clone().into(), root.path().to_owned(), true);
            let ctx = egui::Context::default();
            let mut app =
                super::Desktop::new_inner(&ctx, paths.clone(), "unused".into(), true, false, true);
            app.input_demo = false;
            app.propose(Request::new(cmd), &ctx).unwrap();
            assert!(app.page == super::super::Page::Live && !app.wizard.open);
            let r = app.review.take().unwrap();
            assert_eq!(app.commit_review(&r, &ctx), Ok("handed_off"));
            assert!(app.page == dest && app.wizard.open == (dest == super::super::Page::Devices));
            assert!(
                !app.wizard.busy() && !app.tuning.has_live() && !app.tuning.validation.active()
            );
            assert!(app.live.is_none() && !paths.profile.exists() && !paths.prefs.exists());
        }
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
        let mut restore = Request::new(Command::ConfigRollback);
        let revision = app.rollback_revision().unwrap();
        restore.edit = Some(Edit::Revision(revision + 1));
        assert_eq!(app.propose(restore.clone(), &ctx), Err(Fault::Conflict));
        restore.edit = Some(Edit::Revision(revision));
        app.propose(restore.clone(), &ctx).unwrap();
        let consent = app.review.take().unwrap();
        assert_eq!(app.commit_review(&consent, &ctx), Ok("saved"));
        assert_eq!(std::fs::read_to_string(&paths.profile).unwrap(), legacy);
        assert_eq!(app.rollback_revision(), None);
        assert_eq!(app.propose(restore, &ctx), Err(Fault::Conflict));
    }
}
