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
                let result = if now >= job.until {
                    Err(Fault::Timeout)
                } else {
                    state.apply(&job.request, now, active(), power)
                };
                if job.reply.send(result).is_err() && job.request.command == Command::Acquire {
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
                };
                let channel = if timed { &lease } else { &tx };
                channel.try_send(pending).map_err(|_| Fault::Conflict)?;
                if !timed {
                    route.post_tray_wake("local control");
                    ctx.request_repaint()
                }
                done.recv_timeout(Duration::from_secs(3))
                    .unwrap_or(Err(Fault::Unknown))
            })();
            if pipe.send(&answer).is_ok() {
                let _ = pipe.read::<bool>(300);
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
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
