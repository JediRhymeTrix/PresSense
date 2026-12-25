#![windows_subsystem="windows"]
#[path="../lab.rs"] mod lab;
use eframe::egui::{self,Ui};
use lab::{get,set,stamp};
use std::time::{Instant,Duration};
const DEVICE:&[(&str,&str,&str)]=&[
("radar","Room","sit lean away return auto absent basic stale invalid interrupted reconnect unplugged preview-timeout"),
("frame_ms","Report interval (ms)","100 25 50 125 200 500 900 1000 1500 2000"),
("usb","USB","ready absent busy multiple changed invalid unplugged manual wrongchip wrongsize"),
("firmware","Bridge","ready waiting silent invalid old newer blank foreign wrong-board"),
("setup","Setup service","normal offline broken"),
("flash","Write cycle","normal interrupt readback reset"),
("flash_ms","Write time (ms)","5000 1000 10000 30000"),
("camera","Camera","person empty uncertain dark absent denied busy invalid timeout interrupted"),
("display","Screens","normal dual absent cloned hdr invalid"),
("ddc","DDC","normal duplicate duplicate-unstable unavailable invalid unstable sent failed"),
("power","Panel","on off dim unknown"),
("saver","Screensaver","ready running absent disabled secure invalid unsupported"),
("session","Session","unlocked locked inactive suspended"),
("motion","Animation","normal reduced"),
("effect","Windows requests","normal ignored failed"),
("shade_key","Escape key","available busy"),
("login_error","Startup unavailable","off on"),
("tray_error","Tray unavailable","off on")];
#[derive(Default)]
struct Desk { confirm_replace:bool, next:usize, wait:String, sequence:Vec<(String,String,u64)>,running:Option<(Instant,usize)>, chord:String,reserved:String, screen:bool }
fn post(k:&str,s:&str){set(k,&format!("{} {s}",stamp()))}
fn tray(ui:&mut Ui){
    if get("tray","off")!="on" {ui.weak("No icon in the notification area");return}
    let Ok((status,pause,enabled,cam,checked,rate,rgba))=serde_json::from_str::<(String,String,bool,String,bool,String,Vec<u8>)>(&get("tray_status","")) else{return};
    ui.horizontal(|ui|{
        if rgba.len()==1024 {
            let image=egui::ColorImage::from_rgba_unmultiplied([16,16],&rgba);
            let tex=ui.ctx().load_texture("Tray",image,egui::TextureOptions::NEAREST);
            if ui.image((tex.id(),egui::vec2(24.,24.))).interact(egui::Sense::click()).double_clicked(){post("menu","pressense.open");}
        }
        ui.strong(status);
        if get("feedback","off")=="on"{ui.label("Setting changed");}
    });
    ui.weak(rate);
    if ui.button("Open PresSense").clicked(){post("menu","pressense.open")}
    if ui.add_enabled(enabled,egui::Button::new(pause)).clicked(){post("menu","pressense.pause")}
    if ui.selectable_label(checked,cam).clicked(){post("menu","pressense.camera")}
    if ui.button("Camera settings…").clicked(){post("menu","pressense.camera.settings")}
    ui.menu_button("Switch monitor input",|ui|{
        if let Ok(items)=serde_json::from_str::<Vec<(String,String,bool)>>(&get("tray_inputs","")) {
            for (id,label,active) in items {
                if ui.add_enabled(active,egui::Button::new(label)).clicked(){post("menu",&id);ui.close_menu();}
            }
        }
    });
    if ui.button("Quit PresSense").clicked(){post("menu","pressense.quit")}
}
fn panel(ui:&mut Ui,n:usize){
    let power=get("power","on");
    let session=get("session","unlocked");
    let saver=get("saver","ready");
    let input=get(&format!("input{n}"),"0f");
    let shade=get(&format!("shade{n}"),"0");
    let opacity=shade.split_whitespace().next().and_then(|v|v.parse::<f32>().ok()).unwrap_or(0.);
    let level=(if power=="off"{0.}else if power=="dim"{0.25}else{1.}) * (1.-opacity/255.).clamp(0.,1.);
    let (rect,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),68.),egui::Sense::hover());
    let fill=if saver=="running"{egui::Color32::from_rgb(75,48,114)}else{egui::Color32::from_rgb(22,88,99)};
    ui.painter().rect_filled(rect,6.,eframe::egui::Color32::from_rgb((fill.r() as f32*level) as u8,(fill.g() as f32*level) as u8,(fill.b() as f32*level) as u8));
    ui.painter().text(rect.center(),egui::Align2::CENTER_CENTER,format!("Screen {n}   ·   {power}   ·   {session}   ·   {input}"),egui::FontId::proportional(15.),egui::Color32::WHITE);
    ui.small(format!("Shade {shade}    Saver {saver}"));
}
const TUNING: [(&str,u64);9] = [
    ("sit",25000), ("lean",20000), ("away",20000), ("return",20000),
    ("sit",60000), ("lean",15000), ("away",68500), ("return",2000), ("sit",30000),
];

impl Desk {
    fn preset(&mut self, ui: &mut Ui) {
        if self.running.is_some() {
            ui.weak("Stop before loading the tuning example.");
            return;
        }
        let replace = if self.confirm_replace {
            ui.label("Replace all queued changes with the tuning example?");
            ui.horizontal(|ui| {
                if ui.button("Keep queue").clicked() { self.confirm_replace=false; }
                ui.button("Replace queue").clicked()
            }).inner
        } else if ui.button("Load tuning example (9 steps)").clicked() {
            self.confirm_replace = !self.sequence.is_empty();
            self.sequence.is_empty()
        } else { false };
        if replace {
            self.sequence = TUNING.iter().map(|&(room,ms)| ("radar".into(),room.into(),ms)).collect();
            self.confirm_replace=false;
        }
    }

    fn progress(&self, now: Instant) -> String {
        let Some((due,n)) = self.running else { return format!("Stopped · {} steps queued", self.sequence.len()) };
        if n == 0 { return "Starting timed changes".into(); }
        let remaining = due.saturating_duration_since(now);
        let until_due: Duration = self.sequence[..n].iter().map(|step| Duration::from_millis(step.2)).sum();
        let elapsed = until_due.saturating_sub(remaining);
        format!("{:.1}s elapsed · {n}/{} · {:.1}s left in step", elapsed.as_secs_f32(), self.sequence.len(), remaining.as_secs_f32())
    }
}

impl eframe::App for Desk {
 fn update(&mut self,ctx:&egui::Context,_:&mut eframe::Frame){
    ctx.request_repaint_after(Duration::from_millis(80));
    if let Some((due,n))=self.running {
        if due<=Instant::now(){
            if let Some((k,v,ms))=self.sequence.get(n){
                set(k,v); self.running=Some((due+Duration::from_millis(*ms),n+1));
            }else{self.running=None;}
        }
    }
    egui::CentralPanel::default().show(ctx,|ui|{
        ui.heading("Virtual workstation");
        ui.horizontal(|ui|{ui.selectable_value(&mut self.screen,false,"Devices");ui.selectable_value(&mut self.screen,true,"Desktop");});
        ui.separator();
        if !self.screen { ui.strong(self.progress(Instant::now())); }
        egui::ScrollArea::vertical().show(ui,|ui|{
            if self.screen {
                match get("display","normal").as_str(){"absent"=>{ui.label("No screens");},"dual"=>{panel(ui,1);panel(ui,2)},_=>panel(ui,1)}
                ui.small(format!("Keep awake    Display {}    System {}",get("display_request","off"),get("system_request","off")));
                ui.horizontal(|ui|{
                    if ui.button("Move mouse").clicked(){set("activity",&stamp().to_string());if get("saver","ready")=="running"{set("saver","ready");}set("power","on");}
                    if ui.button("Escape shade").clicked(){set("escape",&stamp().to_string());}
                });
                ui.separator();
                ui.heading("Notification area");
                tray(ui);
                ui.separator();
                ui.heading("External keyboard");
                ui.label("Enter a shortcut, for example Ctrl+Alt+K.");
                ui.horizontal(|ui|{
                    ui.add(egui::TextEdit::singleline(&mut self.chord).desired_width(145.).hint_text("Enter shortcut"));
                    if ui.add_enabled(!self.chord.trim().is_empty(),egui::Button::new("Press")).clicked(){post("press",&self.chord)}
                });
                ui.horizontal(|ui|{
                    ui.add(egui::TextEdit::singleline(&mut self.reserved).desired_width(145.).hint_text("Reserved shortcut"));
                    if ui.button("Assign").clicked(){set("reserved",&self.reserved);}
                });
                ui.label(format!("Simulated login launch   {}",get("login","off")));
                ui.collapsing("Clipboard",|ui|{ui.label(get("clipboard","Empty"));});
                ui.collapsing("Browser",|ui|{ui.label(get("browser","No page open"));});
            }else{
                ui.weak("Changes take effect on the virtual computer only.");
                egui::Grid::new("devices").striped(true).spacing([12.,5.]).show(ui,|ui|{
                    for (i,&(key,title,values)) in DEVICE.iter().enumerate(){
                        let value=get(key,values.split_whitespace().next().unwrap());
                        ui.label(title);
                        egui::ComboBox::from_id_salt(key).width(142.).selected_text(&value).show_ui(ui,|ui|{
                            for v in values.split_whitespace(){if ui.selectable_label(v==value,v).clicked(){set(key,v);}}
                        });
                        if ui.small_button("+").on_hover_text("Queue current state").clicked() {
                            self.confirm_replace=false;
                            self.next=i;
                            if let Ok(ms)=self.wait.parse::<u64>(){self.sequence.push((key.to_string(),value,ms.clamp(100,600000)));}
                        }
                        ui.end_row();
                    }
                });
                ui.separator();ui.strong("Timed changes");
                self.preset(ui);
                ui.horizontal(|ui|{ui.label("Hold each new step (ms)");ui.add(egui::TextEdit::singleline(&mut self.wait).desired_width(80.));});
                ui.horizontal(|ui|{
                    if ui.button("Run").clicked(){self.confirm_replace=false;self.running=Some((Instant::now(),0));}
                    if ui.button("Stop").clicked(){self.running=None;}
                    if ui.button("Clear").clicked(){self.confirm_replace=false;self.running=None;self.sequence.clear();}
                    if ui.button("Defaults").clicked(){self.confirm_replace=false;self.running=None;for (k,_,v) in DEVICE{set(k,v.split_whitespace().next().unwrap());}}
                });
                for (i,(k,v,ms)) in self.sequence.iter().enumerate(){let mark=if self.running.is_some_and(|(_,n)|n==i+1){"▶"}else{" "};ui.label(format!("{mark} {k}  {v}    {ms} ms")); }
            }
        });
    });
 }
}
fn main()->eframe::Result{
    std::fs::create_dir_all(lab::root().join("Files")).unwrap();
    eframe::run_native("Virtual workstation",eframe::NativeOptions{viewport:egui::ViewportBuilder::default().with_inner_size([400.,780.]).with_min_inner_size([360.,450.]),..Default::default()},Box::new(|_|Ok(Box::new(Desk{confirm_replace:false,next:0,wait:"10000".into(),sequence:vec![],running:None,chord:String::new(),reserved:get("reserved",""),screen:false}))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context,Event,RawInput,Pos2,Rect,PointerButton,Modifiers};
    fn click(ctx:&Context,width:f32,label:&str,mut render:impl FnMut(&mut Ui)) {
        let mut frame=|events|ctx.run(RawInput{
            screen_rect:Some(Rect::from_min_size(Pos2::ZERO,egui::vec2(width,450.))),
            events,..Default::default()
        },|ctx|{egui::CentralPanel::default().show(ctx,|ui|render(ui));});
        frame(vec![]);
        let out=frame(vec![]);
        let pos=out.shapes.iter().find_map(|s| {
            let egui::Shape::Text(t)=&s.shape else{return None};
            (t.galley.text()==label && s.clip_rect.contains_rect(t.visual_bounding_rect())).then(||t.visual_bounding_rect().center())
        }).unwrap_or_else(||panic!("missing {label}"));
        for pressed in [true,false] {
            frame(vec![Event::PointerMoved(pos),Event::PointerButton{pos,pressed,button:PointerButton::Primary,modifiers:Modifiers::NONE}]);
        }
    }

    #[test]
    fn guarded_load_and_clock() {
        for width in [360.,400.] {
            let mut desk=Desk::default();
            let ctx=Context::default();
            let load="Load tuning example (9 steps)";
            click(&ctx,width,load,|ui|desk.preset(ui));
            assert_eq!(desk.sequence.len(),9);
            assert!(desk.running.is_none());
            let example=desk.sequence.clone();
            let start=Instant::now();
            let mut ms=0;
            for (i,(key,value,length)) in example.iter().enumerate(){
                assert_eq!(key,"radar");
                assert_eq!(value,TUNING[i].0);
                assert_eq!(ms,[0,25000,45000,65000,85000,145000,160000,228500,230500][i]);
                let now=start+Duration::from_millis(ms);
                ms+=length;
                desk.running=Some((start+Duration::from_millis(ms),i+1));
                let progress=desk.progress(now);
                assert!(progress.starts_with(&format!("{:.1}s elapsed · {}/9",now.duration_since(start).as_secs_f32(),i+1)));
                assert!(progress.ends_with(&format!("{:.1}s left in step",*length as f32/1000.)));
            }
            assert_eq!(ms,260500);
            desk.running=None;
            let custom=vec![("usb".to_string(),"ready".to_string(),4000)];
            desk.sequence=custom.clone();
            click(&ctx,width,load,|ui|desk.preset(ui));
            assert_eq!(desk.sequence,custom);
            click(&ctx,width,"Keep queue",|ui|desk.preset(ui));
            assert_eq!(desk.sequence,custom);
            click(&ctx,width,load,|ui|desk.preset(ui));
            click(&ctx,width,"Replace queue",|ui|desk.preset(ui));
            assert_eq!(desk.sequence,example);
            assert!(desk.running.is_none());
        }
    }

    #[test]
    #[ignore = "requires isolated Station"]
    fn tray_click_and_room_isolation() {
        assert_eq!(lab::root(),std::path::Path::new(&std::env::var_os("R5_PRIVATE_STATION").unwrap()));
        set("radar","lean");
        let mut desk=Desk::default();
        let ctx=Context::default();
        click(&ctx,360.,"Load tuning example (9 steps)",|ui|desk.preset(ui));
        assert_eq!(get("radar",""),"lean");
        set("tray","on");
        set("tray_status",&serde_json::to_string(&("Ready","Pause",true,"Camera",false,"",Vec::<u8>::new())).unwrap());
        for _ in 0..6 {
            set("menu","none");
            click(&ctx,360.,"Quit PresSense",tray);
            assert!(get("menu","").ends_with(" pressense.quit"));
        }
    }
}
