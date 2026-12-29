//! Inert owner-side close contract for a transient Settings window.
//! Transport must supply the exact active generation and actual process reap.
#![allow(dead_code)]
use std::{io::{self, Read, Write}, time::{Duration, Instant}};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Token { pub generation: u64, pub order: u64 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gate { Ready, WaitingForSave, SaveFailed, SetupBusy }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Response { Hold, Close, Deny, Release }

pub(crate) const CLOSE_TAG: u8 = b'C';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Packet { Ask(Token), Leaving(Token) }

impl Packet {
    pub(crate) fn write(self, mut out: impl Write) -> io::Result<()> {
        let (code, token) = match self { Self::Ask(token) => (1, token), Self::Leaving(token) => (2, token) };
        let mut bytes = [0; 18];
        bytes[..2].copy_from_slice(&[CLOSE_TAG, code]);
        bytes[2..10].copy_from_slice(&token.generation.to_le_bytes());
        bytes[10..].copy_from_slice(&token.order.to_le_bytes());
        out.write_all(&bytes)
    }

    pub(crate) fn read(mut bytes: impl Read, expected: u64) -> io::Result<Self> {
        let mut frame = [0; 18];
        bytes.read_exact(&mut frame)?;
        if frame[0] != CLOSE_TAG { return Err(io::ErrorKind::InvalidData.into()); }
        let generation = u64::from_le_bytes(frame[2..10].try_into().unwrap());
        let order = u64::from_le_bytes(frame[10..].try_into().unwrap());
        if generation != expected || generation == 0 || order == 0 { return Err(io::ErrorKind::InvalidData.into()); }
        let token = Token { generation, order };
        match frame[1] {
            1 => Ok(Self::Ask(token)), 2 => Ok(Self::Leaving(token)), _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }
}

pub(crate) fn write_reply(mut out: impl Write, token: Token, response: Response) -> io::Result<()> {
    // Owner frames reserve epoch zero for control. Unlike telemetry, a
    // Close reply must still reach a live exact child that just lost focus.
    let mut bytes = [0; 25];
    bytes[..8].copy_from_slice(&token.generation.to_le_bytes());
    bytes[16..24].copy_from_slice(&token.order.to_le_bytes());
    bytes[24] = match response { Response::Hold => 1, Response::Close => 2, Response::Deny => 3, Response::Release => 4 };
    out.write_all(&bytes)
}

pub(crate) fn read_reply(mut input: impl Read, generation: u64) -> io::Result<(Token, Response)> {
    let mut bytes = [0; 9];
    input.read_exact(&mut bytes)?;
    let order = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    if order == 0 || generation == 0 { return Err(io::ErrorKind::InvalidData.into()); }
    let response = match bytes[8] {
        1 => Response::Hold, 2 => Response::Close, 3 => Response::Deny, 4 => Response::Release,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    Ok((Token { generation, order }, response))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gone { Ignore, KeepOwner, Reopen, Quit }

#[derive(Default)]
pub(crate) struct CloseFlow {
    generation: u64,
    highest: u64,
    explicit_quit: Option<Token>,
    pending: Option<(Token, Instant)>,
    permitted: Option<(Token, Instant)>,
    acknowledged: Option<Instant>,
}

impl CloseFlow {
    pub(crate) fn new(generation: u64) -> Self { Self { generation, ..Self::default() } }

    pub(crate) fn request(&mut self, token: Token, now: Instant) -> bool {
        if self.permitted.is_some_and(|(_, until)| now >= until) && !self.departing(now) {
            self.permitted = None;
            self.acknowledged = None;
        }
        if self.generation == 0 || token.generation != self.generation || token.order <= self.highest
            || self.pending.is_some() || self.permitted.is_some() {
            return false;
        }
        self.highest = token.order;
        self.explicit_quit = None;
        self.pending = Some((token, now + Duration::from_secs(3)));
        true
    }

    pub(crate) fn request_explicit_quit(&mut self, token: Token, now: Instant, cancel_start: impl FnOnce()) -> bool {
        if !self.request(token, now) { return false; }
        self.explicit_quit = Some(token);
        cancel_start();
        true
    }

    pub(crate) fn explicit_quit(&self) -> Option<Token> { self.explicit_quit }

    pub(crate) fn advance(&mut self, now: Instant, gate: Gate) -> Option<(Token, Response)> {
        let (token, until) = self.pending?;
        let result = match gate {
            Gate::Ready if now < until => Response::Close,
            Gate::WaitingForSave if now < until => Response::Hold,
            _ => Response::Deny,
        };
        if result != Response::Hold { self.pending = None; }
        if result == Response::Deny { self.explicit_quit = None; }
        if result == Response::Close { self.permitted = Some((token, now + Duration::from_secs(3))); }
        Some((token, result))
    }

    pub(crate) fn acknowledged_close(&mut self, token: Token, now: Instant, gate: Gate, live: bool) -> bool {
        if gate != Gate::Ready || !live { return false; }
        let exact = self.permitted.is_some_and(|(expected, until)| expected == token && now < until);
        if exact {
            self.acknowledged = Some(now + Duration::from_secs(4));
        }
        exact
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.pending.map(|(_, until)| until).or_else(|| self.explicit_permit_deadline())
    }

    fn explicit_permit_deadline(&self) -> Option<Instant> {
        let quit = self.explicit_quit?;
        if self.acknowledged.is_some() { return None; }
        self.permitted.filter(|(token, _)| *token == quit).map(|(_, until)| until)
    }

    pub(crate) fn expire_explicit_permit(&mut self, now: Instant) -> Option<Token> {
        let token = self.explicit_quit?;
        if now < self.explicit_permit_deadline()? { return None; }
        self.revoke_close();
        Some(token)
    }

    pub(crate) fn blocks_new_work(&self, now: Instant) -> bool {
        self.pending.is_some_and(|(_, until)| now < until)
            || self.permitted.is_some_and(|(_, until)| now < until)
            || self.departing(now)
    }

    pub(crate) fn natural_exit_until(&self, now: Instant, released: u64) -> Option<Instant> {
        let token = self.permitted?.0;
        self.acknowledged.filter(|until| *until > now && released == token.order)
    }

    pub(crate) fn revoke_close(&mut self) {
        self.explicit_quit = None;
        self.pending = None;
        self.permitted = None;
        self.acknowledged = None;
    }

    pub(crate) fn waiting_for_release(&self, now: Instant, observed: u64) -> bool {
        self.departing(now) && self.permitted.is_some_and(|(token, _)| token.order != observed)
    }

    pub(crate) fn departing(&self, now: Instant) -> bool {
        self.acknowledged.is_some_and(|until| now < until)
    }

    pub(crate) fn reaped(&mut self, actual_generation: u64, actual_tray: bool, now: Instant, released_order: Option<u64>) -> Gone {
        if self.generation == 0 || actual_generation != self.generation { return Gone::Ignore; }
        let orderly = self.departing(now)
            && self.permitted.is_some_and(|(token, _)| Some(token.order) == released_order);
        let explicit = self.explicit_quit.is_some_and(|quit|
            self.permitted.is_some_and(|(token, _)| token == quit));
        *self = Self::default();
        if actual_tray && !(orderly && explicit) { Gone::KeepOwner }
        else if orderly { Gone::Quit }
        else { Gone::Reopen }
    }
}

impl super::Desktop {
    pub(super) fn follow_reaped_settings(&mut self, gone: Gone, ctx: &eframe::egui::Context) {
        match gone {
            Gone::Ignore | Gone::KeepOwner => {}
            Gone::Reopen if !self.closing => {
                self.pending_tray_reopen = true;
                self.notice = "Settings closed unexpectedly. Reopening it without stopping monitoring.".into();
                self.worker_context(ctx).request_repaint();
            }
            Gone::Reopen => {}
            Gone::Quit if !self.closing => {
                // Same production close guard, monitor retirement, OLED
                // restoration and fail-closed timeout as an ordinary tray Quit.
                let _ = self.action_tx.send(crate::platform::Action::RendererQuitWithoutTray);
                self.worker_context(ctx).request_repaint();
            }
            Gone::Quit => {}
        }
    }
}

#[cfg(test)]
#[test]
fn reaped_no_tray_close_preserves_owner_on_crash_save_failure_and_pending_display_restore() {
    use super::{native::Paths, Desktop};
    let now = Instant::now();
    let seq = |order| Token { generation: 9, order };
    let mut flow = CloseFlow::new(9);
    assert!(flow.request(seq(1), now));
    assert_eq!(flow.advance(now, Gate::WaitingForSave), Some((seq(1), Response::Hold)));
    assert_eq!(flow.advance(now + Duration::from_secs(3), Gate::WaitingForSave), Some((seq(1), Response::Deny)));
    assert!(!flow.acknowledged_close(seq(1), now, Gate::Ready, true));
    assert!(flow.request(seq(2), now));
    assert_eq!(flow.advance(now, Gate::SaveFailed), Some((seq(2), Response::Deny)));
    assert_eq!(flow.reaped(8, false, now, None), Gone::Ignore);
    assert_eq!(flow.reaped(9, false, now, Some(3)), Gone::Reopen);

    let mut flow = CloseFlow::new(9);
    assert!(flow.request(seq(3), now));
    assert_eq!(flow.advance(now, Gate::Ready), Some((seq(3), Response::Close)));
    assert!(!flow.acknowledged_close(seq(2), now, Gate::Ready, true));
    assert!(flow.acknowledged_close(seq(3), now, Gate::Ready, true));
    assert_eq!(flow.reaped(8, false, now, None), Gone::Ignore);
    assert_eq!(flow.reaped(9, false, now, Some(3)), Gone::Quit);
    assert_eq!(flow.reaped(9, false, now, Some(3)), Gone::Ignore);

    let root = tempfile::tempdir().unwrap();
    let paths = Paths::new("inert".into(), root.path().into(), true);
    let ctx = eframe::egui::Context::default();
    let mut app = Desktop::new_inner(&ctx, paths, std::path::PathBuf::new(), false, false, true);
    app.hidden = true;
    app.follow_reaped_settings(Gone::Reopen, &ctx);
    assert!(app.pending_tray_reopen && !app.closing);
    app.pending_tray_reopen = false;
    let (_keep_busy, busy) = std::sync::mpsc::channel();
    app.input_task = Some(busy);
    app.follow_reaped_settings(Gone::Quit, &ctx);
    app.drain_tray(&ctx, false);
    assert!(app.closing && app.input_task.is_some());
    app.advance_dormant_quit(&ctx, now);
    assert!(!app.resident_exit_ready);
    app.advance_dormant_quit(&ctx, now + Duration::from_secs(3));
    assert!(!app.closing && !app.resident_exit_ready && app.pending_tray_reopen && app.input_task.is_some());
}

#[cfg(test)]
#[test]
fn close_protocol_rejects_wrong_generation_truncation_and_unconfirmed_exit() {
    let token = Token { generation: 19, order: 3 };
    let ask = Packet::Ask(token);
    let mut bytes = Vec::new();
    ask.write(&mut bytes).unwrap();
    assert_eq!(Packet::read(bytes.as_slice(), 19).unwrap(), ask);
    assert!(Packet::read(bytes.as_slice(), 20).is_err());
    assert!(Packet::read(&bytes[..17], 19).is_err());
    assert_eq!(bytes.len(), 18);
    let mut reply = Vec::new();
    write_reply(&mut reply, token, Response::Close).unwrap();
    assert_eq!(reply[8..16], [0; 8]);
    assert_eq!(read_reply(&reply[16..], 19).unwrap(), (token, Response::Close));
    let now = Instant::now();
    let mut flow = CloseFlow::new(19);
    assert!(flow.request(token, now));
    assert_eq!(flow.advance(now, Gate::Ready), Some((token, Response::Close)));
    assert!(!flow.acknowledged_close(token, now + Duration::from_secs(4), Gate::Ready, true));
    assert!(!flow.acknowledged_close(token, now, Gate::SetupBusy, true));
    assert!(!flow.acknowledged_close(token, now, Gate::Ready, false));
    assert_eq!(flow.reaped(19, false, now, None), Gone::Reopen, "permit without valid leaving receipt is not Quit");
    let mut flow = CloseFlow::new(19);
    assert!(flow.request(token, now));
    let _ = flow.advance(now, Gate::Ready);
    assert!(flow.acknowledged_close(token, now, Gate::Ready, true));
    assert!(!flow.departing(now + Duration::from_secs(5)));
    assert_eq!(flow.reaped(19, false, now + Duration::from_secs(5), Some(token.order)), Gone::Reopen,
        "a very late crash must not be interpreted as an earlier Quit");
}

#[cfg(test)]
#[test]
fn unconfirmed_release_cannot_quit_and_late_maintenance_reopens() {
    use super::{Desktop, native::Paths};
    let now = Instant::now();
    let token = Token { generation: 15, order: 2 };
    let mut flow = CloseFlow::new(15);
    assert!(flow.request(token, now));
    let _ = flow.advance(now, Gate::Ready);
    assert!(flow.acknowledged_close(token, now, Gate::Ready, true));
    assert_eq!(flow.reaped(15, false, now, None), Gone::Reopen);
    let root = tempfile::tempdir().unwrap();
    let paths = Paths::new("inert".into(), root.path().into(), true);
    let ctx = eframe::egui::Context::default();
    let mut app = Desktop::new_inner(&ctx, paths, std::path::PathBuf::new(), false, false, true);
    app.hidden = true;
    use std::sync::{Arc, atomic::{AtomicBool, AtomicUsize}};
    app.tray_probe = Some(super::TrayProbe { stage: 7, entered: None, native_entered: None,
        published_stage: Arc::new(AtomicUsize::new(7)), camera: false, paused: false,
        result: Arc::new(AtomicBool::new(false)), visible_quit: false,
        renderer_sessions_closed: Arc::new(AtomicUsize::new(0)) });
    app.follow_reaped_settings(Gone::Quit, &ctx);
    app.drain_tray(&ctx, false);
    assert!(app.pending_tray_reopen && !app.closing && !app.resident_exit_ready);
}

#[cfg(test)]
#[test]
fn valid_release_allows_bounded_natural_eof_but_forced_exit_is_not_graceful() {
    let token = Token { generation: 17, order: 4 };
    let now = Instant::now();
    let prepared = || {
        let mut close = CloseFlow::new(17);
        assert!(close.request(token, now));
        assert_eq!(close.advance(now, Gate::Ready), Some((token, Response::Close)));
        assert!(close.acknowledged_close(token, now, Gate::Ready, true));
        close
    };
    let mut graceful = prepared();
    assert!(graceful.natural_exit_until(now, token.order).is_some());
    assert!(graceful.natural_exit_until(now, token.order - 1).is_none());
    assert_eq!(graceful.reaped(17, false, now + Duration::from_millis(20), Some(token.order)), Gone::Quit);
    let mut stalled = prepared();
    assert_eq!(stalled.natural_exit_until(now + Duration::from_secs(5), token.order), None);
    stalled.revoke_close();
    assert_eq!(stalled.reaped(17, false, now + Duration::from_secs(5), Some(token.order)), Gone::Reopen);
}

#[test]
fn explicit_quick_quit_quiet_permit_expires_and_reopens_same_focus_admission() {
    let now = Instant::now();
    let mut flow = CloseFlow::new(1);
    let token = Token { generation: 1, order: 2 };
    assert!(flow.request_explicit_quit(token, now, || {}));
    assert_eq!(flow.advance(now, Gate::Ready), Some((token, Response::Close)));
    let until = flow.deadline().expect("quiet owner must wake for unacknowledged Quit");
    assert_eq!(flow.expire_explicit_permit(until - Duration::from_millis(1)), None);
    assert_eq!(flow.expire_explicit_permit(until), Some(token));
    assert_eq!(flow.deadline(), None);
    assert!(!flow.blocks_new_work(until));
    assert!(!flow.acknowledged_close(token, until, Gate::Ready, true));
    assert!(flow.request_explicit_quit(Token { order: 3, ..token }, until, || {}));
}

#[test]
fn explicit_quick_quit_requires_exact_release_and_process_reap_even_with_a_tray() {
    let now = Instant::now();
    let token = Token { generation: 1, order: 2 };
    for (seen, want) in [(None, Gone::KeepOwner), (Some(1), Gone::KeepOwner), (Some(2), Gone::Quit)] {
        let mut flow = CloseFlow::new(1);
        let mut checked_start = Some("scheduled");
        assert!(!flow.request_explicit_quit(Token { generation: 9, ..token }, now,
            || panic!("foreign request must not revoke Start")));
        assert!(checked_start.is_some());
        assert!(flow.request_explicit_quit(token, now, || { checked_start.take(); }));
        assert!(checked_start.is_none(), "admission revokes Start before the later Leaving packet");
        assert!(!flow.request_explicit_quit(token, now, || panic!("duplicate request")));
        assert_eq!(flow.advance(now, Gate::Ready), Some((token, Response::Close)));
        assert!(flow.acknowledged_close(token, now, Gate::Ready, true));
        assert_eq!(flow.reaped(9, true, now, seen), Gone::Ignore);
        assert_eq!(flow.reaped(1, true, now, seen), want);
    }
    let mut flow = CloseFlow::new(1);
    assert!(flow.request_explicit_quit(token, now, || {}));
    flow.revoke_close();
    assert!(!flow.acknowledged_close(token, now, Gate::Ready, true));
    assert_eq!(flow.reaped(1, true, now, Some(2)), Gone::KeepOwner);
}
