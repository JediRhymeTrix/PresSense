#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target { AppleSilicon, LinuxX64, OtherMac, OtherLinux }

pub(super) fn canonical_archive(target: Target, version: &str) -> Option<String> {
    let suffix = match target {
        Target::AppleSilicon => "macos-arm64.tar.gz",
        Target::LinuxX64 => "linux-x64.tar.gz",
        _ => return None,
    };
    // Caller supplies only the canonical parsed Candidate version. Also reject
    // anything capable of turning this filename into a path.
    if version.is_empty() || version.len() > 64 || !version.bytes().next()?.is_ascii_digit()
        || version.contains("..") || !version.bytes().all(|b| b.is_ascii_lowercase()
            || b.is_ascii_digit() || b == b'.' || b == b'-') { return None; }
    Some(format!("PresSense-v{version}-{suffix}"))
}

pub(super) fn steps(target: Target, archive: Option<&str>) -> String {
    let first = archive.map_or("Open the official release and find the archive matching your device.".to_owned(),
        |file| format!("In the official GitHub release, download {file} and SHA256SUMS."));
    match target {
        Target::AppleSilicon => format!("{first}\nIn Finder, find both files in Downloads. Compare the archive’s SHA-256 with the same release’s SHA256SUMS (see the release verification guide). Double-click the .tar.gz in Finder to extract it. Quit PresSense. In Finder, copy the previous PresSense.app from Applications to a backup folder without opening it. Then drag the extracted PresSense.app into Applications and choose Replace if prompted. Reopen only the new copy in Applications. Keep the backup until the new copy works; do not open both copies."),
        Target::LinuxX64 => format!("If your distro or package manager installed PresSense, update through that manager instead; do not replace its files.\n{first}\nCompare the archive’s SHA-256 with the same release’s SHA256SUMS (see the release verification guide). Quit PresSense. Extract the complete archive into a new user-owned folder. Keep the desktop and helper together and launch the new copy normally. Keep the prior folder for rollback."),
        Target::OtherMac | Target::OtherLinux => "PresSense did not find a matching archive for this architecture in the selected release. Check the official release for supported builds. If PresSense was installed by a package manager, use that manager.".into(),
    }
}

#[cfg(any(target_os="macos",target_os="linux"))]
pub(super) fn current_target() -> Target {
    if cfg!(target_os="macos"){
        if cfg!(target_arch="aarch64"){Target::AppleSilicon}else{Target::OtherMac}
    }else if cfg!(target_arch="x86_64"){Target::LinuxX64}else{Target::OtherLinux}
}

#[cfg(any(test,target_os="macos",target_os="linux"))]
#[path = "app_update_fallback/reveal_generation.rs"]
mod reveal_generation;
#[cfg(all(target_os="macos",target_arch="aarch64",feature="manual-app-download",feature="informational-update-check"))]
pub(super) use reveal_generation::RevealGeneration;

#[cfg(any(target_os="macos",target_os="linux"))]
pub(super) fn open_downloads() -> bool {
    reveal_target(false,|_|{
        let dirs=directories::UserDirs::new()?;
        let path=dirs.download_dir()?.canonicalize().ok()?;
        path.is_dir().then_some(path)
    },None)
}

#[cfg(all(target_os="linux",feature="manual-app-download",feature="informational-update-check"))]
pub(super) fn open_retained(stage:std::sync::Arc<crate::app_update_fallback_archive::RetainedStage>)->bool {
    reveal_target(false,move |_|stage.checked_path().ok(),None)
}

#[cfg(all(target_os="macos",target_arch="aarch64",feature="manual-app-download",feature="informational-update-check"))]
pub(super) fn select_retained(stage:std::sync::Arc<crate::app_update_fallback_archive::RetainedStage>,
    generation: std::sync::Arc<RevealGeneration>, owner: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ctx: eframe::egui::Context,
)->bool {
    let view=Box::new(move||ctx.input(|i|i.focused&&!i.viewport().close_requested()));
    reveal_target(true,move |live|stage.checked_path(live).ok(),Some((generation,owner,view)))
}

#[cfg(any(test,target_os="macos",target_os="linux"))]
fn with_checked_directory<T>(current:impl FnOnce()->Option<std::path::PathBuf>,
    open:impl FnOnce(std::path::PathBuf)->T)->Option<T> {
    let path=current()?;
    if !path.is_absolute(){return None;}
    Some(open(path))
}

#[cfg(any(target_os="macos",target_os="linux"))]
type RevealGate = (
    std::sync::Arc<reveal_generation::RevealGeneration>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    Box<dyn Fn()->bool+Send>,
);

#[cfg(any(target_os="macos",target_os="linux"))]
fn reveal_target(select_only:bool,mut current:impl FnMut(&dyn Fn()->bool)->Option<std::path::PathBuf>+Send+'static,
    gate:Option<RevealGate>)->bool {
    use std::{process::{Command,Stdio},sync::atomic::{AtomicBool,Ordering},time::{Duration,Instant}};
    static BUSY: AtomicBool=AtomicBool::new(false);
    if select_only && gate.is_none(){return false;}
    if BUSY.swap(true,Ordering::AcqRel){return true;}
    let worker=std::thread::Builder::new().name("PresSense reveal Downloads".into()).spawn(move||{
        let action=(||{
            let open=|path:std::path::PathBuf| {
                if !path.is_absolute(){return None;}
                let mut cmd=Command::new(if cfg!(target_os="macos"){"/usr/bin/open"}else{"/usr/bin/xdg-open"});
                // Apple Finder chooses the entry without executing the bundle.
                if select_only { cmd.arg("-R"); }
                cmd.arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
            };
            let mut child=match gate {
                Some((generation,owner,view))=>generation.dispatch_checked(&owner,&view,current,open)??,
                None=>with_checked_directory(||current(&||true),open)??,
            };
            let until=Instant::now()+Duration::from_secs(4);
            while Instant::now()<until {
                match child.try_wait(){Ok(Some(_))=>return Some(()),Ok(None)=>(),Err(_)=>break}
                std::thread::sleep(Duration::from_millis(30));
            }
            let _=child.kill();
            let _=child.wait();
            Some(())
        })();
        let _=action;
        BUSY.store(false,Ordering::Release);
    });
    if worker.is_err(){BUSY.store(false,Ordering::Release);return false;}
    true
}

pub(crate) fn expected_hash(checksums: &[u8], archive: &str) -> Option<[u8;32]> {
    const LIMIT: usize = 16 * 1024;
    if checksums.len() > LIMIT { return None; }
    let mut found=None;
    for line in std::str::from_utf8(checksums).ok()?.lines() {
        if line.is_empty() {continue;}
        let bytes=line.as_bytes();
        if bytes.len()<67 || bytes[64]!=b' ' || !matches!(bytes[65],b' '|b'*')
            || !bytes[..64].iter().all(u8::is_ascii_hexdigit) {return None;}
        let name=line.get(66..)?;
        if !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'.'|b'-'|b'_')) {return None;}
        if name.eq_ignore_ascii_case(archive) {
            if name!=archive || found.is_some(){return None;}
            let mut sha=[0;32];
            hex::decode_to_slice(&bytes[..64],&mut sha).ok()?;
            found=Some(sha);
        }
    }
    found
}

#[cfg(any(target_os="macos",target_os="linux"))]
pub(super) mod verify {
    use super::expected_hash;
    use sha2::{Digest,Sha256};
    use std::{fs::File,io::Read,sync::{Arc,atomic::{AtomicBool,Ordering},mpsc},time::{Instant,Duration}};
    use rustix::fs::{self,OFlags,Mode};
    use std::os::unix::fs::MetadataExt;
    const ARCHIVE_LIMIT:u64=160*1024*1024;
    const CHECKSUM_LIMIT:u64=16*1024;

    pub(crate) struct Job {
        pub sequence:u64,
        pub archive:String,
        pub reply:mpsc::Receiver<Result<(), &'static str>>,
        stop:Arc<AtomicBool>,
    }
    impl Drop for Job {
        fn drop(&mut self){ self.stop.store(true,Ordering::Release); }
    }
    impl Job {
        pub fn start(sequence:u64,archive:String,ctx:eframe::egui::Context)->Option<Self>{
            let (tx,reply)=mpsc::sync_channel(1);
            let stop=Arc::new(AtomicBool::new(false));
            let worker_stop=stop.clone();
            let name=archive.clone();
            std::thread::Builder::new().name("PresSense compare release checksum".into()).spawn(move||{
                let result=run(&name,&worker_stop,Instant::now()+Duration::from_secs(12));
                if !worker_stop.load(Ordering::Acquire) && tx.send(result).is_ok(){ctx.request_repaint();}
            }).ok()?;
            Some(Self{sequence,archive,reply,stop})
        }
    }
    fn run(archive:&str,stop:&AtomicBool,until:Instant)->Result<(), &'static str>{
        let current=||!stop.load(Ordering::Acquire)&&Instant::now()<until;
        if !current()||!archive.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-')) {
            return Err("Checksum check cancelled.");
        }
        let paths=directories::UserDirs::new().ok_or("Could not locate Downloads.")?;
        let download=paths.download_dir().ok_or("Could not locate Downloads.")?;
        let flags=OFlags::RDONLY|OFlags::NOFOLLOW|OFlags::CLOEXEC;
        let directory=fs::open(download,flags|OFlags::DIRECTORY,Mode::empty())
            .map_err(|_|"Could not open Downloads as a regular directory.")?;
        let open=|name:&str,limit:u64| {
            let f=fs::openat(&directory,name,flags|OFlags::NONBLOCK,Mode::empty())
                .map_err(|_|"Save the exact archive and SHA256SUMS from this release in Downloads.")?;
            let f=File::from(f);
            let stat=f.metadata().map_err(|_|"Could not confirm the local file.")?;
            if !stat.is_file()||stat.nlink()!=1||stat.len()==0||stat.len()>limit {
                return Err("The download is not a bounded regular file.");
            }
            Ok((f,stat))
        };
        let (mut sums,before_sums)=open("SHA256SUMS",CHECKSUM_LIMIT)?;
        let (mut asset,before_asset)=open(archive,ARCHIVE_LIMIT)?;
        let mut bytes=Vec::new();
        (&mut sums).take(CHECKSUM_LIMIT+1).read_to_end(&mut bytes)
            .map_err(|_|"Could not read SHA256SUMS.")?;
        let expected=expected_hash(&bytes,archive).ok_or("No single matching checksum in this release file.")?;
        let mut sha=Sha256::new();let mut buffer=[0u8;32*1024];let mut total=0u64;
        loop {
            if !current(){return Err("Checksum check cancelled or timed out.");}
            let n=asset.read(&mut buffer).map_err(|_|"Could not read the archive.")?;
            if n==0{break;}
            total+=n as u64;
            if total>ARCHIVE_LIMIT {return Err("The archive exceeds the check limit.");}
            sha.update(&buffer[..n]);
        }
        let unchanged=|a:&std::fs::Metadata,b:&std::fs::Metadata|a.dev()==b.dev()&&a.ino()==b.ino()&&a.len()==b.len()
            &&a.mtime()==b.mtime()&&a.mtime_nsec()==b.mtime_nsec()&&a.ctime()==b.ctime()&&a.ctime_nsec()==b.ctime_nsec();
        let (_,named_asset)=open(archive,ARCHIVE_LIMIT)?;
        let (_,named_sums)=open("SHA256SUMS",CHECKSUM_LIMIT)?;
        if !current()||total!=before_asset.len()||bytes.len() as u64!=before_sums.len()
            ||!unchanged(&before_asset,&named_asset)||!unchanged(&before_sums,&named_sums) {
            return Err("Downloads changed during the check. Try again.");
        }
        if <[u8;32]>::from(sha.finalize())!=expected {return Err("Checksum did not match. Do not extract this download.");}
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn same_name_replacement_at_delayed_open_never_dispatches() {
        use std::cell::Cell;
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().canonicalize().unwrap();
        let current=Cell::new((17,42));
        let held=current.get();
        let checked=|| (current.get()==held).then(||path.clone());
        let called=Cell::new(0);
        let open=|_|called.set(called.get()+1);
        current.set((17,43)); // same displayed path, different stage identity
        assert!(super::with_checked_directory(checked,open).is_none());
        current.set((18,42)); // same displayed path, different Downloads parent
        assert!(super::with_checked_directory(checked,open).is_none());
        assert_eq!(called.get(),0);
        current.set(held);
        assert!(super::with_checked_directory(checked,open).is_some());
        assert_eq!(called.get(),1);
    }

    #[test]
    fn release_checksum_requires_exact_unique_filename_and_bounded_strict_input() {
        let archive="PresSense-v0.2.0-linux-x64.tar.gz";
        let digest="12".repeat(32);
        let clean=format!("{digest}  BUILDINFO.txt\n{digest}  {archive}\n");
        assert_eq!(super::expected_hash(clean.as_bytes(),archive),Some([0x12;32]));
        for input in [clean.repeat(2),format!("{digest}  {archive}.bak"),format!("{digest}  ../{archive}"),
            format!("{digest}  {}",archive.to_uppercase()),clean.replace("12","xx"),"a".repeat(16*1024+1)] {
            assert!(super::expected_hash(input.as_bytes(),archive).is_none());
        }
    }
    use super::*;
    #[test]
    fn host_archive_names_and_manual_scope() {
        assert_eq!(canonical_archive(Target::AppleSilicon,"0.2.0-beta.2").as_deref(),
            Some("PresSense-v0.2.0-beta.2-macos-arm64.tar.gz"));
        assert_eq!(canonical_archive(Target::LinuxX64,"0.2.0").as_deref(),Some("PresSense-v0.2.0-linux-x64.tar.gz"));
        assert!(canonical_archive(Target::OtherMac,"0.2.0").is_none());
        assert!(canonical_archive(Target::OtherLinux,"0.2.0").is_none());
        assert!(canonical_archive(Target::AppleSilicon,"1/../../evil").is_none());
        assert!(steps(Target::LinuxX64,None).contains("update through that manager"));
                let mac=steps(Target::AppleSilicon,None);
        assert!(mac.find("Quit PresSense").unwrap() < mac.find("copy the previous PresSense.app").unwrap());
        assert!(mac.find("copy the previous PresSense.app").unwrap() < mac.find("choose Replace").unwrap());
        assert!(mac.contains("do not open both copies"));
    }
}
