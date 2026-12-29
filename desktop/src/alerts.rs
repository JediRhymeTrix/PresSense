use eframe::egui;
use serde::{Deserialize,Serialize};
use std::{sync::{Arc,Mutex,mpsc,atomic::Ordering},time::{Instant,Duration},thread};

const LABELS:[&str;9]=["Presence detected","You may have stepped away","You’re away","Signal lost","Screen lock","Screen off","Camera check","Screensaver","Custom shade"];

#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(default,deny_unknown_fields)]
pub struct Rule { toast:bool, screen:bool, native:bool, lead:u16 }
impl Default for Rule {
 fn default()->Self {Self{toast:false,screen:false,native:false,lead:5}}
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
pub struct Settings([Rule;9]);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleContext {
    pub os_idle: bool,
    pub camera: bool,
    pub lock: bool,
}
const DISPLAY: &[usize] = &[5, 7, 8];
const PRESENCE: &[usize] = &[0, 1, 2, 3];

impl Settings {
    #[cfg(windows)]
    pub(crate) fn rules(&self) -> serde_json::Value {
        serde_json::Value::Array(Self::supported_rows().map(|i|
            serde_json::json!({"event": LABELS[i], "rule": self.0[i]})).collect())
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn valid_for_view(self) -> bool {
        self.0.iter().all(|rule| (1..=3600).contains(&rule.lead))
    }
    pub fn is_default(&self) -> bool { *self == Self::default() }
    fn groups() -> [(&'static str, &'static [usize]); 4] {
        let display = if cfg!(windows) { DISPLAY } else { &DISPLAY[..1] };
        [
            ("Display changes", display),
            ("Presence changes", PRESENCE),
            ("Camera checks", &[6][..]),
            ("Screen lock", if cfg!(target_os = "linux") { &[][..] } else { &[4][..] }),
        ]
    }

    fn supported_rows() -> impl Iterator<Item = usize> {
        Self::groups().into_iter().flat_map(|(_, rows)| rows.iter().copied())
    }

    pub fn enabled(&self) -> bool {
        Self::supported_rows().any(|i| self.selected(i))
    }

    fn channel(&mut self, ui: &mut egui::Ui, rows: &[usize], label: &str,
               field: fn(&mut Rule) -> &mut bool) {
        let mut count = 0;
        for &i in rows {
            count += usize::from(*field(&mut self.0[i]));
        }
        let all = count == rows.len();
        let caption = if count != 0 && !all { format!("{label} · some") } else { label.to_owned() };
        if ui.selectable_label(all, caption).clicked() {
            for &i in rows { *field(&mut self.0[i]) = !all; }
        }
    }

    fn channels(&mut self, ui: &mut egui::Ui, rows: &[usize]) {
        ui.horizontal_wrapped(|ui| {
            self.channel(ui, rows, "In app", |r| &mut r.toast);
            self.channel(ui, rows, "On screen", |r| &mut r.screen);
            self.channel(ui, rows, "System alert", |r| &mut r.native);
        });
    }

    fn timing(&mut self, ui: &mut egui::Ui, rows: &[usize]) {
        let mut lead = self.0[rows[0]].lead;
        if rows.iter().any(|&i| self.0[i].lead != lead) {
            let key = ui.id().with("shared lead");
            let menu = ui.menu_button("Mixed times", |ui| {
                ui.label("Choose one warning time");
                lead = ui.data(|data| data.get_temp(key)).unwrap_or(lead);
                ui.add(egui::DragValue::new(&mut lead).range(1..=3600).suffix(" s"));
                ui.data_mut(|data| data.insert_temp(key, lead));
                if ui.button("Use for all timed alerts").clicked() {
                    self.set_lead(rows, lead);
                    ui.close_menu();
                }
            });
            if menu.inner.is_none() {
                ui.data_mut(|data| data.remove::<u16>(key));
            }
        } else if ui.add(egui::DragValue::new(&mut lead).range(1..=3600)
            .suffix(" s before")).changed() {
            self.set_lead(rows, lead);
        }
    }

    fn selected(&self, i: usize) -> bool {
        let r = self.0[i];
        r.toast || r.screen || r.native
    }

    fn toggle(&mut self, rows: &[usize], active: &[usize]) {
        if rows.iter().all(|&i| self.selected(i)) {
            for &i in rows { self.0[i] = Rule { lead: self.0[i].lead, ..Default::default() }; }
            return;
        }
        // Inherit common choices only. Never copy a private exception into another category.
        let toast = !active.is_empty() && active.iter().all(|&i| self.0[i].toast);
        let native = !active.is_empty() && active.iter().all(|&i| self.0[i].native);
        let screen = (!toast && !native) || active.iter().all(|&i| self.0[i].screen);
        for &i in rows {
            if self.selected(i) { continue; }
            self.0[i] = Rule { toast, screen, native, lead: self.0[i].lead };
        }
    }

    fn enabled_timers(&self) -> Vec<usize> {
        Self::supported_rows().filter(|&i| i >= 4 && self.selected(i)).collect()
    }

    #[cfg(windows)]
    pub(crate) fn with_lead(mut self, lead:u16) -> Option<(Self,usize)> {
        let rows = self.enabled_timers();
        if rows.is_empty() {return None}
        self.set_lead(&rows,lead);
        Some((self,rows.len()))
    }

    fn set_lead(&mut self, rows: &[usize], lead: u16) {
        for &i in rows { self.0[i].lead = lead.clamp(1, 3600); }
    }

    pub fn settings(&mut self, ui: &mut egui::Ui, context: RuleContext) {
        ui.strong("Notifications");
        let groups = Self::groups();
        let active_rows = |s: &Self| Self::supported_rows()
            .filter(|&i| s.selected(i)).collect::<Vec<_>>();
        let active = active_rows(self);
        ui.group(|ui| {
            ui.strong("Notify me about");
            ui.horizontal_wrapped(|ui| {
                for (name, rows) in groups {
                    if rows.is_empty() { continue; }
                    let count = rows.iter().filter(|&&i| self.selected(i)).count();
                    let label = if count > 0 && count < rows.len() {
                        format!("{name} · some")
                    } else { name.to_owned() };
                    if ui.selectable_label(count == rows.len(), label).clicked() {
                        self.toggle(rows, &active);
                    }
                }
            });
            let active = active_rows(self);
            if active.is_empty() {
                ui.weak("Off. Choose a topic to start with on-screen alerts.");
            } else {
                ui.strong("Show as");
                self.channels(ui, &active);
                let active = active_rows(self);
                let timed = self.enabled_timers();
                if !timed.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong("Warn me");
                        self.timing(ui, &timed);
                    });
                }
                if active.iter().any(|&i| i < 4) { ui.weak("Presence alerts appear right away."); }
                if active.contains(&6) && !context.camera { ui.weak("Camera checks are off."); }
                if active.contains(&4) && !context.lock { ui.weak("Auto-lock is off."); }
                if context.os_idle && DISPLAY.iter().any(|i| active.contains(i)) {
                    ui.weak("Your system controls the display timer. PresSense can’t warn you in advance.");
                }
                if active.iter().any(|&i| self.0[i].native) {
                    ui.weak("System alerts may stay visible after plans change.");
                }

            }
        });
        ui.collapsing("Advanced", |ui| {
            ui.label("Choose how each alert appears. Select “some” above to include the rest.");
            for (_, rows) in groups {
                for &i in rows {
                    ui.push_id(i, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(LABELS[i]);
                            if i >= 4 { self.timing(ui, &[i]); }
                        });
                        self.channels(ui, &[i]);
                    });
                }
            }
            ui.label("In app appears inside PresSense. On screen shows a live countdown. System alert sends one banner.");
            ui.label("“Your display may change” counts down to a camera check. The result determines whether the display changes.");
            if cfg!(target_os="linux") { ui.label("KDE needs notify-send. Wayland controls window placement and stacking."); }
            if cfg!(target_os="macos") { ui.label("Allow scripting notifications in System Settings."); }
            if cfg!(windows) { ui.label("Windows can suppress OS banners. Check notifications in Windows settings."); }
        });
    }
}

#[derive(Clone,Copy)]
pub struct Sample { at:Instant, stamp:u64,state:usize,due:[u64;5] }
impl Sample {
 pub fn enqueue(self, queue: &mut std::collections::VecDeque<Self>) {
     if self.state == 0 || queue.len() >= 32 { queue.clear(); }
     if queue.back().is_some_and(|prev| prev.state == self.state && prev.due == self.due) {
         queue.pop_back();
     }
     queue.push_back(self);
 }
 pub fn parse(bytes:&[u8],at:Instant)->Option<Self>{
 if !bytes.starts_with(b"PSN1 "){return None}
 let mut it=std::str::from_utf8(bytes).ok()?.split_ascii_whitespace().skip(1);
 let stamp=it.next()?.parse::<u64>().ok()?;
 let state=it.next()?.parse::<usize>().ok()?;
 if state>4{return None}
 let mut due=[0;5];
 for v in &mut due{*v=it.next()?.parse::<u64>().ok()?;if v.saturating_sub(stamp)>3_600_000||((state==0||state==4)&&*v!=0){return None}}
 it.next().is_none().then_some(Self{at,stamp,state,due})
 }
}
#[derive(Default)]
struct Engine {state:usize, sent:[u64;5], delivered:[u8;5], brief:[Option<(Instant,String)>;9]}
#[derive(Default,Clone,PartialEq)]
struct View { toast:Vec<String>, toast_until: Option<Instant>, preview_drawn: bool, screen:Vec<String>,error:bool, waiting_for_helper:bool }

fn helper_unconfirmed(pending: usize, elapsed: Duration) -> bool {
    pending != 0 && elapsed >= Duration::from_secs(2)
}

#[cfg(any(windows, test))]
#[derive(Default)]
struct DeliveryErrors { screen: bool, system: bool }
#[cfg(any(windows, test))]
impl DeliveryErrors {
    fn record(&mut self, (screen, system): (Option<bool>, Option<bool>)) -> bool {
        if let Some(ok) = screen { self.screen = !ok; }
        if let Some(ok) = system { self.system = !ok; }
        self.screen || self.system
    }
}
impl Engine {
 fn step(&mut self,settings:Settings,s:Sample,now:Instant,stale:Duration)->(View,Vec<String>){
 let mut view=View::default();
 let mut native=vec![];
 let age=now.saturating_duration_since(s.at);
 let state=if s.state!=0&&age>=stale{4}else{s.state};
 let changed=state!=self.state;
 if state==0{*self=Self::default();return(view,native)}
 let shared = if s.due[2] != 0 {
     DISPLAY.iter().copied().find(|&i| s.due[i - 4] == s.due[2])
 } else { None };
 let previous=self.state;
 self.state=state;
 let mut rules = settings.0;
 if let Some(display) = shared {
     // Same check on the same channel: use the earlier of the two alerts once.
     let later = if rules[display].lead >= rules[6].lead {6} else {display};
     let earlier = if later == 6 {display} else {6};
     rules[later].toast &= !rules[earlier].toast;
     rules[later].screen &= !rules[earlier].screen;
     rules[later].native &= !rules[earlier].native;
 }
 for (i,rule) in rules.iter().enumerate(){
 let mut text=LABELS[i].to_string();
 let mut camera_text = None;
 let mut active=false;
 let mut send_banner=false;
 let mut toast_cutoff = None;
 let fire=if i<4 {
 if i+1 != state {
     // Transitions drained in the same batch never got a frame of their own.
     // Report them as history, without keeping an obsolete live verdict.
     match &mut self.brief[i] {
         Some((until, label)) if state != 4 && *until == now + Duration::from_secs(4) => {
             *label = format!("Recent · {}", LABELS[i]);
             text.clone_from(label);
         }
         Some((_, label)) if state != 4 && label.starts_with("Recent · ") => text.clone_from(label),
         _ => self.brief[i] = None,
     }
 }
 changed && i+1==state && (state!=4||matches!(previous,1..=3))
 }else{
 let k=i-4;
 let due=if state==4{0}else{s.due[k]};
 if self.sent[k]!=due {
     self.brief[i]=None;
     self.sent[k]=due;
     self.delivered[k]=0;
 }
 let left=Duration::from_millis(due.saturating_sub(s.stamp)).saturating_sub(age);
 if left.is_zero(){self.brief[i]=None;continue}
 toast_cutoff = Some(now + left);
 active=left<=Duration::from_secs(rule.lead.clamp(1,3600) as u64);
 let seconds = left.as_millis().div_ceil(1000);
 let time = if seconds == 1 { "1 second".to_owned() } else { format!("{seconds} seconds") };
 text = if shared == Some(i) {
     camera_text = Some(format!("Camera check in {time}"));
     format!("{time} · Your display may change")
 } else {
     let action = match i {
         4 => "Your screen will lock",
         5 => "Your screen will turn off",
         6 => "Camera check",
         7 => "Your screensaver will start",
         8 => "Your screen will dim",
         _ => unreachable!(),
     };
     format!("{action} in {time}")
 };
 // A display check can move between the Camera and Display rows while
 // the deadline stays fixed. Keep one delivery record per channel.
 let id = if shared == Some(i) { 2 } else { k };
 if self.sent[id] != due {
     self.sent[id] = due;
     self.delivered[id] = 0;
     self.brief[id + 4] = None;
 }
 let flags = u8::from(rule.toast) | (u8::from(rule.native) << 1);
 let new = if active { flags & !self.delivered[id] } else { 0 };
 self.delivered[id] |= new;
 send_banner = new & 2 != 0;
 new & 1 != 0
 };
 let message = |camera_enabled| {
     if camera_enabled { camera_text.as_ref().unwrap_or(&text) } else { &text }
 };
 if fire{
 self.brief[i]=Some((now+Duration::from_secs(4),text.clone()));
 }
 if send_banner || (i < 4 && fire) {
 let banner = message(settings.0[6].native);
 if rule.native && !native.contains(banner) {native.push(banner.clone());}
 }
 let brief=self.brief[i].as_ref().is_some_and(|(until,_)|now<*until);
 let toast = message(settings.0[6].toast);
 let screen = message(settings.0[6].screen);
 if rule.toast && brief && !view.toast.contains(toast) {
     let Some((until, _)) = self.brief[i].as_ref() else { continue; };
     let until = toast_cutoff.map_or(*until, |cutoff| cutoff.min(*until));
     view.toast_until = Some(view.toast_until.map_or(until, |prior| prior.min(until)));
     view.toast.push(toast.clone());
 }
 if rule.screen && (active || (i < 4 && brief)) && !view.screen.contains(screen) { view.screen.push(screen.clone()); }
 }
 (view,native)
 }
}

fn recent_banners(changes: Vec<String>) -> impl Iterator<Item = String> {
    changes.into_iter().map(|message| format!("Recent · {message}"))
}

#[derive(Clone, Copy)]
struct Preview {
    end: Instant,
    channels: Rule,
    sent: bool,
}

impl Preview {
    fn new(settings: Settings, now: Instant) -> Self {
        Self::until(settings, now + Duration::from_secs(5))
    }

    fn until(settings: Settings, end: Instant) -> Self {
        let mut channels = Rule::default();
        for i in Settings::supported_rows() {
            let rule = settings.0[i];
            channels.toast |= rule.toast;
            channels.screen |= rule.screen;
            channels.native |= rule.native;
        }
        if !settings.enabled() { channels.screen = true; }
        Self { end, channels, sent: false }
    }

    fn render(&mut self, now: Instant, view: &mut View, messages: &mut Vec<String>) -> bool {
        if now >= self.end || !view.screen.is_empty() || !view.toast.is_empty() || !messages.is_empty() {
            return false;
        }
        let seconds = self.end.duration_since(now).as_millis().div_ceil(1000);
        let unit = if seconds == 1 { "second" } else { "seconds" };
        let text = format!("Preview · {seconds} {unit} remaining");
        if self.channels.screen { view.screen.push(text.clone()); }
        if self.channels.toast { view.toast.push(text.clone()); view.toast_until = Some(self.end); }
        if !self.sent && self.channels.native { messages.push("Preview · This is a test notification".into()); }
        self.sent = true;
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Banner {
    pub bg: egui::Color32,
    pub text: egui::Color32,
    pub accent: egui::Color32,
}
impl Default for Banner {
    fn default() -> Self {
        Self { bg: egui::Color32::from_gray(28), text: egui::Color32::WHITE, accent: egui::Color32::from_gray(230) }
    }
}
impl Banner {
    pub fn current(ctx: &egui::Context) -> Self {
        ctx.data(|d| d.get_temp(egui::Id::new("banner-theme"))).unwrap_or_default()
    }
    #[cfg(windows)]
    pub fn set_system_palette(ctx: &egui::Context, colors: Option<(Banner, Banner)>) {
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("banner-system-palette"), colors));
    }
    #[cfg(windows)]
    fn system_palette(ctx: &egui::Context) -> Option<(Banner, Banner)> {
        ctx.data(|d| d.get_temp(egui::Id::new("banner-system-palette"))).flatten()
    }
    fn draw(self, ui: &mut egui::Ui, messages: &[String]) {
        ui.vertical_centered(|ui| {
            for message in messages {
                let (body, timer) = parts(message);
                ui.label(egui::RichText::new(body).size(21.).strong().color(self.text));
                if let Some(time) = timer {
                    ui.label(egui::RichText::new(time).size(36.).strong().color(self.accent));
                }
            }
        });
    }
}

#[cfg(windows)]
#[derive(Default)]
struct SystemBanner {
    colors: Option<(Banner, Banner)>,
    selected: Option<Banner>,
}
#[cfg(windows)]
impl SystemBanner {
    fn for_dispatch(
        &mut self,
        fixed: Banner,
        palette: Option<(Banner, Banner)>,
        content_changed: bool,
        theme: impl FnOnce() -> egui::Theme,
    ) -> Banner {
        if self.colors != palette || content_changed {
            self.colors = palette;
            self.selected = palette.map(|(light, dark)| match theme() {
                egui::Theme::Light => light,
                egui::Theme::Dark => dark,
            });
        }
        self.selected.unwrap_or(fixed)
    }
}

#[cfg(all(windows, test))]
#[test]
fn system_banner_queries_theme_for_dispatch_changes_only() {
    let fixed = Banner::default();
    let colors = Some((Banner { bg: egui::Color32::WHITE, ..fixed }, fixed));
    let mut policy = SystemBanner::default();
    assert!(policy.for_dispatch(fixed, colors, true, || egui::Theme::Light).bg == egui::Color32::WHITE);
    assert!(policy.for_dispatch(fixed, colors, false, || panic!("no change")).bg == egui::Color32::WHITE);
    assert!(policy.for_dispatch(fixed, colors, true, || egui::Theme::Dark) == fixed);
    assert!(policy.for_dispatch(fixed, None, true, || panic!("fixed style")) == fixed);
}

fn parts(message: &str) -> (&str, Option<&str>) {
    if let Some(time) = message.strip_prefix("Preview · ").and_then(|s| s.strip_suffix(" remaining")) {
        return ("Preview", Some(time));
    }
    if let Some((time, body)) = message.split_once(" · ").filter(|(s,_)| s.starts_with(|c: char| c.is_ascii_digit())) {
        return (body, Some(time));
    }
    if let Some((body, time)) = message.rsplit_once(" in ").filter(|(_,s)| s.ends_with("second") || s.ends_with("seconds")) {
        return (body, Some(time));
    }
    (message, None)
}

pub(crate) type PreviewGuard = Arc<dyn Fn() -> bool + Send + Sync>;

struct Controls {
    style: Banner,
    settings: Settings,
    preview: Option<Preview>,
    preview_guard: Option<PreviewGuard>,
}

pub struct Worker { controls:Arc<Mutex<Controls>>, view:Arc<Mutex<View>>, stopping:Arc<std::sync::atomic::AtomicBool>, stop:mpsc::Sender<()>, join:Option<thread::JoinHandle<()>> }
impl Worker {
 pub fn start(settings:Settings,live:&crate::native::Live,ctx:egui::Context)->Result<Self,String>{
 Self::spawn(settings, Some(live), ctx)
 }
 pub fn preview_only(ctx:egui::Context)->Result<Self,String>{
     Self::spawn(Settings::default(), None, ctx)
 }
 pub fn configure(&self, settings:Settings) {
     if let Ok(mut controls) = self.controls.lock() { controls.settings = settings; }
 }
 pub fn previewing(&self) -> bool {
     self.controls.lock().is_ok_and(|c| c.preview.is_some())
 }
 pub fn preview(&self, settings: Option<Settings>) {
     if let Ok(mut controls) = self.controls.lock() {
         controls.preview = settings.map(|s| Preview::new(s, Instant::now()));
         controls.preview_guard = None;
     }
 }
 #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
 pub(crate) fn scoped_preview_active(&self) -> Option<bool> {
     self.controls.try_lock().ok().map(|control| control.preview.is_some())
 }
 #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
 pub(crate) fn preview_scoped(&self, settings: Settings, deadline: Instant, guard: PreviewGuard) -> bool {
     let Ok(mut controls) = self.controls.try_lock() else { return false; };
     if self.stopping.load(Ordering::Acquire) || controls.preview.is_some() || !guard() || Instant::now() >= deadline { return false; }
     controls.preview = Some(Preview::until(settings, deadline));
     controls.preview_guard = Some(guard);
     true
 }
 fn spawn(settings:Settings,live:Option<&crate::native::Live>,ctx:egui::Context)->Result<Self,String>{
 #[cfg(all(windows, any(debug_assertions, pressense_transient), not(test)))]
 if crate::native::alerts_retiring() { return Err("The previous alert worker is still stopping.".into()); }
 let controls=Arc::new(Mutex::new(Controls{style:Banner::current(&ctx),settings,preview:None,preview_guard:None}));
 let actions=controls.clone();
 let inbox=live.map(|l|l.inbox.clone()).unwrap_or_default();
 let done=live.map(|l|l.finished.clone()).unwrap_or_default();
 let stale=live.map(|l|l.stale).unwrap_or(Duration::from_secs(1));
 let view=Arc::new(Mutex::new(View::default()));let shared=view.clone();
 let(stop,rx)=mpsc::channel();
 let stopping = Arc::new(std::sync::atomic::AtomicBool::new(false));
 let cancelled = stopping.clone();
 let join=thread::Builder::new().name("presence-alerts".into()).spawn(move||{
 let mut engine=Engine::default();
 let mut output=Output::default();
 let mut last=View::default();
 let started = Instant::now();
 #[cfg(windows)]
 let mut errors = DeliveryErrors::default();
 #[cfg(windows)]
 let mut system_banner = SystemBanner::default();
 #[cfg(not(windows))]
 let mut error=false;
 let mut last_sample=None;
 while !done.load(Ordering::Acquire)&&matches!(rx.recv_timeout(Duration::from_millis(50)),Err(mpsc::RecvTimeoutError::Timeout)){
 let (mut batch, pending) = {
     let Ok(mut data) = inbox.lock() else { break };
     (data.alerts.drain(..).collect::<std::collections::VecDeque<_>>(), data.pending_alert_stops)
 };
 let now = Instant::now();
 let Ok(mut control) = actions.lock() else { break };
 let settings = control.settings;
 let current = batch.pop_back().or(last_sample).unwrap_or(Sample {
     at:now, stamp:0, state:0, due:[0;5],
 });
 last_sample = Some(current);
 let mut messages = Vec::new();
 // Keep intervening transitions, but never send a superseded action warning.
 for mut event in batch {
     for (idx, due) in event.due.iter_mut().enumerate() {
         if engine.sent[idx] != *due { *due = 0; }
     }
     let mut transitions = settings;
     transitions.0[4..].fill(Rule::default());
     let (_, changes) = engine.step(transitions, event, now, stale);
     messages.extend(recent_banners(changes));
 }
 let (mut next, latest) = engine.step(settings,current,now,stale);
 messages.extend(latest);
 let mut expired = false;
 let preview_guard = control.preview_guard.clone();
 let mut preview_drawn = false;
 if let Some(preview) = &mut control.preview {
     preview_drawn = preview_guard.as_ref().is_none_or(|guard| guard())
         && preview.render(now, &mut next, &mut messages);
     if !preview_drawn {
         control.preview = None;
         control.preview_guard = None;
         expired = true;
     }
 }
 next.preview_drawn = preview_drawn;
 let style = control.style;
 drop(control);
 if expired { ctx.request_repaint(); }
 next.waiting_for_helper = helper_unconfirmed(pending, started.elapsed());
 #[cfg(windows)]
 let style = if next.screen.is_empty() {
     style
 } else {
     system_banner.for_dispatch(style, Banner::system_palette(&ctx), next.screen != last.screen,
         crate::app::resident::system_theme)
 };
 if cancelled.load(Ordering::Acquire) { break; }
 #[cfg(windows)]
 let delivered = output.update(&next.screen,&messages,style,&|| {
     !cancelled.load(Ordering::Acquire) && (!preview_drawn || preview_guard.as_ref().is_none_or(|guard| guard()))
 });
 #[cfg(not(windows))]
 let delivered = output.update(&next.screen,&messages,style);
 #[cfg(windows)]
 { next.error = errors.record(delivered); }
 #[cfg(not(windows))]
 { error |= !delivered; next.error = error; }
 if last!=next{
 last=next.clone();
 if let Ok(mut v)=shared.lock(){*v=next;}
 ctx.request_repaint();
 }
 }
 }).map_err(|e|e.to_string())?;
 Ok(Self{controls,view,stopping,stop,join:Some(join)})
 }
 pub fn request_stop(&self) {
     self.stopping.store(true, Ordering::Release);
     let _ = self.stop.send(());
 }
 #[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
 pub(crate) fn style_fixture() -> Self {
     let (stop, _) = mpsc::channel();
     Self {
         controls: Arc::new(Mutex::new(Controls { style: Banner::default(), settings: Settings::default(),
             preview: None, preview_guard: None })),
         view: Arc::default(), stopping: Arc::default(), stop, join: None,
     }
 }
 #[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
 pub(crate) fn has_style(&self, style: Banner) -> bool {
     self.controls.lock().is_ok_and(|control| control.style == style)
 }

 pub fn failed(&self) -> bool { self.view.lock().is_ok_and(|view| view.error) }
 pub fn status(&self,ui:&mut egui::Ui){
 if self.view.lock().is_ok_and(|v|v.waiting_for_helper){
     ui.colored_label(ui.visuals().warn_fg_color,"Live notifications are paused. The helper did not confirm the change. Use the matching helper from this package when you next start monitoring.");
 }
 if self.view.lock().is_ok_and(|v|v.error){ui.colored_label(ui.visuals().warn_fg_color,"A notification could not be delivered. Check OS permissions and notification support.");}
 }
 pub fn sync_style(&self, ctx: &egui::Context) -> Banner {
 let style = Banner::current(ctx);
 if let Ok(mut c) = self.controls.lock() { c.style = style; }
 style
 }
 #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
 pub(super) fn scoped_toasts(&self, ctx: &egui::Context) -> Option<ScopedToasts> {
     let view = self.view.try_lock().ok()?;
     if view.preview_drawn && !self.controls.try_lock().ok()?.preview_guard.as_ref().is_some_and(|guard| guard()) {
         return None;
     }
     let expires = crate::view_process::monotonic_micros(view.toast_until?)?;
     let now = crate::view_process::ticks();
     if view.toast.is_empty() || now == 0 || expires <= now { return None; }
     let banner = Banner::current(ctx);
     Some(ScopedToasts {
         expires,
         color: [banner.bg.to_array(), banner.text.to_array(), banner.accent.to_array()],
         messages: view.toast.iter().take(4).map(|text| text.chars().take(96).collect()).collect(),
     })
 }
 pub fn render(&self,ctx:&egui::Context,visible:bool){
 let style = self.sync_style(ctx);
 let Ok(view)=self.view.lock().map(|v|v.clone())else{return};
 if visible { render_toasts(ctx, style, &view.toast); }
 #[cfg(not(windows))]
 if !view.screen.is_empty(){
 let builder=egui::ViewportBuilder::default().with_title("PresSense").with_active(false).with_decorations(false).with_always_on_top().with_mouse_passthrough(true).with_inner_size([440.,32.+108.*view.screen.len() as f32]);
 ctx.show_viewport_deferred(egui::ViewportId::from_hash_of("presence-countdown"),builder,move|ctx,_|{
 egui::CentralPanel::default().frame(egui::Frame::new().fill(style.bg).inner_margin(14)).show(ctx,|ui|style.draw(ui,&view.screen));
 });
 }
 }
}
fn render_toasts(ctx: &egui::Context, style: Banner, messages: &[String]) {
    if messages.is_empty() { return; }
    egui::Area::new("presence-toast".into()).order(egui::Order::Foreground)
        .anchor(egui::Align2::RIGHT_BOTTOM, [-16., -40.]).interactable(false).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width()-56.).clamp(140.,420.));
            egui::Frame::popup(ui.style()).fill(style.bg).inner_margin(16).show(ui, |ui| style.draw(ui, messages));
        });
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScopedToasts {
    expires: u64,
    color: [[u8; 4]; 3],
    messages: Vec<String>,
}

#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[test]
fn projected_toasts_expire_without_waiting_for_the_owner_and_are_bounded() {
    let mut sample = ScopedToasts { expires: 2_000_000, color: [[0; 4]; 3], messages: vec!["Present".into()] };
    assert_eq!(sample.remaining_at(1_000_000), Some(Duration::from_secs(1)));
    assert_eq!(sample.remaining_at(2_000_000), None);
    assert_eq!(sample.remaining_at(2_000_001), None);
    assert_eq!(sample.remaining_at(0), None);
    sample.expires = 6_000_000;
    assert_eq!(sample.remaining_at(1_000_000), Some(Duration::from_secs(5)));
    sample.messages.resize(5, "example".into());
    assert_eq!(sample.remaining_at(1_000_000), None);
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl ScopedToasts {
    fn remaining_at(&self, now: u64) -> Option<Duration> {
        let remaining = self.expires.checked_sub(now)?;
        if now == 0 || remaining == 0 || remaining > 5_100_000 || self.messages.is_empty() || self.messages.len() > 4
            || self.messages.iter().any(|text| text.len() > 96 * 4) { return None; }
        Some(Duration::from_micros(remaining))
    }

    pub fn render(&self, ctx: &egui::Context) {
        let Some(remaining) = self.remaining_at(crate::view_process::ticks()) else { return; };
        let unpack = |[r, g, b, a]: [u8; 4]| egui::Color32::from_rgba_premultiplied(r, g, b, a);
        render_toasts(ctx, Banner { bg: unpack(self.color[0]), text: unpack(self.color[1]), accent: unpack(self.color[2]) }, &self.messages);
        ctx.request_repaint_after(remaining);
    }
}

impl Drop for Worker{fn drop(&mut self){self.request_stop();if let Some(join)=self.join.take(){let _=join.join();}}}

#[cfg(not(windows))]
#[derive(Default)]
struct Output{ pending:Vec<(std::process::Child,Instant)> }
#[cfg(not(windows))]
impl Output{
 fn update(&mut self,_:&[String],messages:&[String],_:Banner)->bool{
 let mut ok=true;
 self.pending.retain_mut(|(child,start)|match child.try_wait(){
 Ok(Some(status))=>{ok&=status.success();false}
 Ok(None) if start.elapsed()<Duration::from_secs(3)=>true,
 _=>{let _=child.kill();let _=child.wait();ok=false;false}
 });
 if messages.is_empty(){return ok}
 let text=messages.join(" · ");
 #[cfg(target_os="macos")]
 let mut cmd=std::process::Command::new("/usr/bin/osascript");
 #[cfg(target_os="macos")]
 cmd.args(["-e",&format!("display notification \"{text}\" with title \"PresSense\"")]);
 #[cfg(not(target_os="macos"))]
 let mut cmd=std::process::Command::new("/usr/bin/notify-send");
 #[cfg(not(target_os="macos"))]
 cmd.args(["-t","4000","PresSense",&text]);
 match cmd.spawn(){Ok(c)=>self.pending.push((c,Instant::now())),Err(_)=>ok=false}
 ok
 }
}
#[cfg(not(windows))]
impl Drop for Output{fn drop(&mut self){for(c,_)in &mut self.pending{let _=c.kill();let _=c.wait();}}}

#[cfg(any(windows,test))]
fn banner_rows(messages: &[String]) -> Vec<(&str,f32,bool)> {
    let mut rows = vec![("PresSense",15.,true)];
    for message in messages {
        let (body,time) = parts(message);
        rows.push((body,22.,false));
        if let Some(time) = time { rows.push((time,40.,true)); }
    }
    rows
}

#[cfg(any(windows,test))]
fn dimensions(rows:&[(&str,f32,bool)],sw:i32,sh:i32,dpi:u32)->(i32,i32,f32) {
    let height = 24. + rows.iter().map(|(_,size,_)|size+10.).sum::<f32>();
    let scale = (dpi.max(96) as f32 / 96.).min((sw-24) as f32/460.).min((sh-20) as f32/(height+24.));
    ((460.*scale).round() as i32,(height*scale).round() as i32,scale)
}

#[cfg(any(windows, test))]
#[derive(Default)]
struct PaintCache {
    retry_at: Option<Instant>,
    shown: Option<(String, Banner, (i32, i32, u32))>,
}
#[cfg(any(windows, test))]
impl PaintCache {
    fn ready(&self, now: Instant) -> bool {
        self.retry_at.is_none_or(|deadline| now >= deadline)
    }
    fn failed(&mut self, now: Instant) {
        self.shown = None;
        self.retry_at = Some(now + Duration::from_millis(250));
    }
    fn ensure_window(&mut self, now: Instant, create: impl FnOnce() -> bool) -> bool {
        if !self.ready(now) { return false; }
        if create() { return true; }
        self.failed(now);
        false
    }
    fn update(&mut self, now: Instant, text: String, style: Banner, size: (i32, i32, u32),
              paint: impl FnOnce() -> bool) -> bool {
        if text.is_empty() {
            *self = Self::default();
            return true;
        }
        if !self.ready(now) { return false; }
        let key = (text, style, size);
        if self.shown.as_ref() == Some(&key) { return true; }
        let ok = paint();
        if ok {
            self.shown = Some(key);
            self.retry_at = None;
        } else {
            self.failed(now);
        }
        ok
    }
}

#[cfg(windows)]
fn send_windows_banner(
    allowed: &impl Fn() -> bool, registered: &mut bool,
    add: impl FnOnce() -> bool, notify: impl FnOnce() -> bool,
) -> Option<bool> {
    if !*registered {
        if !allowed() { return None; }
        *registered = add();
        if !*registered { return Some(false); }
    }
    if !allowed() { return None; }
    Some(notify())
}

#[cfg(windows)]
#[derive(Default)]
struct Output{
 window:windows_sys::Win32::Foundation::HWND, icon:bool, cache:PaintCache
}
#[cfg(windows)]
impl Output{
 fn update(&mut self,screen:&[String],messages:&[String],style:Banner, allowed:&impl Fn()->bool)->(Option<bool>, Option<bool>){
 use windows_sys::Win32::UI::{Shell::*,WindowsAndMessaging::*};
 use std::ptr::null_mut;
 // Only this thread creates, pumps and destroys the passive popup. No input handlers.
 unsafe{
 if self.window.is_null(){
 if screen.is_empty() && messages.is_empty() {
     self.cache = PaintCache::default();
     return (None, None);
 }
 let slot = &mut self.window;
 if !self.cache.ensure_window(Instant::now(), || {
 if !allowed() { return false; }
 let class:Vec<u16>="STATIC\0".encode_utf16().collect();
 *slot=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_TRANSPARENT|WS_EX_LAYERED|WS_EX_TOPMOST,
 class.as_ptr(),std::ptr::null(),WS_POPUP|0x000e|0x0200,0,0,0,0,null_mut(),null_mut(),null_mut(),std::ptr::null());
 if (*slot).is_null(){return false}
 if SetLayeredWindowAttributes(*slot,0,255,LWA_ALPHA)==0 {DestroyWindow(*slot);*slot=null_mut();return false}
 true
 }) {
     return ((!screen.is_empty()).then_some(false), (!messages.is_empty()).then_some(false));
 }
 }
 let mut msg=MSG::default();
 while PeekMessageW(&mut msg,self.window,0,0,PM_REMOVE)!=0{DispatchMessageW(&msg);}
 let text=screen.join("\r\n");
 let size = if screen.is_empty() { (0,0,0) } else {
     (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN),
      windows_sys::Win32::UI::HiDpi::GetDpiForWindow(self.window))
 };
 let window = self.window;
 if text.is_empty() && self.cache.shown.is_some() { ShowWindow(window, SW_HIDE); }
 let painted = self.cache.update(Instant::now(), text, style, size, || {
     let painted = Self::paint(window, screen, style, size, allowed);
     if !painted { ShowWindow(window, SW_HIDE); }
     painted
 });
 let banner = (!screen.is_empty()).then_some(painted);
 if !messages.is_empty(){
 let mut add_data=self.icon_data();
 add_data.uFlags=NIF_ICON|NIF_TIP;
 add_data.hIcon=LoadIconW(null_mut(),IDI_INFORMATION);
 for(p,c)in add_data.szTip.iter_mut().zip("PresSense".encode_utf16()){*p=c;}
 let mut info=self.icon_data();
 info.uFlags=NIF_INFO|NIF_REALTIME;
 info.dwInfoFlags=NIIF_INFO|NIIF_NOSOUND;
 for(p,c)in info.szInfoTitle.iter_mut().zip("PresSense".encode_utf16()){*p=c;}
 for(p,c)in info.szInfo.iter_mut().take(255).zip(messages.join(" · ").encode_utf16()){*p=c;}
 return (banner, send_windows_banner(allowed, &mut self.icon,
     || Shell_NotifyIconW(NIM_ADD,&add_data)!=0,
     || Shell_NotifyIconW(NIM_MODIFY,&info)!=0));
 }
 (banner, None)
 }
 }
 fn paint(window:windows_sys::Win32::Foundation::HWND, messages:&[String], style:Banner, (sw,sh,dpi):(i32,i32,u32), allowed:&impl Fn()->bool)->bool {
     use windows_sys::Win32::{Foundation::RECT,Graphics::Gdi::*,UI::WindowsAndMessaging::*};
     use std::ptr::null_mut;
     let rows = banner_rows(messages);
     let (w,h,scale) = dimensions(&rows,sw,sh,dpi);
     let rgb = |c:egui::Color32| u32::from_le_bytes([c.r(),c.g(),c.b(),0]);
     // The STATIC control holds the bitmap until replacement or window teardown.
     unsafe {
         let device = GetDC(window);
         if device.is_null() { return false; }
         let dc = CreateCompatibleDC(device);
         let bitmap = CreateCompatibleBitmap(device,w,h);
         ReleaseDC(window,device);
         if dc.is_null() || bitmap.is_null() {
             if !dc.is_null() { DeleteDC(dc); }
             if !bitmap.is_null() { DeleteObject(bitmap); }
             return false;
         }
         let old = SelectObject(dc,bitmap);
         let brush = CreateSolidBrush(rgb(style.bg));
         let mut rect = RECT {left:0,top:0,right:w,bottom:h};
         let mut ok = !old.is_null() && !brush.is_null() && FillRect(dc,&rect,brush)!=0;
         DeleteObject(brush);
         SetBkMode(dc,TRANSPARENT as i32);
         rect.left = (12.*scale) as i32;
         rect.right -= rect.left;
         let mut y = 12.;
         for (label,points,color) in rows {
             rect.top = (y*scale) as i32;
             y += points+10.;
             rect.bottom = (y*scale) as i32;
             let font = CreateFontW(-((points*scale).round() as i32),0,0,0,700,0,0,0,
                 DEFAULT_CHARSET as u32,0,0,CLEARTYPE_QUALITY as u32,0,windows_sys::w!("Segoe UI"));
             if font.is_null() { ok=false; break; }
             let prior = SelectObject(dc,font);
             let text:Vec<u16> = label.encode_utf16().collect();
             SetTextColor(dc,rgb(if color {style.accent} else {style.text}));
             ok &= DrawTextW(dc,text.as_ptr(),text.len() as i32,&mut rect,
                 DT_CENTER|DT_SINGLELINE|DT_VCENTER|DT_NOPREFIX)!=0;
             SelectObject(dc,prior);
             DeleteObject(font);
         }
         SelectObject(dc,old);
         DeleteDC(dc);
         if !ok || !allowed() { DeleteObject(bitmap); return false; }
         let replaced = SendMessageW(window,STM_SETIMAGE,IMAGE_BITMAP as usize,bitmap as isize);
         if replaced!=0 { DeleteObject(replaced as _); }
         let attached = SendMessageW(window,STM_GETIMAGE,IMAGE_BITMAP as usize,0);
         if attached != bitmap as isize { DeleteObject(bitmap); }
         attached!=0 && allowed() && SetWindowPos(window,HWND_TOPMOST,(sw-w)/2,
             (24.*scale) as i32,w,h,SWP_NOACTIVATE|SWP_SHOWWINDOW)!=0
     }
 }
 fn icon_data(&self)->windows_sys::Win32::UI::Shell::NOTIFYICONDATAW{
 use windows_sys::Win32::UI::Shell::NOTIFYICONDATAW;
 NOTIFYICONDATAW{cbSize:std::mem::size_of::<NOTIFYICONDATAW>() as u32,hWnd:self.window,uID:1,..Default::default()}
 }
}
#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[test]
fn scoped_preview_rejects_revoked_worker_guard_and_cannot_duplicate() {
    let worker = Worker::style_fixture();
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let check = flag.clone();
    let guard: PreviewGuard = Arc::new(move || check.load(Ordering::Acquire));
    let deadline = Instant::now() + Duration::from_secs(5);
    assert!(!worker.preview_scoped(Settings::default(), deadline, guard.clone()));
    assert!(!worker.previewing());
    flag.store(true, Ordering::Release);
    assert!(!worker.preview_scoped(Settings::default(), Instant::now(), guard.clone()));
    assert!(worker.preview_scoped(Settings::default(), deadline, guard.clone()));
    assert_eq!(worker.controls.lock().unwrap().preview.unwrap().end, deadline);
    assert!(!worker.preview_scoped(Settings::default(), deadline, guard.clone()));
    flag.store(false, Ordering::Release);
    assert!(!guard());
}

#[cfg(all(windows, test))]
#[test]
fn revoked_after_win32_banner_registration_skips_modify_but_keeps_cleanup_ownership() {
    use std::sync::atomic::AtomicBool;
    let stop = AtomicBool::new(false);
    let mut registered = false;
    let actual = send_windows_banner(&|| !stop.load(Ordering::Acquire), &mut registered, || {
        // Simulates Off arriving while NIM_ADD is in flight.
        stop.store(true, Ordering::Release);
        true
    }, || panic!("revoked before NIM_MODIFY"));
    assert_eq!(actual, None);
    assert!(registered, "cleanup still owns the registered icon");
    assert_eq!(send_windows_banner(&|| !stop.load(Ordering::Acquire), &mut registered, || false,
        || panic!("revoked before updating an existing icon")), None);
}

#[cfg(windows)]
impl Drop for Output{fn drop(&mut self){
 use windows_sys::Win32::UI::{Shell::*,WindowsAndMessaging::*};
 unsafe{if self.icon{Shell_NotifyIconW(NIM_DELETE,&self.icon_data());}
 if !self.window.is_null(){
     let bitmap = SendMessageW(self.window,STM_SETIMAGE,IMAGE_BITMAP as usize,0);
     if bitmap!=0 { windows_sys::Win32::Graphics::Gdi::DeleteObject(bitmap as _); }
     DestroyWindow(self.window);
 }}
}}


// The self-test consumes the real helper protocol, without constructing an OS output.
pub fn pipe_test(path: &std::path::Path) -> Result<(), String> {
    use std::io::{BufReader, Write};
    use std::process::Stdio;
    let mut child = crate::native::command(path).arg("--alerts")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let inbox = Arc::new(Mutex::new(crate::telemetry::Inbox::default()));
    let target = inbox.clone();
    let reader = BufReader::new(child.stdout.take().unwrap());
    let read = thread::spawn(move || crate::native::receive_telemetry(reader, &target, || {}));
    let result = (|| {
        child.stdin.as_mut().unwrap().write_all(b"N\nU\n").map_err(|e| e.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut settings = Settings::default();
        for &i in DISPLAY {
            settings.0[i].screen = true;
            settings.0[i].lead = 60;
        }
        let mut engine = Engine::default();
        let mut warned = false;
        while Instant::now() < deadline {
            let sample = inbox.lock().unwrap().alerts.pop_front();
            if let Some(sample) = sample {
                let (v, os) = engine.step(settings, sample, sample.at, Duration::from_millis(900));
                if !os.is_empty() || !v.toast.is_empty() {
                    return Err("Unexpected notification route".into());
                }
                if sample.state == 2 {
                    if v.screen != ["60 seconds · Your display may change"] {
                        return Err("Missing display warning during verification".into());
                    }
                    warned = true;
                } else if warned && sample.state == 1 && v.screen.is_empty() {
                    return Ok(());
                }
            } else if read.is_finished() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        Err("Missing countdown or cancellation".to_owned())
    })();
    drop(child.stdin.take());
    if result.is_err() { let _ = child.kill(); }
    let _ = child.wait();
    let _ = read.join();
    result?;
    println!("Camera-gated saver countdown and cancellation passed through the background pipe");
    Ok(())
}
#[cfg(test)]
mod tests {
 use super::*;
 fn all()->Settings{Settings([Rule{toast:true,native:true,screen:true,lead:5};9])}
 fn frame(at:Instant,stamp:u64,state:usize,due:u64)->Sample{
 Sample{at,stamp,state,due:[0,due,0,0,0]}
 }
 #[test]
 fn review_creation_and_layer_failures_share_backoff() {
     let mut cache = PaintCache::default();
     let now = Instant::now();
     for ms in [0, 250] {
         let at = now + Duration::from_millis(ms);
         assert!(!cache.ensure_window(at, || false));
         assert!(!cache.ensure_window(at + Duration::from_millis(249), || panic!("busy retry")));
     }
     assert!(cache.ensure_window(now + Duration::from_millis(500), || true));
 }

 #[test]
 fn review_recovery_is_channel_specific() {
     let mut errors = DeliveryErrors::default();
     assert!(errors.record((Some(false), None)));
     assert!(errors.record((None, None)));
     assert!(!errors.record((Some(true), None)));
     assert!(errors.record((Some(false), Some(false))));
     assert!(errors.record((Some(true), None)));
     assert!(!errors.record((None, Some(true))));
 }

 #[test]
 fn review_old_helper_timeout_never_substitutes_for_ack() {
     assert!(!helper_unconfirmed(1, Duration::from_millis(1999)));
     assert!(helper_unconfirmed(1, Duration::from_secs(2)));
     assert!(!helper_unconfirmed(0, Duration::from_secs(3)));
     let inbox = Mutex::new(crate::telemetry::Inbox::default());
     inbox.lock().unwrap().pending_alert_stops = 1;
     let wire = b"PSN1 1 3 2000 0 0 0 0\nPSN1 3000 3 5000 0 0 0 0\n";
     crate::native::receive_telemetry(std::io::BufReader::new(wire.as_slice()), &inbox, || {});
     assert!(inbox.lock().unwrap().alerts.is_empty());
     assert_eq!(inbox.lock().unwrap().pending_alert_stops, 1);
 }

 #[test]
 fn review_passive_paint_retries_only_after_backoff() {
     let mut cache = PaintCache::default();
     let now = Instant::now();
     let mut calls = 0;
     let mut draw = |ms: u64, text: &str, ok: bool| cache.update(
         now + Duration::from_millis(ms), text.into(), Banner::default(), (800, 600, 96),
         || { calls += 1; ok });
     assert!(draw(0, "prior", true));
     assert!(!draw(1, "pending", false));
     assert!(!draw(51, "pending", true), "failed paint was cached as success");
     assert!(draw(301, "pending", true));
     assert!(draw(351, "pending", true));
     assert!(!draw(401, "failed replacement", false));
     assert!(draw(701, "pending", true));
     assert!(!draw(801, "canceled", false));
     assert!(draw(802, "", false));
     assert!(draw(803, "fresh", true));
     assert_eq!(calls, 7);
 }

 #[test]
 fn legacy_preferences_remain_off_and_routes_roundtrip(){
 let mut prefs:crate::native::Preferences=serde_json::from_str(r#"{"port":"test","tray":true}"#).unwrap();
 assert!(!prefs.notifications.enabled());
 prefs.notifications.0[5]=Rule{toast:true,screen:true,native:false,lead:27};
 let bytes=serde_json::to_vec_pretty(&prefs).unwrap();
 assert!(bytes.len()<4096);
 let read:crate::native::Preferences=serde_json::from_slice(&bytes).unwrap();
 assert!(read.notifications==prefs.notifications&&read.tray);
 }
 #[test]
 fn inside_lead_deduplicates_cancels_replaces_and_expires(){
 let t=Instant::now();let mut e=Engine::default();let stale=Duration::from_secs(9);
 let step=|e:&mut Engine,ms,u|{let now=t+Duration::from_millis(ms);e.step(all(),frame(now,ms,2,u),now,stale)};
 let (_,a)=step(&mut e,0,8000);assert_eq!(a,["You may have stepped away"]);
 let (v,a)=step(&mut e,5900,8000);assert_eq!(a,["Your screen will turn off in 3 seconds"]);assert_eq!(v.screen,a);
 let (v,a)=step(&mut e,6200,8000);assert!(a.is_empty());assert_eq!(v.screen,["Your screen will turn off in 2 seconds"]);
 assert!(step(&mut e,6400,0).0.screen.is_empty());
 assert_eq!(step(&mut e,6500,7500).1,["Your screen will turn off in 1 second"]);
 assert_eq!(step(&mut e,6600,8500).1,["Your screen will turn off in 2 seconds"]);
 assert!(step(&mut e,8500,8500).0.screen.is_empty());
 }
 #[test]
 fn stale_disconnect_and_locked_clear_without_inventing_away(){
 let t=Instant::now();let mut e=Engine::default();let stale=Duration::from_millis(500);
 let s=frame(t,0,2,4000);
 assert_eq!(e.step(all(),s,t,stale).1.len(),2);
 let (v,a)=e.step(all(),s,t+stale,stale);
 assert_eq!(v.screen,["Signal lost"]);assert_eq!(a,v.screen);
 assert!(e.step(all(),frame(t,1,4,0),t,stale).1.is_empty());
 assert!(e.step(all(),frame(t,2,0,0),t,stale).0.screen.is_empty());
 assert!(Sample::parse(b"PSN1 42 4 0 0 100 0 0",t).is_none());
 assert!(Sample::parse(b"PSN1 42 1 0 0 0 0 0 extra",t).is_none());
 }
 #[test]
 fn simultaneous_independent_routes(){
 let mut c=Settings::default();let t=Instant::now();
 c.0[2].toast=true;c.0[4].screen=true;c.0[6].native=true;
 let s=Sample::parse(b"PSN1 1000 3 2500 0 1800 0 0\n",t).unwrap();
 let (v,n)=Engine::default().step(c,s,t,Duration::from_secs(1));
 assert_eq!(v.toast,["You’re away"]);assert_eq!(v.screen,["Your screen will lock in 2 seconds"]);assert_eq!(n,["Camera check in 1 second"]);
 }

    #[test]
    fn keyboard_edits_routes_and_dismisses_mixed_times() {
        use egui::Key::{Enter, Escape, Space, Tab};
        let ctx = egui::Context::default();
        let mut settings = Settings::default();
        settings.0[7].lead = 25;
        let draw = |s: &mut Settings, key: Option<egui::Key>| {
            let mut input = egui::RawInput::default();
            if let Some(key) = key {
                for pressed in [true, false] {
                    input.events.push(egui::Event::Key {
                        key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| { s.channels(ui, DISPLAY); s.timing(ui, DISPLAY); });
            });
            out.shapes.iter().any(|item| matches!(&item.shape,
                egui::Shape::Text(t) if t.galley.text() == "Use for all timed alerts"))
        };
        draw(&mut settings, None);
        draw(&mut settings, Some(Tab));
        draw(&mut settings, Some(Space));
        assert!(DISPLAY.iter().all(|&i| settings.0[i].toast));
        for _ in 0..3 { draw(&mut settings, Some(Tab)); }
        draw(&mut settings, Some(Enter));
        assert!(draw(&mut settings, None));
        draw(&mut settings, Some(Escape));
        assert!(!draw(&mut settings, None));
        assert_eq!(settings.0[7].lead, 25);
        assert_eq!(settings.0[5].lead, 5);
    }

    #[test]
    fn previous_profiles_open_without_migrating_or_enabling_rules() {
        for json in [
            r#"{"tray":true}"#,
            r#"{"tray":true,"notifications":[{},{"toast":true},{},{},{},{"screen":true,"lead":60},{"native":true,"lead":8},{"screen":true,"lead":12},{"toast":true,"lead":10}]}"#,
            r#"{"tray":true,"notifications":[{},{"toast":true},{},{},{},{},{},{},{}]}"#,
        ] {
            let prefs: crate::native::Preferences = serde_json::from_str(json).unwrap();
            let before = serde_json::to_vec(&prefs).unwrap();
            let mut draft = prefs.notifications;
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300., 600.))),
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| draft.settings(ui, RuleContext { os_idle: false, camera: true, lock: true }));
            });
            let visible = |label: &str| out.shapes.iter().any(|item| matches!(&item.shape,
                egui::Shape::Text(t) if t.galley.text() == label));
            assert_eq!(visible("Show as"), json.contains("toast"));
            assert_eq!(visible("Warn me"), json.contains("screen"));
            assert!(draft == prefs.notifications);
            let read: crate::native::Preferences = serde_json::from_slice(&before).unwrap();
            assert!(read.tray && read.notifications == draft);
            assert_eq!(serde_json::to_vec(&read).unwrap(), before);
        }
    }

    #[test]
    fn shared_controls_keep_exceptions_and_skip_instant_events() {
        let mut s = Settings::default();
        assert!(!s.enabled());
        s.toggle(DISPLAY, &[]);
        assert!(DISPLAY.iter().all(|&i| s.0[i].screen && !s.0[i].native && !s.0[i].toast));
        s.set_lead(DISPLAY, 60);
        s.0[7].native = true;
        s.toggle(&[6], DISPLAY);
        assert!(s.0[6].screen && !s.0[6].native);
        assert_eq!(s.0[6].lead, 5);
        s.toggle(&[6], DISPLAY);
        s.toggle(&[6], DISPLAY);
        assert_eq!(s.0[6].lead, 5);
        let mut foreign = Settings::default();
        foreign.0[7].toast = true;
        assert_eq!(foreign.enabled(), cfg!(windows));
        foreign.0[4].native = true;
        assert_eq!(foreign.enabled(), !cfg!(target_os = "linux"));
        s.toggle(PRESENCE, DISPLAY);
        assert_eq!(s.0[0].lead, 5);
        s.toggle(DISPLAY, DISPLAY);
        assert!(!s.selected(7) && s.selected(6) && s.selected(1));
        assert_eq!(s.0[7].lead, 60);
    }

    #[test]
    fn compact_groups_keep_overrides_until_explicit_change() {
        let mut settings = Settings::default();
        settings.0[7].lead = 23;
        settings.0[5].toast = true;
        settings.0[7].screen = true;
        settings.0[1].native = true;
        let before = serde_json::to_vec(&settings).unwrap();
        for width in [320., 680.] {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 700.))),
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    settings.settings(ui, RuleContext { os_idle: false, camera: true, lock: true });
                });
            });
            let labels: Vec<_> = out.shapes.iter().filter_map(|item| {
                if let egui::Shape::Text(t) = &item.shape { Some(t.galley.text()) } else { None }
            }).collect();
            for name in ["Notify me about", "Show as", "Warn me", "Presence changes · some", "Camera checks", "Advanced"] {
                assert_eq!(labels.iter().filter(|&&s| s == name).count(), 1);
            }
            assert!(!labels.contains(&"System screensaver"));
            if cfg!(windows) { assert!(labels.contains(&"Mixed times")); }
            assert_eq!(serde_json::to_vec(&settings).unwrap(), before);
        }
        settings.set_lead(DISPLAY, 12);
        assert!(DISPLAY.iter().all(|&i| settings.0[i].lead == 12));
        assert!(settings.0[5].toast && settings.0[1].native && !settings.0[7].toast);
        assert_eq!(settings.0[4].lead, 5);
    }

    #[test]
    fn combined_warning_uses_display_only_and_deduplicates_each_channel() {
        let now = Instant::now();
        let mut config = Settings::default();
        let mut e = Engine::default();
        let stale = Duration::from_millis(900);
        let first = Sample::parse(b"PSN1 500 2 0 0 60500 60500 0", now).unwrap();
        config.0[7] = Rule { screen:true, lead:60, ..Default::default() };
        let (v, os) = e.step(config, first, now, stale);
        assert_eq!(v.screen, ["60 seconds · Your display may change"]);
        assert!(v.toast.is_empty() && os.is_empty());
        config.0[7].native = true;
        config.0[6] = Rule { native:true, lead:60, ..Default::default() };
        let (v, os) = Engine::default().step(config, first, now, stale);
        assert_eq!(v.screen, ["60 seconds · Your display may change"]);
        assert_eq!(os, ["Camera check in 60 seconds"]);
        config.0[6] = Rule { toast:true, screen:true, native:true, lead:5 };
        let mut e = Engine::default();
        assert_eq!(e.step(config, first, now, stale).1, ["Camera check in 60 seconds"]);
        let later = Sample { stamp:55500, ..first };
        let (v, os) = e.step(config, later, now, stale);
        assert!(os.is_empty());
        assert_eq!(v.screen, ["Camera check in 5 seconds"]);
        assert_eq!(v.screen, v.toast);
        let (v, _) = e.step(config, frame(now, 55600, 1, 0), now, stale);
        assert!(v.screen.is_empty() && v.toast.is_empty());
    }

    #[test]
    fn burst_delivers_recent_events_without_obsolete_countdowns() {
        let now = Instant::now();
        let mut c = Settings::default();
        c.0[3] = Rule { toast:true, screen:true, native:true, lead:5 };
        let mut engine = Engine::default();
        let stale = Duration::from_millis(900);
        engine.step(c, frame(now,0,1,0), now, stale);
        let changes = engine.step(c,frame(now,1,4,0),now,stale).1;
        assert_eq!(changes, ["Signal lost"]);
        assert_eq!(recent_banners(changes).collect::<Vec<_>>(), ["Recent · Signal lost"]);
        let (v, n) = engine.step(c, frame(now,2,1,0), now, stale);
        assert!(n.is_empty());
        assert_eq!(v.screen, ["Recent · Signal lost"]);
        assert_eq!(v.toast, v.screen);
        assert!(engine.step(c,frame(now,3,0,0),now,stale).0.screen.is_empty());
    }

    #[test]
    fn enabling_channels_inside_a_pending_warning_does_not_restart_or_repeat_it() {
        let now = Instant::now();
        let mut s = Settings::default();
        let mut e = Engine::default();
        let stale = Duration::from_secs(1);
        let sample = Sample::parse(b"PSN1 500 2 0 0 4100 4100 0", now).unwrap();
        assert!(e.step(s, sample, now, stale).1.is_empty());
        s.0[7].native = true;
        assert_eq!(e.step(s, sample, now, stale).1, ["4 seconds · Your display may change"]);
        s.0[6].native = true;
        s.0[6].lead = 8;
        s.0[7].toast = true;
        let (view, messages) = e.step(s, Sample { stamp: 1500, ..sample }, now, stale);
        assert!(messages.is_empty());
        assert_eq!(view.toast, ["3 seconds · Your display may change"]);
        assert!(e.step(s, sample, now, stale).1.is_empty());
    }

    #[test]
    fn banner_distinguishes_time_and_fits_working_widths() {
        assert_eq!(parts("Preview · 5 seconds remaining"), ("Preview",Some("5 seconds")));
        assert_eq!(parts("Your screen will lock in 1 second"), ("Your screen will lock",Some("1 second")));
        assert_eq!(parts("Recent · Signal lost").1,None);
        let messages = ["60 seconds · Your display may change".into()];
        let rows=banner_rows(&messages);
        assert_eq!(rows[1].0,"Your display may change");
        assert!(rows[2].1>rows[1].1);
        for (w,h,dpi) in [(640,480,192),(1366,768,120),(3840,2160,288)] {
            let (width,height,scale)=dimensions(&rows,w,h,dpi);
            assert!(width<w && height<h && scale>=1.);
        }
    }

    #[test]
    fn preview_uses_delivery_channels_once_and_yields_to_real_alerts() {
        let now = Instant::now();
        for bits in 0..8 {
            let mut s = Settings::default();
            s.0[5] = Rule { toast:bits&1!=0, screen:bits&2!=0, native:bits&4!=0, lead:60 };
            let mut preview = Preview::new(s, now);
            let mut v = View::default();
            let mut os = vec![];
            assert!(preview.render(now, &mut v, &mut os));
            assert_eq!(!v.toast.is_empty(), bits&1!=0);
            assert_eq!(!v.screen.is_empty(), bits&2!=0 || bits==0);
            assert_eq!(!os.is_empty(), bits&4!=0);
            assert!(v.toast.iter().chain(&v.screen).chain(&os).all(|x|x.starts_with("Preview")));
            os.clear();
            assert!(preview.render(now+Duration::from_secs(4), &mut View::default(), &mut os));
            assert!(os.is_empty());
            assert!(!preview.render(now+Duration::from_secs(5), &mut View::default(), &mut os));
            let mut real = View { screen: vec!["Real warning".into()], ..Default::default() };
            assert!(!Preview::new(s,now).render(now,&mut real,&mut os));
            assert_eq!(real.screen, ["Real warning"]);
            assert!(os.is_empty() && real.toast.is_empty());
        }
    }

    #[test]
    fn ordered_alerts_coalesce_heartbeats_and_flush_on_hold() {
        let mut queue = std::collections::VecDeque::new();
        let now = Instant::now();
        for state in [1, 1, 2, 4, 1] { frame(now, 1, state, 0).enqueue(&mut queue); }
        assert_eq!(queue.iter().map(|s| s.state).collect::<Vec<_>>(), [1, 2, 4, 1]);
        frame(now, 2, 0, 0).enqueue(&mut queue);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].state, 0);
    }
}
