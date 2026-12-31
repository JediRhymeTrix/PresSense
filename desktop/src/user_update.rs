//! Signed per-user updates. No channel into an installed privileged owner.
use crate::app_update_policy::{managed_beta, managed_upgrade, Channel};
use crate::app_update_view::{Information, InfoEdit};
use eframe::egui;
use sha2::{Digest, Sha256};
use std::{ffi::c_void, fs, io::{self, BufRead, Write}, os::windows::io::AsRawHandle,
    path::{Path, PathBuf}, sync::{mpsc, Mutex}, time::{Duration, Instant}};

#[link(name = "kernel32")]
extern "system" {
    fn GetNamedPipeServerProcessId(pipe: *mut c_void, pid: *mut u32) -> i32;
    fn OpenProcess(access:u32, inherit:i32, pid:u32) -> *mut c_void;
    fn QueryFullProcessImageNameW(process:*mut c_void, flags:u32, path:*mut u16, size:*mut u32) -> i32;
    fn CloseHandle(handle:*mut c_void) -> i32;
}
#[link(name = "shell32")]
extern "system" {fn IsUserAnAdmin() -> i32;}

static START: Mutex<Option<String>>=Mutex::new(None);
pub(crate) fn entering()->bool { START.lock().is_ok_and(|s|s.is_some()) }
fn message(text:&str)->Option<()> {
    let mut out=io::stdout().lock();
    writeln!(out,"{text}").ok()?;
    out.flush().ok()
}
fn receive()->Option<String>{
    use std::io::Read;
    let mut line=String::new();
    io::stdin().lock().take(4096).read_line(&mut line).ok()?;
    line.strip_suffix('\n').map(String::from)
}
fn image_hash(path:&Path)->Option<[u8;32]>{
    let mut f=fs::File::open(path).ok()?;
    if !(1024..=96*1024*1024).contains(&f.metadata().ok()?.len()){return None}
    let mut sha=Sha256::new();
    io::copy(&mut f,&mut sha).ok()?;
    Some(sha.finalize().into())
}
fn hex(value:&str,n:usize)->bool{
    value.len()==n && value.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))
}

// The launcher starts only the measured desktop in its own job. Its private
// pipe must belong to the exact launcher paired with this slot. No arbitrary
// profile, image or download location is taken from the message or command line.
pub(crate) fn enter()->Option<PathBuf>{
    let mut pid=0;
    if unsafe{IsUserAnAdmin()}!=0 || unsafe{GetNamedPipeServerProcessId(io::stdin().as_raw_handle(), &mut pid)}==0 || pid==0{return None}
    let mut path=vec![0u16;32768];
    let mut n=path.len() as u32;
    let p=unsafe{OpenProcess(0x1000,0,pid)};
    if p.is_null(){return None}
    let found=unsafe{QueryFullProcessImageNameW(p,0,path.as_mut_ptr(),&mut n)};
    unsafe{CloseHandle(p)};
    if found==0{return None}
    let parent=PathBuf::from(String::from_utf16(&path[..n as usize]).ok()?);
    let app=std::env::current_exe().ok()?;
    let slot=app.parent()?;
    let versions=slot.parent()?;
    let root=versions.parent()?;
    let tag=concat!("v",env!("CARGO_PKG_VERSION"));
    let folder=slot.file_name()?.to_str()?;
    if versions.file_name()? !="versions" || app.file_name()? !="pressense-desktop.exe"
        || !hex(folder.strip_prefix(tag)?.strip_prefix('-')?,64)
        || parent.canonicalize().ok()?!=root.join("pressense-launcher.exe").canonicalize().ok()?
        || image_hash(&parent)?!=image_hash(&slot.join("pressense-launcher.exe"))? {return None}
    let start=receive()?;
    let fields:Vec<_>=start.split_ascii_whitespace().collect();
    if fields.len()!=4 || fields[0]!="START" || !hex(fields[1],48) || fields[2]!=tag || fields[3]!=pid.to_string(){return None}
    let token=fields[1].to_owned();
    message(&format!("STARTED {token}"))?;
    if receive()?!=format!("OPEN {token}"){return None}
    *START.lock().ok()?=Some(token);
    Some(root.join("profile"))
}

#[derive(serde::Deserialize)]
#[serde(rename_all="PascalCase",deny_unknown_fields)]
struct Reply {
    result:String,
    #[serde(rename="ID")] id:String,
    tag:String,release:u64,index:u64,managed:u64,digest:String,commit:String,
}
const VERIFICATION_FAILED: &str = "Could not verify this update. Check again.";
const CURRENT: &str = "This installation is up to date.";
const STAGED: &str = "Finish pending changes, then check again.";

// Only the committed Beta preference can start the private verification
// transaction. Other tracks use the existing informational discovery UI.
fn managed(track: Channel, installed: &str) -> bool {
    track == Channel::Beta && managed_beta(installed).is_some()
}

pub(crate) struct Session{
    token:String, ready:bool, busy:Option<mpsc::Receiver<Option<Reply>>>, offer:Option<Reply>,
    requested:Option<(String,Instant)>, epoch:u64, pending_epoch:u64, status:String,
}
impl Session{
    pub(crate) fn take()->Option<Self>{
        Some(Self{token:START.lock().ok()?.take()?,ready:false,busy:None,offer:None,
            requested:None,epoch:0,pending_epoch:0,status:String::new()})
    }
    // A login request is accepted exactly once, only after the launcher's
    // Ready acknowledgement for this measured slot and this private pipe.
    fn activate(&mut self, reply: &str) -> Option<bool> {
        if self.ready { return None; }
        let background = reply == format!("BACKGROUND {}", self.token);
        if !background && reply != format!("ACTIVE {}", self.token) { return None; }
        self.ready = true;
        Some(background)
    }
    pub(crate) fn first_frame(&mut self) -> bool {
        if self.ready { return false; }
        message(&format!("READY {}", self.token)).and_then(|_| receive())
            .and_then(|line| self.activate(&line)).unwrap_or_else(|| std::process::exit(41))
    }
    pub(crate) fn committed(&self) -> bool { self.ready }

    pub(crate) fn diagnostic_stage(&self) -> &'static str {
        if !self.ready { "awaiting_active" }
        else if self.busy.is_some() && self.requested.is_some() { "staging" }
        else if self.busy.is_some() { "verifying" }
        else if self.offer.is_some() { "offer" }
        else {
            match self.status.as_str() {
                VERIFICATION_FAILED => "verification_failed",
                CURRENT => "current",
                STAGED => "staged",
                _ => "active",
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn ready_fixture(ready: bool) -> Self {
        Self { token:String::new(),ready,busy:None,offer:None,
            requested:None,epoch:0,pending_epoch:0,status:String::new() }
    }
    fn action(&mut self,ctx:&egui::Context,command:String){
        if self.busy.is_some(){return}
        self.pending_epoch=self.epoch;
        let (tx,rx)=mpsc::sync_channel(1);
        self.busy=Some(rx);
        let wake=ctx.clone();
        std::thread::spawn(move || {
            let reply=message(&command).and_then(|_|receive()).and_then(|s|serde_json::from_str::<Reply>(&s).ok());
            let _=tx.send(reply);
            wake.request_repaint();
        });
    }
    pub(crate) fn cancel(&mut self){
        self.offer=None; self.requested=None; self.epoch=self.epoch.wrapping_add(1);
    }
    pub(crate) fn render(&mut self,info:&mut Information,ui:&mut egui::Ui,ctx:&egui::Context){
        self.render_version(info, ui, ctx, env!("CARGO_PKG_VERSION"))
    }
    fn render_version(&mut self,info:&mut Information,ui:&mut egui::Ui,ctx:&egui::Context,installed:&str){
        let eligible = managed(info.committed_track(), installed);
        let edit=info.render_for_owner(ui,ctx,eligible,self.busy.is_some());
        match edit{
            Some(InfoEdit::Preferences(_))=>{self.cancel();self.status.clear();}
            Some(InfoEdit::Check) if eligible && self.ready=>{
                self.cancel();
                self.status="Verifying the GitHub release and package...".into();
                self.action(ctx,format!("CHECK {} beta",self.token));
            }
            _=>{}
        }
        if !eligible {return}
        if !self.status.is_empty(){ui.label(&self.status);}
        let Some(ref o)=self.offer else{return};
        ui.strong(format!("Verified update {}",o.tag));
        ui.label(format!("GitHub release {} / Index {} / Package {}",o.release,o.index,o.managed));
        ui.weak(format!("SHA-256 {}",o.digest));
        let focused=ctx.input(|i|i.focused&&!i.viewport().close_requested());
        if ui.add_enabled(focused && self.busy.is_none() && !info.writing_preferences(),
            egui::Button::new("Install and restart")).clicked(){
            let id=o.id.clone();
            let tag=o.tag.clone();
            self.offer=None;
            self.requested=Some((id.clone(),Instant::now()));
            self.status="Checking the staged files before restarting...".into();
            self.action(ctx,format!("INSTALL {} {id} {tag}",self.token));
        }
    }
    pub(crate) fn poll(&mut self,visible:bool)->Option<String>{
        self.poll_version(visible, env!("CARGO_PKG_VERSION"))
    }
    fn poll_version(&mut self,visible:bool,installed:&str)->Option<String>{
        if !visible && (self.offer.is_some()||self.requested.is_some()){self.cancel();self.status.clear();}
        let received=match self.busy.as_ref()?.try_recv(){
            Ok(r)=>r,Err(mpsc::TryRecvError::Empty)=>return None,Err(_)=>None
        };
        self.busy=None;
        if !visible||self.epoch!=self.pending_epoch {self.status.clear();return None}
        self.status=VERIFICATION_FAILED.into();
        let reply=received?;
        match reply.result.as_str(){
            "Offer" if managed_upgrade(installed, &reply.tag, Channel::Beta)
                && reply.release>0 && reply.index>0 && reply.managed>0 && reply.index!=reply.managed &&
                hex(&reply.digest,64) && hex(&reply.commit,40) && hex(&reply.id,48)=>{
                    self.status.clear();self.offer=Some(reply);
                }
            "Current"=>self.status=CURRENT.into(),
            "Staged"=>{
                let (id,when)=self.requested.take()?;
                if reply.id==id && when.elapsed()<Duration::from_secs(30){
                    self.status=STAGED.into();
                    return Some(id);
                }
            }
            _=>{}
        }
        None
    }
    pub(crate) fn accepted_quit(&self,id:&str){
        let _=message(&format!("QUIT {} {id}",self.token));
    }
}

#[test]
fn managed_settings_offers_install_only_for_a_newer_verified_beta() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let paths = crate::native::Paths::new(root.join("unused"), root, true);
    let saved = crate::update_information_prefs::load(&paths).unwrap();
    crate::update_information_prefs::save(&paths, &saved, crate::app_update_policy::Settings {
        channel: Channel::Beta, check_on_launch: false,
    }, || true).unwrap();
    let mut info = Information::new(&paths, true);
    let ctx = egui::Context::default();
    let installed = "1.2.3-beta.9";
    assert!(managed(info.committed_track(), installed));
    for (tag, eligible) in [("v1.2.3-beta.10", true), ("v2.0.0-alpha.20", false),
                            ("v1.2.3-beta.9", false), ("v1.2.3-beta.10+meta", false)] {
        let mut session = Session::ready_fixture(true);
        // The native verifier owns both signatures. This is its private
        // response shape after index and release binding.
        let (tx, rx) = mpsc::sync_channel(1);
        session.busy = Some(rx);
        tx.send(Some(Reply { result: "Offer".into(), id: "a".repeat(48), tag: tag.into(),
            release: 101, index: 102, managed: 103, digest: "b".repeat(64), commit: "c".repeat(40) })).unwrap();
        assert!(session.poll_version(true, installed).is_none());
        let frame = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| session.render_version(&mut info, ui, ctx, installed));
        });
        let shows = |label: &str| frame.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == label)
        });
        assert!(shows("Check now"));
        assert_eq!(shows("Install and restart"), eligible, "{tag}");
        assert_eq!(shows(&format!("Verified update {tag}")), eligible);
        if !eligible { assert!(shows(VERIFICATION_FAILED)); }
    }
}

#[test]
fn signed_hotfix_login_requires_one_current_ready_ack() {
    for (command, background) in [("BACKGROUND", true), ("ACTIVE", false)] {
        let mut session = Session::ready_fixture(false);
        session.token = "a".repeat(48);
        assert_eq!(session.activate("BACKGROUND other"), None);
        assert_eq!(session.activate(&format!("OPEN {}", session.token)), None);
        assert!(!session.committed());
        assert_eq!(session.activate(&format!("{command} {}", session.token)), Some(background));
        assert!(session.committed());
        assert_eq!(session.activate(&format!("BACKGROUND {}", session.token)), None);
    }
}

#[test]
fn diagnostics_managed_stages_read_existing_state_without_contacting_owner() {
    let mut session = Session::ready_fixture(false);
    assert_eq!(session.diagnostic_stage(), "awaiting_active");
    session.ready = true;
    session.token = "sensitive".into();
    assert_eq!(session.diagnostic_stage(), "active");
    let (tx, rx) = mpsc::channel();
    session.busy = Some(rx);
    assert_eq!(session.diagnostic_stage(), "verifying");
    session.requested = Some(("sensitive".into(), Instant::now()));
    assert_eq!(session.diagnostic_stage(), "staging");
    tx.send(None).unwrap();
    assert_eq!(session.poll(true), None);
    assert_eq!(session.diagnostic_stage(), "verification_failed");
    for (status, expected) in [(STAGED, "staged"), (CURRENT, "current"), ("sensitive", "active")] {
        session.status = status.into();
        assert_eq!(session.diagnostic_stage(), expected);
    }
}
