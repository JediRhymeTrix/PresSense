//! Shared Settings panel. Only the owner can act on its typed local intents.
use crate::app_update_policy::{Channel, Settings};
use eframe::egui;
use semver::Version;

#[cfg(any(test, target_os = "macos", target_os = "linux"))]
#[path = "app_update_fallback.rs"]
pub(crate) mod manual_update;

const RELEASES: &str = "https://github.com/JediRhymeTrix/PresSense/releases";

fn canonical_release_page(version: Option<&str>)->String {
    version.filter(|text|text.len()<=64).and_then(|text|Version::parse(text).ok()
        .filter(|version|version.to_string()==text&&Channel::Alpha.allows(version)))
        .map_or_else(||RELEASES.to_owned(),|version|format!("{RELEASES}/tag/v{version}"))
}

pub(crate) fn exact_release_link(ui:&mut egui::Ui,version:Option<&str>){
    let url=canonical_release_page(version);
    ui.hyperlink_to(if url==RELEASES{"GitHub Releases"}else{"Release notes and manual downloads"},url);
}

#[test]
fn release_browser_link_is_exact_or_falls_back() {
    assert_eq!(canonical_release_page(Some("0.2.0-alpha.19.1")),format!("{RELEASES}/tag/v0.2.0-alpha.19.1"));
    assert_eq!(canonical_release_page(Some("0.2.0-alpha.19.01")),RELEASES);
    assert_eq!(canonical_release_page(Some("0.2.0-beta.4")),format!("{RELEASES}/tag/v0.2.0-beta.4"));
    for bad in [None,Some("https://other.example"),Some("0.2.0+meta"),Some("0.2.0-preview.2")] {
        assert_eq!(canonical_release_page(bad),RELEASES);
    }
}


pub(crate) fn information_heading(ui: &mut egui::Ui) {
    ui.strong("App updates");
    ui.label(concat!("Current version: ", env!("CARGO_PKG_VERSION")));
}

pub(crate) fn documentation(ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.hyperlink_to("Documentation", "https://jedirhymetrix.github.io/PresSense/");
        ui.hyperlink_to("Source on GitHub", "https://github.com/JediRhymeTrix/PresSense");
    });
}

// Information is deliberately represented by a distinct, unverified type.
use crate::{update_discovery::{Candidate, Channel as DiscoveryChannel, Error}, update_information::InfoJob};

pub(crate) struct Information {
    preferences: Settings,
    phase: InfoPhase,
    last_release: Option<(String,String)>,
    job: Option<InfoJob>,
    permitted: bool,
    inspected_launch: bool,
    paths: crate::native::Paths,
    saved_preferences: Option<crate::update_information_prefs::Seen>,
    saving: Option<std::sync::mpsc::Receiver<Result<crate::update_information_prefs::Seen, String>>>,
    preference_error: bool,
    sequence: u64,
    remote_scope: Option<crate::alerts::PreviewGuard>,
    owner_current: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(any(target_os="macos",target_os="linux"))]
    manual_verify: Option<manual_update::verify::Job>,
    #[cfg(any(target_os="macos",target_os="linux"))]
    manual_result: Option<Result<(), &'static str>>,
    #[cfg(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check"))]
    manual_download: Option<(u64, crate::update_information::DownloadJob<crate::app_update_fallback_archive::StagedArchive>)>,
    #[cfg(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check"))]
    extracted: Option<(u64,std::sync::Arc<crate::app_update_fallback_archive::RetainedStage>)>,
    #[cfg(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check"))]
    manual_failure: bool,
    #[cfg(all(target_os="macos",target_arch="aarch64",feature="manual-app-download",feature="informational-update-check"))]
    manual_reveal: Option<std::sync::Arc<manual_update::RevealGeneration>>,

}
enum InfoPhase { Idle, Checking, Current, Found(Candidate), Failed }

fn owner_gate(owner: &std::sync::atomic::AtomicBool, scope: Option<&crate::alerts::PreviewGuard>) -> bool {
    owner.load(std::sync::atomic::Ordering::Acquire)
        && scope.is_none_or(|guard| guard())
        && owner.load(std::sync::atomic::Ordering::Acquire)
}

impl Information {
    // Snapshot only. Never collect a job, open a file or run a check on Share.
    pub(crate) fn diagnostics(&self) -> crate::diagnostics::Updates {
        use crate::diagnostics::Check;
        let check = match self.phase {
            InfoPhase::Idle if !self.permitted => Check::Unavailable,
            InfoPhase::Idle => Check::Idle,
            InfoPhase::Checking => Check::Checking,
            InfoPhase::Current => Check::Current,
            InfoPhase::Found(_) => Check::Listed,
            InfoPhase::Failed => Check::Failed,
        };
        #[cfg(not(any(target_os="macos",target_os="linux")))]
        let stage = None;
        #[cfg(any(target_os="macos",target_os="linux"))]
        let stage = {
            #[cfg(not(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check")))]
            let download = (false, false, false);
            #[cfg(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check"))]
            let download = (self.manual_download.is_some(), self.manual_failure, self.extracted.is_some());
            crate::diagnostics::archive_stage(self.manual_verify.is_some(), self.manual_result.as_ref().map(Result::is_ok),
                download.0, download.1, download.2)
        };
        crate::diagnostics::Updates { check, preferences_error: self.preference_error, stage,
            active_confirmed: None, rollback_confirmed: None }
    }

    pub(crate) fn new(paths: &crate::native::Paths, permitted: bool) -> Self {
        let mut state = Self { preferences: Settings { check_on_launch: false, ..Settings::default() },
            phase: InfoPhase::Idle, last_release: None, job: None, permitted: permitted && crate::update_information::supported(), inspected_launch: false,
            paths: paths.clone(), saved_preferences: None, saving: None, preference_error: false, sequence: 1, remote_scope: None, owner_current: Default::default(),
            #[cfg(any(target_os="macos",target_os="linux"))]
            manual_verify: None,
            #[cfg(any(target_os="macos",target_os="linux"))]
            manual_result: None,
            #[cfg(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check"))]
            manual_download: None,
            #[cfg(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check"))]
            extracted: None,
            #[cfg(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check"))]
            manual_failure: false,
            #[cfg(all(target_os="macos",target_arch="aarch64",feature="manual-app-download",feature="informational-update-check"))]
            manual_reveal: None };
        state.owner_current.store(true, std::sync::atomic::Ordering::Release);
        if permitted {
            match crate::update_information_prefs::load(paths) {
                Ok(saved) => { state.preferences = saved.settings; state.saved_preferences = Some(saved); }
                Err(_) => state.preference_error = true,
            }
        }
        state
    }

    fn save_preferences(&mut self, settings: Settings, scope: Option<crate::alerts::PreviewGuard>,
        ctx: &egui::Context)
    {
        if self.saving.is_some() { return; }
        let Some(previous) = self.saved_preferences.clone() else { self.preference_error = true; return; };
        let paths = self.paths.clone();
        let owner = self.owner_current.clone();
        let ctx = ctx.clone();
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let started = std::thread::Builder::new().name("PresSense update preferences".into()).spawn(move || {
            let result = crate::update_information_prefs::save(&paths, &previous, settings,
                || owner_gate(&owner, scope.as_ref()));
            let _ = send.send(result);
            ctx.request_repaint();
        });
        if started.is_ok() { self.saving = Some(receive); } else { self.preference_error = true; }
    }

    fn start(&mut self, ctx: &egui::Context, scope: Option<crate::alerts::PreviewGuard>) {
        if !self.permitted || self.job.is_some() { return; }
        let Ok(installed) = Version::parse(env!("CARGO_PKG_VERSION")) else { return; };
        let channel = match self.preferences.channel {
            Channel::Stable => DiscoveryChannel::Stable,
            Channel::Beta => DiscoveryChannel::Beta,
            Channel::Alpha => DiscoveryChannel::Alpha,
        };
        let ctx = ctx.clone();
        let owner = self.owner_current.clone();
        let allowed: crate::alerts::PreviewGuard = std::sync::Arc::new(move || owner_gate(&owner, scope.as_ref()));
        self.job = InfoJob::start_guarded(installed, channel, allowed, move || ctx.request_repaint());
        self.phase = if self.job.is_some() { InfoPhase::Checking } else { InfoPhase::Failed };
    }

    pub(crate) fn on_launch(&mut self, ctx: &egui::Context) {
        if !std::mem::replace(&mut self.inspected_launch, true) && !self.preference_error && self.preferences.check_on_launch {
            self.start(ctx, None);
        }
    }

    #[cfg(all(windows, feature = "verified-app-updates"))]
    pub(crate) fn writing_preferences(&self) -> bool { self.saving.is_some() }

    pub(crate) fn cancel(&mut self) {
        #[cfg(any(target_os="macos",target_os="linux"))]
        { self.manual_verify=None; self.manual_result=None; }
        #[cfg(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check"))]
        { self.stop_manual_download(); self.extracted=None; self.manual_failure=false; }
        if let Some(job) = &self.job { job.cancel(); }
    }

    pub(crate) fn retire(&mut self) {
        self.owner_current.store(false, std::sync::atomic::Ordering::Release);
        self.permitted = false;
        self.cancel();
    }

    pub(crate) fn collect(&mut self) {
        if self.remote_scope.as_ref().is_some_and(|guard| !guard()) {
            self.cancel();
            self.remote_scope = None;
        }
        if let Some(result) = self.saving.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(String::new())),
        }) {
            self.saving = None;
            match result {
                Ok(saved) => { self.preferences = saved.settings; self.saved_preferences = Some(saved); }
                Err(_) => self.preference_error = true,
            }
        }
        if let Some(result) = self.job.as_ref().and_then(InfoJob::poll) {
            self.job = None;
            self.remote_scope = None;
            self.phase = match result {
                Ok(Some(candidate)) => {
                    let notes=candidate.changelog().chars().filter(|c|!c.is_control()||*c=='\n')
                        .take(384).collect();
                    self.last_release=Some((candidate.version().to_string(),notes));
                    InfoPhase::Found(candidate)
                }
                Ok(None) => { self.last_release=None; InfoPhase::Current }
                Err(Error::Cancelled) => InfoPhase::Idle,
                Err(_) => InfoPhase::Failed,
            };
        }
    }

    pub(crate) fn projection(&self) -> InformationView {
        let (phase, release) = match &self.phase {
            InfoPhase::Idle => (0, None),
            InfoPhase::Checking => (1, None),
            InfoPhase::Current => (2, None),
            InfoPhase::Failed => (3, self.last_release.clone()),
            InfoPhase::Found(candidate) => {
                let notes: String = candidate.changelog().chars().filter(|c| !c.is_control() || *c == '\n')
                    .take(384).collect();
                (4, Some((candidate.version().to_string(), notes)))
            }
        };
        InformationView { preferences: self.preferences, permitted: self.permitted,
            preference_error: self.preference_error, busy: self.job.is_some() || self.saving.is_some(), saving: self.saving.is_some(), sequence: self.sequence,
            phase, release }
    }

    pub(crate) fn apply(&mut self, edit: InfoEdit, sequence: u64, ctx: &egui::Context,
        remote_scope: Option<crate::alerts::PreviewGuard>) {
        self.collect();
        if !self.permitted || self.saving.is_some() || sequence != self.sequence || sequence == u64::MAX
            || remote_scope.as_ref().is_some_and(|guard| !guard()) { return; }
        match edit {
            InfoEdit::Check if self.job.is_none() => {
                self.cancel();
                self.sequence += 1;
                self.start(ctx, remote_scope.clone());
                if self.job.is_some() { self.remote_scope = remote_scope; }
            }
            InfoEdit::Preferences(edit) if edit != self.preferences && !self.preference_error => {
                self.sequence += 1;
                self.cancel();
                self.phase = InfoPhase::Idle;
                self.last_release=None;
                self.save_preferences(edit, remote_scope, ctx);
            }
            _ => {}
        }
    }

    pub(crate) fn render(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.render_for_owner(ui, ctx, false, false);
    }

    #[cfg(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check"))]
    pub(crate) fn stop_manual_download(&mut self) {
        self.manual_download=None;
        #[cfg(all(target_os="macos",target_arch="aarch64",feature="manual-app-download",feature="informational-update-check"))]
        self.revoke_manual_reveal();
    }

    #[cfg(all(target_os="macos",target_arch="aarch64",feature="manual-app-download",feature="informational-update-check"))]
    fn revoke_manual_reveal(&mut self) {
        if let Some(old)=self.manual_reveal.take(){old.revoke();}
    }

    #[cfg(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check"))]
    fn draw_portable_download(&mut self, ui:&mut egui::Ui, ctx:&egui::Context, name:&str) {
        use crate::update_information::DownloadJob;
        use crate::{app_update_fallback_archive, update_discovery::Error};
        if !ctx.input(|i| i.focused&&!i.viewport().close_requested()) {
            self.stop_manual_download();return;
        }
        if self.manual_download.as_ref().is_some_and(|(seq,_)|*seq!=self.sequence){
            self.stop_manual_download();
        }
        if let Some(result)=self.manual_download.as_ref().and_then(|(_,job)|job.poll()) {
            self.stop_manual_download();
            match result {
                Ok(stage)=>{
                    if let Ok(stage)=stage.retain(){
                        // Generic Downloads reveal is automatic. Opening the exact
                        // child from a path-only file manager needs a fresh user click.
                        #[cfg(target_os="linux")]
                        let _=manual_update::open_downloads();
                        self.extracted=Some((self.sequence,std::sync::Arc::new(stage)));
                    } else {self.manual_failure=true;}
                }
                Err(_)=>self.manual_failure=true,
            }
        }
        #[cfg(target_os="linux")]
        ui.label("Use this only for a portable copy. For package-managed PresSense, use your package manager.");
        #[cfg(target_os="macos")]
        ui.label("This stages a quarantined copy; it cannot install or open the downloaded app.");
        if self.manual_download.is_some(){
            if ui.button("Cancel download").clicked(){self.stop_manual_download();}
        } else if ui.button("Download and extract into Downloads").clicked(){
            self.manual_failure=false;
            #[cfg(all(target_os="macos",target_arch="aarch64",feature="manual-app-download",feature="informational-update-check"))]
            self.revoke_manual_reveal();
            self.extracted=None;
            if let InfoPhase::Found(candidate)=&self.phase {
                let repaint=ctx.clone();
                #[cfg(target_os="macos")]
                let tag=format!("v{}",candidate.version());
                self.manual_download=DownloadJob::start(candidate.clone(),name.to_owned(),move |artifact,live|{
                    if !live(){return Err(Error::Cancelled);}
                    let dirs=directories::UserDirs::new().ok_or(Error::Transfer)?;
                    let parent=dirs.download_dir().ok_or(Error::Transfer)?;
                    #[cfg(target_os="linux")]
                    let staged=app_update_fallback_archive::extract_verified_tar_gz(
                        artifact.file,artifact.size,artifact.checksum,
                        app_update_fallback_archive::ArchiveLayout::LinuxX64,parent,live);
                    #[cfg(target_os="macos")]
                    let staged=app_update_fallback_archive::extract_verified_mac_tar_gz(
                        artifact.file,artifact.size,artifact.checksum,&tag,parent,live);
                    staged.map_err(|_|Error::BadResponse)
                },move||repaint.request_repaint()).map(|job|(self.sequence,job));
                if self.manual_download.is_none(){self.manual_failure=true;}
            }
        }
        if self.manual_failure{
            ui.weak("Could not safely download, compare or extract this release. Use the official browser download instead.");
        }
        if let Some((sequence,stage))=&self.extracted {
            if *sequence==self.sequence {
                ui.label("Release checksum matched. Files extracted into a separate Downloads folder. Nothing was installed or started.");
                if let Some(leaf)=stage.leaf(){ui.label(leaf.to_string_lossy());}
                let name=if cfg!(target_os="macos") {"Show in Finder"} else {"Open extracted folder"};
                if ui.button(name).clicked(){
                    #[cfg(target_os="linux")]
                    let _=manual_update::open_retained(stage.clone());
                    #[cfg(all(target_os="macos",target_arch="aarch64",feature="manual-app-download",feature="informational-update-check"))]
                    {
                        let stage=stage.clone();
                        self.revoke_manual_reveal();
                        let generation=std::sync::Arc::new(manual_update::RevealGeneration::new());
                        self.manual_reveal=Some(generation.clone());
                        let _=manual_update::select_retained(stage,generation,self.owner_current.clone(),ctx.clone());
                    }
                }
            }
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn render_manual_install(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        if !self.permitted { return false; }
        let target=manual_update::current_target();
        let archive=match &self.phase {
            InfoPhase::Found(candidate)=>manual_update::canonical_archive(target,&candidate.version().to_string()),
            _=>None,
        };
        let download=match (&self.phase,&archive) {
            (InfoPhase::Found(candidate),Some(name))=>candidate.manual_download(name),
            _=>None,
        };
        let checksum=match &self.phase {
            InfoPhase::Found(candidate) if download.is_some()=>candidate.manual_checksum(),
            _=>None,
        };
        if self.manual_verify.as_ref().is_some_and(|job|job.sequence!=self.sequence
            ||archive.as_deref()!=Some(job.archive.as_str())){
            self.manual_verify=None;
            self.manual_result=None;
        }
        if let Some(result)=self.manual_verify.as_ref().and_then(|job|job.reply.try_recv().ok()){
            self.manual_verify=None;
            self.manual_result=Some(result);
        }
        let steps=manual_update::steps(target,download.as_ref().and(archive.as_deref()));
        let mut quit=false;
        let _disclosure = egui::CollapsingHeader::new("Install a downloaded release manually").show(ui, |ui| {
            match (&download,&archive) {
                (Some(url),Some(name))=>{ui.hyperlink_to(format!("Download {name} in browser"),url);}
                _=>{
                    let page=match &self.phase {
                        InfoPhase::Found(candidate)=>candidate.release_page(),
                        InfoPhase::Failed=>canonical_release_page(self.last_release.as_ref().map(|(version,_)|version.as_str())),
                        _=>RELEASES.to_owned(),
                    };
                    ui.hyperlink_to("Open official GitHub release downloads",page);
                }
            }
            if let Some(url)=&checksum{ui.hyperlink_to("Download SHA256SUMS in browser",url);}
            #[cfg(all(target_os="macos",not(all(target_arch="aarch64",feature="manual-app-download",feature="informational-update-check"))))]
            ui.weak("On macOS, download in your browser and compare the release checksum before opening the archive in Finder.");
            #[cfg(all(any(target_os="linux",all(target_os="macos",target_arch="aarch64")),feature="manual-app-download",feature="informational-update-check"))]
            if let Some(name)=download.as_ref().and(archive.as_deref()){
                self.draw_portable_download(ui,ctx,name);
            }
            ui.label(&steps);
            ui.hyperlink_to("How to verify your download",
                "https://jedirhymetrix.github.io/PresSense/releases.html#verify-a-download");
            ui.weak("Browser downloads are separate. PresSense can compare their local release checksum but does not install them. If your browser saved the file elsewhere, use its Downloads history.");
            let active=ctx.input(|i| i.focused && !i.viewport().close_requested());
            ui.add_enabled_ui(active, |ui| {
                if checksum.is_some() {
                    if ui.add_enabled(self.manual_verify.is_none(),egui::Button::new("Compare files in Downloads")).clicked(){
                        self.manual_result=None;
                        self.manual_verify=archive.clone().and_then(|name|
                            manual_update::verify::Job::start(self.sequence,name,ctx.clone()));
                        if self.manual_verify.is_none(){self.manual_result=Some(Err("Could not start the checksum check."));}
                    }
                    if self.manual_verify.is_some(){ui.label("Comparing the local release checksum…");}
                    match self.manual_result {
                        Some(Ok(()))=>{ui.label("The local file matched this release checksum. This is not signature or notarization verification.");}
                        Some(Err(reason))=>{ui.label(reason);}
                        None=>(),
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Copy installation steps").clicked(){ctx.copy_text(steps.clone());}
                    if ui.button("Open Downloads").clicked(){
                        manual_update::open_downloads();
                    }
                    if ui.button("Copy steps and quit PresSense").clicked(){
                        ctx.copy_text(steps.clone());
                        quit=true;
                    }
                });
            });
        });
        #[cfg(all(target_os="macos",target_arch="aarch64",feature="manual-app-download",feature="informational-update-check"))]
        if _disclosure.body_response.is_none() {self.revoke_manual_reveal();}
        quit
    }

    #[cfg(all(windows, feature = "verified-app-updates"))]
    pub(crate) fn committed_track(&self) -> Channel { self.preferences.channel }

    pub(crate) fn render_for_owner(&mut self, ui: &mut egui::Ui, ctx: &egui::Context,
        managed_available: bool, managed_busy: bool) -> Option<InfoEdit> {
        self.collect();
        let mut view = self.projection();
        view.busy |= managed_busy;
        let edit = view.render_mode(ui, ctx.input(|i| i.focused && !i.viewport().close_requested()),
            managed_available)?;
        if !managed_available || !matches!(edit, InfoEdit::Check) {
            self.apply(edit, view.sequence, ctx, None);
        }
        Some(edit)
    }
}

impl Drop for Information {
    fn drop(&mut self) { self.retire(); }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InfoEdit { Check, Preferences(Settings) }

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InformationView {
    preferences: Settings,
    permitted: bool,
    preference_error: bool,
    busy: bool,
    saving: bool,
    pub(crate) sequence: u64,
    phase: u8,
    release: Option<(String, String)>,
}

impl InformationView {
    pub(crate) fn render(&self, ui: &mut egui::Ui, focused: bool) -> Option<InfoEdit> {
        self.render_mode(ui, focused, false)
    }

    fn render_mode(&self, ui: &mut egui::Ui, focused: bool, managed: bool) -> Option<InfoEdit> {
        exact_release_link(ui,self.release.as_ref().map(|(version,_)|version.as_str()));
        let focused = self.permitted && focused;
        let mut edit = self.preferences;
        ui.add_enabled_ui(focused && !self.preference_error && !self.saving, |ui| {
            track_picker(ui, &mut edit.channel);
            ui.checkbox(&mut edit.check_on_launch, "Check for updates on launch");
        });
        let check = ui.add_enabled(focused && !self.busy, egui::Button::new("Check now")).clicked();
        if !self.permitted { ui.weak("Update checks are unavailable in this session."); }
        if self.saving { ui.weak("Saving update preferences."); }
        if self.preference_error { ui.weak("Update preferences could not be confirmed. Reopen PresSense to retry saving."); }
        match self.phase {
            1 => { ui.label("Checking GitHub for release information."); }
            2 => { ui.label("GitHub did not list a newer release on this channel. PresSense will not downgrade."); }
            3 => {
                ui.label("Could not check GitHub. Nothing was downloaded or installed.");
                if let Some((_,notes))=&self.release {
                    ui.weak("Showing the previously listed release from this channel.");
                    if !notes.is_empty(){egui::CollapsingHeader::new("Previous changelog excerpt").show(ui,|ui|{ui.label(notes);});}
                }
            }
            4 => if let Some((version, notes)) = self.release.as_ref().filter(|(v, _)| v.len() <= 64) {
                if let Ok(version) = Version::parse(version) {
                    ui.label(format!("Available on GitHub: {version}"));
                    if !notes.is_empty() {
                        egui::CollapsingHeader::new("Changelog excerpt").show(ui, |ui| { ui.label(notes); });
                    }
                }
            },
            _ => {}
        }
        ui.weak(if managed {
            "Checks and verifies an eligible managed package. Installation requires a separate local review."
        } else {
            "This check lists releases only. It does not verify, download, or install an update."
        });
        if focused && edit != self.preferences { Some(InfoEdit::Preferences(edit)) }
        else if check { Some(InfoEdit::Check) } else { None }
    }
}

#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[test]
fn information_owner_quit_during_native_focus_probe_denies_late_request() {
    use crate::app::no_tray_close::{CloseFlow, Token};
    use std::{sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, time::Instant};
    let current = Arc::new(AtomicBool::new(true));
    let quit = current.clone();
    let token = Token { generation: 7, order: 9 };
    let flow = Arc::new(Mutex::new(CloseFlow::new(7)));
    let renderer = flow.clone();
    let native: crate::alerts::PreviewGuard = Arc::new(move || {
        assert!(renderer.lock().unwrap().request_explicit_quit(token, Instant::now(),
            || quit.store(false, Ordering::Release)));
        true // the old renderer still reports focus before Leaving
    });
    assert!(!owner_gate(&current, Some(&native)));
    assert_eq!(flow.lock().unwrap().explicit_quit(), Some(token));
}

#[test]
fn diagnostics_update_results_never_promote_check_failure_to_rollback() {
    let root = tempfile::tempdir().unwrap();
    let paths = crate::native::Paths::new(root.path().join("unused"), root.path().to_owned(), true);
    let mut info = Information::new(&paths, false);
    assert!(matches!(info.diagnostics().check, crate::diagnostics::Check::Unavailable));
    info.last_release = Some(("sensitive".into(), "token".into()));
    info.phase = InfoPhase::Failed;
    info.preference_error = true;
    let summary = serde_json::to_value(info.diagnostics()).unwrap();
    assert_eq!(summary["check"], "failed");
    assert_eq!(summary["preferences_error"], true);
    assert!(summary["active_confirmed"].is_null() && summary["rollback_confirmed"].is_null());
    assert!(!summary.to_string().contains("sensitive") && !summary.to_string().contains("token"));
    assert!(info.job.is_none() && info.saving.is_none());
    #[cfg(any(target_os="macos",target_os="linux"))]
    {
        info.manual_result = Some(Err("sensitive"));
        assert_eq!(info.diagnostics().stage, Some("verification_failed"));
        info.manual_result = Some(Ok(()));
        assert_eq!(info.diagnostics().stage, Some("verified"));
    }
}

#[cfg(all(test, any(windows, unix), feature = "informational-update-check"))]
#[test]
fn information_preferences_default_off_and_do_not_change_profile_or_legacy_settings() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let paths = crate::native::Paths::new(root.join("unused-agent"), root, true);
    let mut info = Information::new(&paths, false);
    assert!(!info.preferences.check_on_launch);
    assert!(info.job.is_none());
    let ctx = egui::Context::default();
    info.on_launch(&ctx);
    assert!(info.job.is_none());
    let original = crate::update_information_prefs::load(&paths).unwrap();
    let saved = Settings { channel: Channel::Alpha, check_on_launch: true };
    let settled = crate::update_information_prefs::save(&paths, &original, saved, || true).unwrap();
    let reopened = Information::new(&paths, true);
    assert_eq!(reopened.preferences, saved);
    assert!(reopened.job.is_none());
    let mut replay = Information::new(&paths, false);
    replay.on_launch(&ctx);
    assert!(replay.job.is_none());
    let mut quitting = reopened;
    let lease = quitting.owner_current.clone();
    quitting.retire();
    assert!(!lease.load(std::sync::atomic::Ordering::Acquire));
    assert!(!quitting.permitted);
    std::fs::write(paths.root.join("update-information.json"), b"not-json").unwrap();
    let mut corrupt = Information::new(&paths, true);
    assert!(corrupt.preference_error);
    corrupt.on_launch(&ctx);
    assert!(corrupt.job.is_none());
    assert!(crate::update_information_prefs::save(&paths, &settled, Settings::default(), || true).is_err());
    assert!(!paths.profile.exists() && !paths.prefs.exists());
}

fn track_picker(ui: &mut egui::Ui, channel: &mut Channel) {
    egui::ComboBox::from_label("Update channel")
        .selected_text(match *channel { Channel::Stable => "Stable", Channel::Beta => "Beta", Channel::Alpha => "Alpha (Experimental)" })
        .show_ui(ui, |ui| {
            ui.selectable_value(channel, Channel::Stable, "Stable");
            ui.selectable_value(channel, Channel::Beta, "Beta");
            ui.selectable_value(channel, Channel::Alpha, "Alpha (Experimental)");
        });
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Status<'a> {
    Idle,
    Checking,
    Current,
    WaitingForNewer,
    VerificationUnavailable,
    FailedVerification,
    Available(&'a Version),
    ManagedExternally(&'a Version),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Intent {
    UpdatePreferences(Settings),
    CheckNow,
    ReviewVerifiedUpdate,
}

struct Panel<'a> {
    label: &'static str,
    version: Option<&'a Version>,
    check: bool,
    review: bool,
}

impl<'a> Panel<'a> {
    fn from_owner(status: Status<'a>, focused: bool) -> Self {
        use Status::*;
        let (label, version) = match status {
            Idle => ("Ready to check.", None),
            Checking => ("Checking for a verified update.", None),
            Current => ("No newer eligible version was verified.", None),
            WaitingForNewer => ("Waiting for a newer version on this channel. PresSense will not downgrade.", None),
            VerificationUnavailable => ("Update verification is unavailable. Open GitHub Releases for manual options.", None),
            FailedVerification => ("Could not verify the update. Nothing was installed.", None),
            Available(version) => ("Verified update available.", Some(version)),
            ManagedExternally(version) => ("Verified update available. Use your installation manager or GitHub Releases.", Some(version)),
        };
        Self { label, version, check: focused && !matches!(status, VerificationUnavailable | Checking),
            review: focused && matches!(status, Available(_)) }
    }
}

pub(crate) fn render(ui: &mut egui::Ui, installed: &Version, saved: Settings,
    status: Status<'_>, focused: bool) -> Option<Intent>
{
    let panel = Panel::from_owner(status, focused);
    ui.label(format!("Current version: {installed}"));
    if let Some(version) = panel.version { ui.label(format!("Available version: {version}")); }
    ui.label(panel.label);
    let version=panel.version.map(ToString::to_string);
    exact_release_link(ui,version.as_deref());
    let mut proposed = saved;
    ui.add_enabled_ui(focused, |ui| {
        egui::ComboBox::from_label("Update channel")
            .selected_text(match saved.channel { Channel::Stable => "Stable", Channel::Beta => "Beta", Channel::Alpha => "Alpha (Experimental)" })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut proposed.channel, Channel::Stable, "Stable");
                ui.selectable_value(&mut proposed.channel, Channel::Beta, "Beta");
                ui.selectable_value(&mut proposed.channel, Channel::Alpha, "Alpha (Experimental)");
            });
        ui.checkbox(&mut proposed.check_on_launch, "Check for updates on launch");
    });
    let mut choice = None;
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(panel.check, egui::Button::new("Check now")).clicked() { choice = Some(Intent::CheckNow); }
        if panel.review && ui.button("Review verified update").clicked() { choice = Some(Intent::ReviewVerifiedUpdate); }
    });
    if proposed != saved && focused { Some(Intent::UpdatePreferences(proposed)) } else { choice }
}

#[test]
fn app_update_panel_only_offers_review_for_live_verified_owner_state() {
    let available = Version::parse("2.0.0-beta.2").unwrap();
    assert!(!Panel::from_owner(Status::VerificationUnavailable, true).check);
    assert!(!Panel::from_owner(Status::Checking, true).check);
    assert!(Panel::from_owner(Status::Idle, true).check);
    assert!(!Panel::from_owner(Status::FailedVerification, true).review);
    assert!(!Panel::from_owner(Status::Available(&available), false).review);
    assert!(Panel::from_owner(Status::Available(&available), true).review);
    assert!(!Panel::from_owner(Status::ManagedExternally(&available), true).review);
    assert!(Panel::from_owner(Status::WaitingForNewer, true).label.contains("will not downgrade"));
}

#[cfg(test)]
pub(crate) fn fixture_click(label: &str, focused: bool, status: Status<'_>, installed: &Version, saved: Settings) -> Option<Intent> {
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect};
        let ctx = egui::Context::default();
        let mut paint = |events| {
            let mut intent = None;
            let out = ctx.run(RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(460., 300.))),
                events, ..Default::default()
            }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| intent = render(ui, installed, saved, status, focused));
            });
            (out, intent)
        };
        paint(vec![]);
        let (frame, _) = paint(vec![]);
        let click = frame.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label =>
                Some(text.pos + text.galley.size() * 0.5),
            _ => None,
        })?;
        paint(vec![Event::PointerMoved(click)]);
        let mut seen = None;
        for pressed in [true, false] {
            let (_, intent) = paint(vec![Event::PointerMoved(click), Event::PointerButton {
                pos: click, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }]);
            seen = intent.or(seen);
        }
        seen
    }
#[test]
fn app_update_render_manual_check_remains_available_with_launch_check_off() {
    use crate::app_update_policy::{Operation, Owner, Target};
    let installed = Version::parse("1.0.0").unwrap();
    let saved = Settings { check_on_launch: false, ..Settings::default() };
    let mut owner = Owner::new(saved, Target::WindowsX64, installed.clone(), [3; 32], 42);
    assert!(owner.on_launch().is_none());
    let command = fixture_click("Check now", true, Status::Idle, &installed, saved);
    assert_eq!(command, Some(Intent::CheckNow));
    if command == Some(Intent::CheckNow) {
        assert_eq!(owner.check_now().unwrap().operation, Operation::Check);
    }
    assert_eq!(fixture_click("Check now", false, Status::Idle, &installed, saved), None);
    assert_eq!(fixture_click("Check now", true, Status::VerificationUnavailable, &installed, saved), None);
}
