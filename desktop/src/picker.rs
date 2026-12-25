use std::path::{Path, PathBuf};
use windows_sys::Win32::{Foundation::HWND,UI::WindowsAndMessaging::*,UI::Input::KeyboardAndMouse::GetActiveWindow,System::LibraryLoader::GetModuleHandleW};

fn wide(text:&str)->Vec<u16>{text.encode_utf16().chain([0]).collect()}

fn resolve(base:&Path,name:&str)->Option<PathBuf>{
    let mut parts=Path::new(name).components();
    if !matches!(parts.next(),Some(std::path::Component::Normal(_))) || parts.next().is_some()
        || name.contains([':', '/', '\\']) || name.ends_with([' ','.']) {return None}
    let f=std::fs::read_dir(base).ok()?.flatten()
        .find(|e|e.file_name().to_string_lossy().eq_ignore_ascii_case(name))?;
    if !f.file_type().ok()?.is_file(){return None}
    Some(f.path())
}
struct Choice {base:PathBuf, files:Vec<String>, result:Option<PathBuf>}

unsafe extern "system" fn handler(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize {
    if msg==WM_INITDIALOG {
        SetWindowLongPtrW(hwnd,GWLP_USERDATA,lp);
        let state=&*(lp as *const Choice);
        for name in &state.files {
            SendDlgItemMessageW(hwnd,100,LB_ADDSTRING,0,wide(name).as_ptr() as isize);
        }
        if state.files.is_empty(){SetDlgItemTextW(hwnd,102,wide("No files in this folder.").as_ptr());}
        return 1;
    }
    if msg==WM_CLOSE || (msg==WM_COMMAND && wp & 65535 == 2){EndDialog(hwnd,2);return 1;}
    if msg!=WM_COMMAND{return 0}
    let ptr=GetWindowLongPtrW(hwnd,GWLP_USERDATA) as *mut Choice;
    if ptr.is_null(){return 0}
    let id=wp & 65535;
    let event=(wp>>16) as u32;
    if id==100 && matches!(event,LBN_SELCHANGE|LBN_DBLCLK){
        let index=SendDlgItemMessageW(hwnd,100,LB_GETCURSEL,0,0);
        if let Some(name)=(&(*ptr).files).get(index as usize) {
            SetDlgItemTextW(hwnd,101,wide(name).as_ptr());
            SetDlgItemTextW(hwnd,102,wide("").as_ptr());
        }
        if event==LBN_SELCHANGE{return 1}
    }else if id!=1{return 0}
    let mut value=[0u16;512];
    let len=GetDlgItemTextW(hwnd,101,value.as_mut_ptr(),512);
    let name=String::from_utf16_lossy(&value[..len as usize]);
    if let Some(path)=resolve(&(*ptr).base,&name) {
        (*ptr).result=Some(path);
        EndDialog(hwnd,1);
    }else{
        SetDlgItemTextW(hwnd,102,wide("File unavailable. Choose a file from this folder.").as_ptr());
    }
    1
}
pub fn select(notice:&mut String)->Option<String>{
    let base=crate::lab::root().join("Files");
    if !crate::lab::allowed(&base){*notice="File folder unavailable.".into();return None}
    let mut files:Vec<_>=std::fs::read_dir(&base).ok()?.flatten().filter(|e|e.file_type().is_ok_and(|t|t.is_file()))
        .filter_map(|e|e.file_name().into_string().ok()).collect();
    files.sort();
    let mut state=Choice{base,files,result:None};
    let code=unsafe{DialogBoxParamW(GetModuleHandleW(std::ptr::null()),201usize as *const u16,GetActiveWindow(),Some(handler),(&mut state as *mut Choice) as isize)};
    if code == -1 {*notice="Unable to open the local file picker.".into();}
    state.result.filter(|p|crate::lab::allowed(p)).map(|p|p.to_string_lossy().into_owned())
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
