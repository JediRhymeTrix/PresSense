use eframe::egui;
use std::path::{Path, PathBuf};

fn resolve(base:&Path,name:&str)->Option<PathBuf>{
    let mut parts=Path::new(name).components();
    if !matches!(parts.next(),Some(std::path::Component::Normal(_))) || parts.next().is_some()
        || name.contains([':', '/', '\\']) || name.ends_with([' ','.']) {return None}
    let f=std::fs::read_dir(base).ok()?.flatten()
        .find(|e|e.file_name().to_string_lossy().eq_ignore_ascii_case(name))?;
    if !f.file_type().ok()?.is_file(){return None}
    Some(f.path())
}
#[derive(Clone, Default)]
struct Choice {
    files: Vec<String>,
    name: String,
    invalid: bool,
}

pub fn select(ui: &mut egui::Ui, label: &str, notice: &mut String) -> Option<String> {
    let base = crate::lab::root().join("Files");
    let id = ui.make_persistent_id(("virtual-file", label));
    if ui.button(label).clicked() {
        if !crate::lab::allowed(&base) {
            *notice = "File folder unavailable.".into();
            return None;
        }
        let mut choice = Choice::default();
        let Ok(files) = std::fs::read_dir(&base) else {
            *notice = "Cannot read the virtual Files folder.".into();
            return None;
        };
        choice.files = files.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| label != "Choose displays.groups" || name.to_ascii_lowercase().ends_with(".groups"))
            .collect();
        choice.files.sort();
        ui.data_mut(|d| d.insert_temp(id, choice));
    }
    let mut choice = ui.data_mut(|d| d.remove_temp::<Choice>(id))?;
    let mut result = None;
    let mut cancel = false;
    let response = egui::Modal::new(id).show(ui.ctx(), |ui| {
        ui.set_min_width(280.);
        ui.heading("Virtual workstation · Files");
        let mut open = false;
        egui::ScrollArea::vertical().max_height(186.).show(ui, |ui| {
            for name in &choice.files {
                let row = ui.selectable_label(&choice.name == name, name);
                if row.clicked() {
                    choice.name.clone_from(name);
                    choice.invalid = false;
                }
                open |= row.double_clicked();
            }
        });
        if label == "Choose displays.groups" {
            ui.weak("Showing .groups files. Enter another manifest name below.");
        }
        ui.label("File name");
        if ui.text_edit_singleline(&mut choice.name).changed() { choice.invalid = false; }
        ui.horizontal(|ui| {
            open |= ui.button("Open").clicked();
            cancel = ui.button("Cancel").clicked();
        });
        if open {
            result = resolve(&base, &choice.name).filter(|p| crate::lab::allowed(p))
                .and_then(|p| p.to_str().map(str::to_owned));
            choice.invalid = result.is_none();
        }
        if choice.invalid { ui.label("File unavailable. Choose a file from this folder."); }
    });
    if !cancel && result.is_none() && !response.should_close() {
        ui.data_mut(|d| d.insert_temp(id, choice));
    }
    result
}
#[test]
fn only_current_regular_entries(){
    let dir=tempfile::tempdir().unwrap();
    let f=dir.path().join("Studio.groups");
    std::fs::write(&f,b"abc").unwrap();
    assert_eq!(resolve(dir.path(),"studio.groups"),Some(f.clone()));
    for s in ["","..","../Studio.groups","C:\\file","\\\\server\\asset","nul","file:secret"]{assert!(resolve(dir.path(),s).is_none());}
    std::fs::remove_file(f).unwrap();
    assert!(resolve(dir.path(),"Studio.groups").is_none());
}
