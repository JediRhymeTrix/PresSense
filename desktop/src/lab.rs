use std::{fs, path::{Path,PathBuf}, sync::OnceLock, time::Duration, io::Write};
pub fn root() -> &'static Path {
    static ROOT:OnceLock<PathBuf>=OnceLock::new();
    ROOT.get_or_init(||std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("Station"))
}
fn path(k:&str)->PathBuf {
    assert!(!k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)));
    root().join(k)
}
pub fn get(k:&str,default:&str)->String {
    fs::read_to_string(path(k)).ok().filter(|s|!s.is_empty() && s.len()<32768).unwrap_or_else(||default.to_string())
}
pub fn set(k:&str,value:&str) {
    if let Ok(mut tmp)=tempfile::NamedTempFile::new_in(root()) {
        if tmp.write_all(value.as_bytes()).is_ok() {let _=tmp.persist(path(k));}
    }
}
pub fn log(line:&str){
    if let Ok(mut f)=fs::OpenOptions::new().append(true).create(true).open(root().join("events.log")){
        let _=f.write_all(format!("{} {}\n",stamp(),line).as_bytes());
    }
}
pub fn stamp()->u128 {std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()}
pub struct Listener(std::sync::mpsc::Sender<()>, Option<std::thread::JoinHandle<()>>);
impl Drop for Listener {fn drop(&mut self){let _=self.0.send(());if let Some(t)=self.1.take(){let _=t.join();}}}
pub fn listen(key:&'static str,handler:impl Fn(&str)+Send+'static)->Listener{
    let (tx,rx)=std::sync::mpsc::channel();
    let mut previous=get(key,"");
    Listener(tx,Some(std::thread::spawn(move||{
        while matches!(rx.recv_timeout(Duration::from_millis(35)),Err(std::sync::mpsc::RecvTimeoutError::Timeout)){
            let next=get(key,"");
            if !next.is_empty() && next!=previous {
                if let Some((_,item))=next.split_once(' '){handler(item);}
                previous=next;
            }
        }
    })))
}
pub fn check_helper(exe:&Path)->bool{
    use sha2::{Digest,Sha256};
    let Ok(me)=std::env::current_exe() else{return false};
    let helper=me.with_file_name("pressense.exe");
    if exe!=helper{return false}
    for (path,hash) in [(helper,option_env!("LAB_AGENT_SHA")), (me.with_file_name("camera").join("pressense-camera.exe"),option_env!("LAB_CAMERA_SHA"))] {
        let Ok(bytes)=fs::read(path) else{return false};
        if hex::encode(Sha256::digest(bytes))!=hash.unwrap_or(""){return false}
    }
    true
}
pub fn allowed(path:&Path)->bool{
    path.components().all(|c|!matches!(c,std::path::Component::ParentDir)) &&
    path.starts_with(root()) && path.canonicalize().ok().zip(root().canonicalize().ok()).is_some_and(|(p,r)|p.starts_with(r))
}
