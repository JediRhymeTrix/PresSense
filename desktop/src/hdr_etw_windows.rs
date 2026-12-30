//! Windows-only, opt-in mechanics. Never starts at module load. No file logger, global
//! singleton, title/process-path collection, policy decisions, or display operations.
use std::{ptr, io, sync::{Arc,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,SyncSender,TryRecvError}},thread::{self,JoinHandle}, time::{SystemTime,UNIX_EPOCH}};
use windows_sys::{core::GUID,Win32::{Foundation::GetLastError,System::{Com::CoCreateGuid,Diagnostics::Etw::*,RemoteDesktop::ProcessIdToSessionId}}};

const PROVIDER: GUID = GUID::from_u128(0xaa87dd56_ed85_4776_9af0_6eff9bdb9c53);
const LOST: GUID = GUID::from_u128(0x6a399ae0_4bc6_4de9_870b_3657f8947e7e);
const MAX_WORDS: usize = 1024;
const DEPTH: usize = 32;
// Absolute Windows FILETIME ticks. Reject future records and stale deliveries.
const MAX_AGE: u64 = 30_000_000;
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).ok()
      .and_then(|v| u64::try_from(v.as_nanos()/100).ok())
      .and_then(|v| v.checked_add(116444736000000000)).unwrap_or(0)
}
fn fresh(time:u64,at:u64)->bool {time != 0 && at.checked_sub(time).is_some_and(|age|age<=MAX_AGE)}
fn guid(a:&GUID,b:&GUID)->bool {a.data1==b.data1 && a.data2==b.data2 && a.data3==b.data3 && a.data4==b.data4}

pub struct Record<T> {pub pid:u32,pub filetime:u64,pub value:T}
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiveError { Lost, Closed }
struct Sink<T> { parse:fn(&[u16])->Option<T>, tx:SyncSender<Record<T>>, lost:Arc<AtomicBool>, session:u32, wake:Option<SyncSender<()>>, notify:Option<Arc<dyn Fn()+Send+Sync>> }

impl<T> Sink<T> {
    fn wake(&self){if let Some(w)=&self.wake {let _=w.try_send(());} if let Some(notify)=&self.notify {notify();}}
    fn lose(&self){if !self.lost.swap(true,Ordering::AcqRel){self.wake()}}
    fn ingest(&self, r:&EVENT_RECORD) {
        let h=&r.EventHeader;
        if guid(&h.ProviderId,&LOST) && matches!(h.EventDescriptor.Opcode,32..=34) {self.lose();return}
        if !guid(&h.ProviderId,&PROVIDER) || h.Flags & EVENT_HEADER_FLAG_STRING_ONLY as u16 ==0
           || h.EventDescriptor.Keyword != 1 || !(1..=4).contains(&h.EventDescriptor.Level)
           || h.ProcessId==0 || self.lost.load(Ordering::Acquire) {return}
        let len=usize::from(r.UserDataLength);
        if len<4 || len>2*MAX_WORDS || len%2!=0 || r.UserData.is_null() {return}
        // The OS owns the record and extended payloads during the callback only.
        if r.ExtendedData.is_null() || !(1..=16).contains(&r.ExtendedDataCount) {return}
        let xs=unsafe{std::slice::from_raw_parts(r.ExtendedData,r.ExtendedDataCount as usize)};
        let mut ids=xs.iter().filter(|x|x.ExtType==EVENT_HEADER_EXT_TYPE_TS_ID as u16);
        let Some(id)=ids.next() else{return};
        if ids.next().is_some() || id.DataSize!=4 || id.DataPtr==0 {return}
        let Ok(addr)=usize::try_from(id.DataPtr) else{return};
        if unsafe{ptr::read_unaligned(addr as *const u32)}!=self.session {return}
        let Ok(stamp)=u64::try_from(h.TimeStamp) else{return};
        if !fresh(stamp,now()){self.lose();return}
        let bytes=unsafe{std::slice::from_raw_parts(r.UserData.cast::<u8>(),len)};
        let mut scratch=[0u16;MAX_WORDS];
        let words=&mut scratch[..len/2];
        for (w,pair) in words.iter_mut().zip(bytes.chunks_exact(2)){*w=u16::from_le_bytes([pair[0],pair[1]])}
        if words.last()!=Some(&0) || words[..words.len()-1].contains(&0) {return}
        if let Some(value)=(self.parse)(words) {
            if self.tx.try_send(Record{pid:h.ProcessId,filetime:stamp,value}).is_err(){self.lose()}else{self.wake()}
        }
    }
}
unsafe extern "system" fn callback<T>(r:*mut EVENT_RECORD){
    let Some(rec)=(unsafe{r.as_ref()}) else{return};
    let Some(sink)=(unsafe{rec.UserContext.cast::<Sink<T>>().as_ref()}) else{return};
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(||sink.ingest(rec))).is_err(){sink.lose()}
}
#[repr(C)]
struct Properties {p:EVENT_TRACE_PROPERTIES,name:[u16;96]}
impl Properties {
    fn new()->Self {
        let mut x=Self{p:EVENT_TRACE_PROPERTIES::default(),name:[0;96]};
        x.p.Wnode.BufferSize=size_of::<Self>() as u32;
        x.p.Wnode.Flags=WNODE_FLAG_TRACED_GUID;
        x.p.Wnode.ClientContext=2; // system time (not CPU cycles)
        x.p.LoggerNameOffset=std::mem::offset_of!(Self,name) as u32;
        x.p.LogFileMode=EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING;
        x.p.BufferSize=16;x.p.MinimumBuffers=2;x.p.MaximumBuffers=4;x.p.FlushTimer=1;
        x
    }
}
// Registered only on a successful StartTrace. No lookup/adoption/stop by name.
struct Controller(CONTROLTRACE_HANDLE);
impl Drop for Controller { fn drop(&mut self){let mut p=Properties::new();unsafe{ControlTraceW(self.0,ptr::null(),&mut p.p,EVENT_TRACE_CONTROL_STOP)};} }
struct Consumer(PROCESSTRACE_HANDLE);
impl Drop for Consumer {fn drop(&mut self){unsafe{CloseTrace(self.0)};}}

fn code(e:u32)->io::Result<()> {if e==0{Ok(())}else{Err(io::Error::from_raw_os_error(e as i32))}}
pub struct EtwSubscription<T>{
    rx:Receiver<Record<T>>, lost:Arc<AtomicBool>, reader:Option<JoinHandle<()>>,
    consumer:Option<Consumer>, owner:Option<Controller>
}
impl<T:Send+'static> EtwSubscription<T>{
    pub fn start(parse:fn(&[u16])->Option<T>)->io::Result<Self>{
        Self::open(parse,None,None)
    }
    pub fn start_with_wake(parse:fn(&[u16])->Option<T>, wake:SyncSender<()>)->io::Result<Self>{ Self::open(parse,Some(wake),None) }
    pub fn start_with_notify(parse:fn(&[u16])->Option<T>, notify:Arc<dyn Fn()+Send+Sync>)->io::Result<Self>{
        Self::open(parse,None,Some(notify))
    }
    fn open(parse:fn(&[u16])->Option<T>,wake:Option<SyncSender<()>>,notify:Option<Arc<dyn Fn()+Send+Sync>>)->io::Result<Self>{
        let mut session=0;
        if unsafe{ProcessIdToSessionId(std::process::id(),&mut session)}==0{return Err(io::Error::last_os_error())}
        if session==0{return Err(io::Error::new(io::ErrorKind::PermissionDenied,"no interactive session"))}
        let mut id=GUID::default();
        let hr=unsafe{CoCreateGuid(&mut id)};
        if hr<0{return Err(io::Error::from_raw_os_error(hr))}
        let name:Vec<u16>=format!("PresSense-DV-{:08x}{:04x}{:04x}{:016x}",id.data1,id.data2,id.data3,u64::from_be_bytes(id.data4)).encode_utf16().chain(Some(0)).collect();
        let mut p=Properties::new();
        p.p.Wnode.Guid=id;
        let mut h=CONTROLTRACE_HANDLE{Value:0};
        code(unsafe{StartTraceW(&mut h,name.as_ptr(),&mut p.p)})?;
        let owner=Controller(h);
        let (tx,rx)=mpsc::sync_channel(DEPTH);
        let lost=Arc::new(AtomicBool::new(false));
        let sink=Sink{parse,tx,lost:lost.clone(),session,wake,notify};
        let (ready, opened)=mpsc::sync_channel(1);
        let reader=thread::Builder::new().name("dv-events".into()).spawn(move|| {
            let mut sink=Box::new(sink);
            let mut name=name;
            let mut log=EVENT_TRACE_LOGFILEW::default();
            log.LoggerName=name.as_mut_ptr();
            log.Anonymous1.ProcessTraceMode=PROCESS_TRACE_MODE_EVENT_RECORD|PROCESS_TRACE_MODE_REAL_TIME;
            log.Anonymous2.EventRecordCallback=Some(callback::<T>);
            log.Context=(&mut *sink as *mut Sink<T>).cast();
            let c=unsafe{OpenTraceW(&mut log)};
            if c.Value==usize::MAX as u64 {let _=ready.send(Err(io::Error::from_raw_os_error(unsafe{GetLastError()} as i32)));return}
            if ready.send(Ok(Consumer(c))).is_err(){return}
            // Parent owns c after successful handoff and closes it before joining this thread.
            unsafe{ProcessTrace(&c,1,ptr::null(),ptr::null())};
            sink.lose();
        })?;
        let consumer=opened.recv().map_err(|_|io::Error::other("reader exited"))??;
        let sub=Self{rx,lost,reader:Some(reader),consumer:Some(consumer),owner:Some(owner)};
        let mut opts=ENABLE_TRACE_PARAMETERS::default();
        opts.Version=ENABLE_TRACE_PARAMETERS_VERSION_2;
        opts.EnableProperty=EVENT_ENABLE_PROPERTY_TS_ID | EVENT_ENABLE_PROPERTY_IGNORE_KEYWORD_0;
        code(unsafe{EnableTraceEx2(h,&PROVIDER,EVENT_CONTROL_CODE_ENABLE_PROVIDER,4,1,1,1000,&opts)})?;
        Ok(sub)
    }
    pub fn loss_flag(&self) -> Arc<AtomicBool> { self.lost.clone() }

    /// Nonblocking. Loss invalidates the entire generation, including queued evidence.
    pub fn try_receive(&self)->Result<Option<Record<T>>,ReceiveError>{
        let v=self.rx.try_recv();
        if self.lost.load(Ordering::Acquire){return Err(ReceiveError::Lost)}
        match v{Ok(e) if fresh(e.filetime,now())=>Ok(Some(e)),Ok(_)=>{self.lost.store(true,Ordering::Release);Err(ReceiveError::Lost)},Err(TryRecvError::Empty)=>Ok(None),Err(TryRecvError::Disconnected)=>Err(ReceiveError::Closed)}
    }
}
impl<T> Drop for EtwSubscription<T>{
    fn drop(&mut self){drop(self.consumer.take());drop(self.owner.take());if let Some(t)=self.reader.take(){let _=t.join();}}
}

#[cfg(test)]
mod tests{
 use super::*;
 fn parse(w:&[u16])->Option<u8>{(w==[65,0]).then_some(9)}
 fn sink(depth:usize)->(Sink<u8>,Receiver<Record<u8>>,Receiver<()>) {
    let(tx,rx)=mpsc::sync_channel(depth);let(wake,w)=mpsc::sync_channel(1);
    (Sink{parse,tx,lost:Arc::new(AtomicBool::new(false)),session:7,wake:Some(wake),notify:None},rx,w)
 }
 // Fabricated callback record and backing buffers, valid only during f. No ETW calls.
 fn fixture(mut f:impl FnMut(&mut EVENT_RECORD)){
    let mut r=EVENT_RECORD::default();
    let mut session=7u32;let mut ext=EVENT_HEADER_EXTENDED_DATA_ITEM::default();
    ext.ExtType=EVENT_HEADER_EXT_TYPE_TS_ID as u16;ext.DataSize=4;ext.DataPtr=(&mut session as *mut u32) as usize as u64;
    r.ExtendedDataCount=1;r.ExtendedData=&mut ext;r.EventHeader.ProviderId=PROVIDER;
    r.EventHeader.Flags=EVENT_HEADER_FLAG_STRING_ONLY as u16;r.EventHeader.EventDescriptor.Level=4;
    r.EventHeader.EventDescriptor.Keyword=1;r.EventHeader.ProcessId=345;r.EventHeader.TimeStamp=now() as i64;
    let mut bytes=[0u8,65,0,0,0];r.UserData=bytes[1..].as_mut_ptr().cast();r.UserDataLength=4;
    f(&mut r);
 }
 #[test]
 fn hdr_documented_frame_reaches_only_the_local_dolby_receiver() {
    use crate::hdr_etw_fixture::{parse_signal, Signal};
    let (tx, rx) = mpsc::sync_channel(2);
    let sink = Sink { parse: parse_signal, tx, lost: Arc::new(AtomicBool::new(false)),
        session: 7, wake: None, notify: None };
    for (text, expected) in [
        ("[RendererEffect.cpp:323] CRendererEffect::InitDoviComponents: InitDoviComponents", Signal::Initialize),
        ("[RendererEffect.cpp:1081] CRendererEffect::SetOutputType: API End SetOutputType", Signal::OutputReady),
        ("[RendererEffect.cpp:1580] CRendererEffect::ProcessInput: displayMode=0", Signal::Heartbeat),
    ] {
      fixture(|event| {
        let mut words = text.encode_utf16().chain([0]).collect::<Vec<_>>();
        event.UserData = words.as_mut_ptr().cast();
        event.UserDataLength = (words.len() * 2) as u16;
        event.EventHeader.ProviderId = GUID::default();
        sink.ingest(event);
        assert!(rx.try_recv().is_err());
        event.EventHeader.ProviderId = PROVIDER;
        sink.ingest(event);
        let packet = rx.try_recv().unwrap();
        assert_eq!((packet.pid, &packet.value), (345, &expected));
      });
    }
    for text in ["[RendererEffect.cpp:1081] CRendererEffect::SetOutputType: API Begin SetOutputType",
                 "[RendererEffect.cpp:323] CRendererEffect::InitDoviComponents: InitDoviComponents failed"] {
        fixture(|event| {
            let mut words = text.encode_utf16().chain([0]).collect::<Vec<_>>();
            event.UserData = words.as_mut_ptr().cast();
            event.UserDataLength = (words.len() * 2) as u16;
            sink.ingest(event);
            assert!(rx.try_recv().is_err());
        });
    }
 }
 #[test] fn bounded_unaligned_record_is_typed_and_notifies(){
    let(s,rx,w)=sink(1);fixture(|r|s.ingest(r));w.try_recv().unwrap();
    let e=rx.try_recv().unwrap();assert_eq!((e.pid,e.value),(345,9));assert!(fresh(e.filetime,now()));
 }
 #[test] fn rejected_provider_keyword_level_flag_pid_and_payload(){
    let(s,rx,_)=sink(9);
    for kind in 0..10 {fixture(|r|{match kind{
        0=>r.EventHeader.ProviderId=GUID::default(),1=>r.EventHeader.EventDescriptor.Keyword=0,
        2=>r.EventHeader.EventDescriptor.Keyword=0x10001,3=>r.EventHeader.EventDescriptor.Level=5,
        4=>r.EventHeader.Flags=0,5=>r.EventHeader.ProcessId=0,6=>r.UserDataLength=3,
        7=>r.UserDataLength=(MAX_WORDS*2+2) as u16,8=>r.UserData=ptr::null_mut(),_=>unsafe{*(r.UserData as *mut u8).add(2)=65}
    };s.ingest(r)})}
    assert!(rx.try_recv().is_err());
 }
 #[test] fn absent_ambiguous_or_foreign_os_session_is_never_accepted(){
    let(s,rx,_)=sink(9);for kind in 0..5{fixture(|r|{
       let mut items=[unsafe{*r.ExtendedData};2];let id=8u32;
       match kind {0=>r.ExtendedDataCount=0,1=>items[0].DataSize=8,2=>items[0].ExtType=0,3=>items[0].DataPtr=(&id as *const u32) as usize as u64,_=>r.ExtendedDataCount=2};
       r.ExtendedData=items.as_mut_ptr();s.ingest(r)
    })}assert!(rx.try_recv().is_err());
 }
 #[test] fn queue_exhaustion_latches_loss_before_consumption(){
    let(s,rx,w)=sink(1);fixture(|r|s.ingest(r));fixture(|r|s.ingest(r));
    assert!(w.try_recv().is_ok());let fake=EtwSubscription{rx,lost:s.lost.clone(),reader:None,consumer:None,owner:None};
    assert_eq!(fake.try_receive().err(),Some(ReceiveError::Lost));assert_eq!(fake.try_receive().err(),Some(ReceiveError::Lost));
 }
 #[test] fn stale_or_future_origin_and_kernel_loss_disqualify_generation(){
    for kind in 0..3{let(s,rx,w)=sink(1);fixture(|r|{match kind{
       0=>r.EventHeader.TimeStamp=(now()-MAX_AGE-1) as i64,1=>r.EventHeader.TimeStamp=(now()+MAX_AGE) as i64,
       _=>{r.EventHeader.ProviderId=LOST;r.EventHeader.EventDescriptor.Opcode=33}
    };s.ingest(r)});assert!(s.lost.load(Ordering::Acquire));assert!(rx.try_recv().is_err());assert!(w.try_recv().is_ok());}
 }
 #[test] fn stale_queue_or_disconnected_not_delivered(){
    let(s,rx,_)=sink(1);s.tx.try_send(Record{pid:345,filetime:1,value:9}).unwrap();
    let sub=EtwSubscription{rx,lost:s.lost.clone(),reader:None,consumer:None,owner:None};assert_eq!(sub.try_receive().err(),Some(ReceiveError::Lost));
    let(s,rx,_)=sink(1);drop(s);let sub=EtwSubscription{rx,lost:Arc::new(AtomicBool::new(false)),reader:None,consumer:None,owner:None};
    assert_eq!(sub.try_receive().err(),Some(ReceiveError::Closed));
 }
 #[test] fn configured_real_time_only_with_bounded_buffers_and_no_etl(){
    let x=Properties::new();assert_eq!(x.p.LogFileNameOffset,0);assert_eq!(x.p.LogFileMode,EVENT_TRACE_REAL_TIME_MODE|EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING);
    assert_eq!(x.p.MaximumFileSize,0);assert_eq!((x.p.MinimumBuffers,x.p.MaximumBuffers),(2,4));assert_eq!(x.p.LoggerNameOffset as usize,std::mem::offset_of!(Properties,name));
 }
}
