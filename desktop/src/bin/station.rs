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
("ddc","DDC","normal unavailable invalid unstable sent failed"),
("power","Panel","on off dim unknown"),
("saver","Screensaver","ready running absent disabled secure invalid unsupported"),
("session","Session","unlocked locked inactive suspended"),
("motion","Animation","normal reduced"),
("effect","Windows requests","normal ignored failed"),
("shade_key","Escape key","available busy"),
("login_error","Startup unavailable","off on"),
("tray_error","Tray unavailable","off on")];
struct Desk { next:usize, wait:String, sequence:Vec<(String,String,u64)>,running:Option<(Instant,usize)>, chord:String,reserved:String, screen:bool }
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
                ui.horizontal(|ui|{
                    ui.add(egui::TextEdit::singleline(&mut self.chord).desired_width(145.).hint_text("Ctrl+Alt+K"));
                    if ui.button("Press").clicked(){post("press",&self.chord)}
                });
                ui.horizontal(|ui|{
                    ui.add(egui::TextEdit::singleline(&mut self.reserved).desired_width(145.).hint_text("Reserved shortcut"));
                    if ui.button("Assign").clicked(){set("reserved",&self.reserved);}
                });
                ui.label(format!("Launch at login   {}",get("login","off")));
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
                            self.next=i;
                            if let Ok(ms)=self.wait.parse::<u64>(){self.sequence.push((key.to_string(),value,ms.clamp(100,600000)));}
                        }
                        ui.end_row();
                    }
                });
                ui.separator();ui.strong("Timed changes");
                ui.horizontal(|ui|{ui.label("Hold each new step (ms)");ui.add(egui::TextEdit::singleline(&mut self.wait).desired_width(80.));});
                ui.horizontal(|ui|{
                    if ui.button("Run").clicked(){self.running=Some((Instant::now(),0));}
                    if ui.button("Stop").clicked(){self.running=None;}
                    if ui.button("Clear").clicked(){self.running=None;self.sequence.clear();}
                    if ui.button("Defaults").clicked(){self.running=None;for (k,_,v) in DEVICE{set(k,v.split_whitespace().next().unwrap());}}
                });
                for (i,(k,v,ms)) in self.sequence.iter().enumerate(){let mark=if self.running.is_some_and(|(_,n)|n==i+1){"▶"}else{" "};ui.label(format!("{mark} {k}  {v}    {ms} ms")); }
            }
        });
    });
 }
}
fn main()->eframe::Result{
    std::fs::create_dir_all(lab::root().join("Files")).unwrap();
    eframe::run_native("Virtual workstation",eframe::NativeOptions{viewport:egui::ViewportBuilder::default().with_inner_size([400.,780.]).with_min_inner_size([360.,450.]),..Default::default()},Box::new(|_|Ok(Box::new(Desk{next:0,wait:"10000".into(),sequence:vec![],running:None,chord:String::new(),reserved:get("reserved",""),screen:false}))))
}
