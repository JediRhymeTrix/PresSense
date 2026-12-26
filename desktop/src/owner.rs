use crate::control::{pipe::Pipe, Answer, Command, Fault, Request};
use serde_json::json;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

pub struct Pending {
    pub request: Request,
    pub reply: mpsc::SyncSender<Answer>,
    pub until: Instant,
    pub cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    delivered: mpsc::Receiver<bool>,
}
impl Pending {
    pub fn expired(&self) -> bool {
        Instant::now() >= self.until || self.cancelled.load(std::sync::atomic::Ordering::Acquire)
    }
}
#[cfg(test)]
pub fn active() -> bool {
    true
}
#[cfg(test)]
fn power(_: bool) -> bool {
    true
}
#[cfg(not(test))]
pub fn active() -> bool {
    unsafe { crate::control::pipe::ps_local_session() }
}
#[cfg(not(test))]
fn power(on: bool) -> bool {
    unsafe { crate::control::pipe::ps_display_request(on) }
}

#[derive(Default)]
struct Lease(Option<(String, Instant)>);
impl Lease {
    fn expire(&mut self, now: Instant, local: bool, set: impl Fn(bool) -> bool) {
        if self
            .0
            .as_ref()
            .is_some_and(|(_, until)| !local || now >= *until)
        {
            set(false);
            self.0 = None;
        }
    }
    fn apply(
        &mut self,
        request: &Request,
        now: Instant,
        local: bool,
        set: impl Fn(bool) -> bool,
    ) -> Answer {
        request.validate()?;
        self.expire(now, local, &set);
        match request.command {
            Command::Acquire => {
                if !local {
                    return Err(Fault::Denied);
                }
                if self.0.is_some() {
                    return Err(Fault::Conflict);
                }
                let mut nonce = [0u8; 16];
                getrandom::getrandom(&mut nonce).map_err(|_| Fault::Internal)?;
                let id = hex::encode(nonce);
                let seconds = request.seconds.ok_or(Fault::Invalid)?;
                if !set(true) {
                    return Err(Fault::Unavailable);
                }
                self.0 = Some((id.clone(), now + Duration::from_secs(seconds.into())));
                Ok(json!({"lease":id,"requested":true,"seconds":seconds}))
            }
            Command::Release => {
                if self.0.as_ref().map(|(id, _)| id) != request.lease.as_ref() {
                    return Err(Fault::Conflict);
                }
                set(false);
                self.0 = None;
                Ok(json!({"requested":false}))
            }
            Command::Awake => Ok(
                json!({"requested":self.0.is_some(),"remaining_ms":self.0.as_ref().map(|(_,until)|until.saturating_duration_since(now).as_millis()).unwrap_or(0)}),
            ),
            _ => Err(Fault::Unsupported),
        }
    }
}

fn lease_worker(rx: mpsc::Receiver<Pending>) {
    let mut state = Lease::default();
    loop {
        let wait = state.0.as_ref().map(|(_, until)| {
            until
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(500))
        });
        let next = match wait {
            Some(limit) => rx.recv_timeout(limit),
            None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        match next {
            Ok(job) => {
                let now = Instant::now();
                let result = if now >= job.until
                    || job.cancelled.load(std::sync::atomic::Ordering::Acquire)
                {
                    Err(Fault::Timeout)
                } else {
                    state.apply(&job.request, now, active(), power)
                };
                // Only this worker changes the lease. A failed second acquire must
                // never release a previous caller's successful request.
                let created = result.is_ok() && job.request.command == Command::Acquire;
                let sent = job.reply.send(result).is_ok();
                if created
                    && (!sent || job.delivered.recv_timeout(Duration::from_millis(450)) != Ok(true))
                {
                    state.expire(now, false, power);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => state.expire(Instant::now(), active(), power),
            Err(_) => {
                state.expire(Instant::now(), false, power);
                break;
            }
        }
    }
}

pub fn start(
    ctx: eframe::egui::Context,
    route: crate::platform::WindowRoute,
) -> mpsc::Receiver<Pending> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let Ok(pipe) = Pipe::open(true) else { return };
        let (lease, work) = mpsc::sync_channel(1);
        std::thread::spawn(move || lease_worker(work));
        loop {
            if !pipe.accept() {
                continue;
            }
            let Ok(request) = pipe.read::<Request>(500) else {
                continue;
            };
            let (ack, delivered) = mpsc::sync_channel(1);
            let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let answer = (|| {
                request.validate()?;
                let timed = matches!(
                    request.command,
                    Command::Acquire | Command::Release | Command::Awake
                );
                let (reply, done) = mpsc::sync_channel(1);
                let until = Instant::now() + Duration::from_secs(2);
                let pending = Pending {
                    request,
                    reply,
                    until,
                    delivered,
                    cancelled: cancelled.clone(),
                };
                let channel = if timed { &lease } else { &tx };
                channel.try_send(pending).map_err(|_| Fault::Conflict)?;
                if !timed {
                    route.post_tray_wake("local control");
                    ctx.request_repaint()
                }
                loop {
                    match done.recv_timeout(Duration::from_millis(40)) {
                        Ok(result) => return result,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Fault::Unknown),
                        Err(_)
                            if !pipe.connected()
                                || Instant::now() >= until + Duration::from_millis(500) =>
                        {
                            cancelled.store(true, std::sync::atomic::Ordering::Release);
                            return Err(Fault::Unknown);
                        }
                        _ => {}
                    }
                }
            })();
            let received = pipe.send(&answer).is_ok() && pipe.read::<bool>(300) == Ok(true);
            let _ = ack.send(received);
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acquire_needs_ack_and_rejected_acquire_cannot_cancel_another() {
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || lease_worker(rx));
        let call = |command, ack| {
            let mut request = Request::new(command);
            if command == Command::Acquire {
                request.seconds = Some(20)
            }
            let (reply, done) = mpsc::sync_channel(1);
            let (confirm, delivered) = mpsc::sync_channel(1);
            tx.send(Pending {
                request,
                reply,
                until: Instant::now() + Duration::from_secs(1),
                cancelled: Default::default(),
                delivered,
            })
            .unwrap();
            let result = done.recv_timeout(Duration::from_secs(1)).unwrap();
            let _ = confirm.send(ack);
            result
        };
        call(Command::Acquire, false).unwrap();
        assert_eq!(call(Command::Awake, true).unwrap()["requested"], false);
        call(Command::Acquire, true).unwrap();
        assert_eq!(call(Command::Acquire, false), Err(Fault::Conflict));
        assert_eq!(call(Command::Awake, true).unwrap()["requested"], true);
        drop(tx);
        worker.join().unwrap();
    }
    #[test]
    fn lease_is_bounded_exclusive_and_does_not_touch_monitor() {
        let mut state = Lease::default();
        let now = Instant::now();
        let calls = std::cell::RefCell::new(Vec::new());
        let set = |on| {
            calls.borrow_mut().push(on);
            true
        };
        let mut req = Request::new(Command::Acquire);
        req.seconds = Some(901);
        assert_eq!(state.apply(&req, now, true, set), Err(Fault::Invalid));
        req.seconds = Some(2);
        assert_eq!(state.apply(&req, now, false, set), Err(Fault::Denied));
        assert_eq!(
            state.apply(&req, now, true, |_| false),
            Err(Fault::Unavailable)
        );
        let ok = state.apply(&req, now, true, set).unwrap();
        assert_eq!(state.apply(&req, now, true, set), Err(Fault::Conflict));
        let mut release = Request::new(Command::Release);
        release.lease = Some("a".repeat(32));
        assert_eq!(state.apply(&release, now, true, set), Err(Fault::Conflict));
        release.lease = Some(ok["lease"].as_str().unwrap().into());
        state.apply(&release, now, true, set).unwrap();
        state.apply(&req, now, true, set).unwrap();
        assert_eq!(state.apply(&release, now, true, set), Err(Fault::Conflict));
        state.expire(now + Duration::from_secs(2), true, set);
        state.apply(&req, now, true, set).unwrap();
        state.expire(now, false, set);
        assert_eq!(*calls.borrow(), [true, false, true, false, true, false]);
    }
}

pub(crate) fn enqueue(work: impl FnOnce() + Send + 'static) -> Result<(), Fault> {
    type Work = Box<dyn FnOnce() + Send>;
    static QUEUE: std::sync::OnceLock<mpsc::SyncSender<Work>> = std::sync::OnceLock::new();
    QUEUE
        .get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<Work>(1);
            std::thread::spawn(move || {
                for run in rx {
                    run()
                }
            });
            tx
        })
        .try_send(Box::new(work))
        .map_err(|_| Fault::Conflict)
}

// One desktop owns all display reads. A stalled worker retains the gate until
// the child is reaped, including after the requesting view has timed out.
pub(crate) static DISPLAY_READ: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn run_bounded(
    command: &mut std::process::Command,
    until: Instant,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<std::process::Output, String> {
    use std::{io::Read, process::Stdio, time::Duration};
    const LIMIT: u64 = 1024 * 1024;
    let _display = if matches!(command.get_args().next().and_then(|v|v.to_str()),
        Some("monitors" | "monitor-timings" | "display-plan")) {
        Some(DISPLAY_READ.try_lock().map_err(|_| "display busy")?)
    } else { None };
    if Instant::now() >= until || cancelled.load(std::sync::atomic::Ordering::Acquire) {
        return Err("timeout".into());
    }
    let mut child = command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "launch")?;
    let stdout = child.stdout.take().ok_or("stdout")?;
    let (send, recv) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = send.send(result);
    });
    loop {
        if Instant::now() >= until || cancelled.load(std::sync::atomic::Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("timeout".into());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = recv
                    .recv_timeout(until.saturating_duration_since(Instant::now()))
                    .map_err(|_| "timeout")?
                    .map_err(|_| "read")?;
                if !status.success() || bytes.len() > LIMIT as usize {
                    return Err("invalid output".into());
                }
                return Ok(std::process::Output {
                    status,
                    stdout: bytes,
                    stderr: Vec::new(),
                });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("wait".into());
            }
        }
    }
}

#[test]
fn read_deadline_and_cancel_stop_a_pending_child() {
    use std::sync::atomic::Ordering;
    const WAIT: &str = "PRESSENSE_TEST_CONTROL_DELAY";
    if std::env::var_os(WAIT).is_some() {
        std::thread::sleep(Duration::from_secs(8));
        return;
    }
    for cancel in [false, true] {
        let (reply, _) = mpsc::sync_channel(1);
        let (_, delivered) = mpsc::sync_channel(1);
        let start = Instant::now();
        let job = Pending {
            request: Request::new(Command::Replay),
            reply,
            delivered,
            cancelled: Default::default(),
            until: start
                + if cancel {
                    Duration::from_secs(6)
                } else {
                    Duration::from_millis(100)
                },
        };
        let flag = job.cancelled.clone();
        let signal = std::thread::spawn(move || {
            if cancel {
                std::thread::sleep(Duration::from_millis(100));
                flag.store(true, Ordering::Release)
            }
        });
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.env(WAIT, "1").args([
            "--exact",
            "owner::read_deadline_and_cancel_stop_a_pending_child",
        ]);
        assert_eq!(
            run_bounded(&mut cmd, job.until, &job.cancelled).unwrap_err(),
            "timeout"
        );
        signal.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

#[cfg(test)]
pub fn status_fixture() -> (Pending, mpsc::Receiver<Answer>) {
    let (reply, done) = mpsc::sync_channel(1);
    let (_, delivered) = mpsc::sync_channel(1);
    (
        Pending {
            request: Request::new(Command::Monitor),
            reply,
            delivered,
            until: Instant::now() + Duration::from_secs(1),
            cancelled: Default::default(),
        },
        done,
    )
}
