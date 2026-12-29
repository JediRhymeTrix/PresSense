use std::io::{self, BufRead};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Presence {
    Unknown,
    Present,
    Pending,
    Away,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Frame {
    pub presence: Presence,
    pub gate: Option<u8>,
    pub display_ok: bool,
    pub motion: [u8; 9],
    pub still: [u8; 9],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Attached,
    Held,
    Resumed,
    Lost,
    Sample(Frame),
    Camera(CameraCheck),
    Detail(PresenceDetail),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CameraCheck {
    pub phase: &'static str,
    pub result: &'static str,
    pub elapsed: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PresenceDetail {
    pub reason: &'static str,
    pub transition: &'static str,
    pub remaining: u64,
    pub verifying: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalibrationMode { Legacy, Synchronizing, Active, Frozen }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CalibrationStatus {
    pub mode: CalibrationMode,
    pub pose: Option<&'static str>,
    pub pending: Option<&'static str>,
    pub remaining: u64,
}

pub fn parse_calibration(line: &[u8]) -> Option<(u64, u64, CalibrationStatus)> {
    let mut fields = std::str::from_utf8(line).ok()?.split_ascii_whitespace();
    let unsigned = |v: &str| if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) {
        v.parse::<u64>().ok()
    } else { None };
    if fields.next()? != "PS2" { return None; }
    let epoch = unsigned(fields.next()?)?;
    let stamp = unsigned(fields.next()?)?;
    if epoch == 0 || fields.next()? != "calibration" { return None; }
    let mode = match fields.next()? {
        "legacy" => CalibrationMode::Legacy,
        "synchronizing" => CalibrationMode::Synchronizing,
        "active" => CalibrationMode::Active,
        "frozen" => CalibrationMode::Frozen,
        _ => return None,
    };
    let pose = |v: &str| if v == "none" { Some(None) }
        else { ["sit", "lean", "away", "return"].into_iter().find(|&label| label == v).map(Some) };
    let current = pose(fields.next()?)?;
    let pending = pose(fields.next()?)?;
    let remaining = unsigned(fields.next()?)?;
    if fields.next().is_some() || remaining > 3_600_000 || (pending.is_none() && remaining != 0) {
        return None;
    }
    Some((epoch, stamp, CalibrationStatus { mode, pose: current, pending, remaining }))
}

pub fn parse(line: &[u8]) -> Option<(u64, u64, Event)> {
    let mut fields = std::str::from_utf8(line).ok()?.split_ascii_whitespace();
    if fields.next()? != "PS2" {
        return None;
    }
    let epoch = fields.next()?.parse().ok()?;
    if epoch == 0 {
        return None;
    }
    let stamp = fields.next()?.parse().ok()?;
    let event = match fields.next()? {
        "attached" => Event::Attached,
        "hold" => Event::Held,
        "resumed" => Event::Resumed,
        "lost" => Event::Lost,
        "camera" => {
            let value = fields.next()?;
            let phase = ["sleep", "wake"]
                .into_iter()
                .find(|&phase| phase == value)?;
            let value = fields.next()?;
            let result = [
                "person",
                "clear",
                "dark",
                "uncertain",
                "denied",
                "busy",
                "missing",
                "timeout",
                "unavailable",
                "limited",
            ]
            .into_iter()
            .find(|&result| result == value)?;
            let elapsed = fields.next()?.parse().ok()?;
            Event::Camera(CameraCheck {
                phase,
                result,
                elapsed,
            })
        }
        "detail" => {
            let reason = fields.next()?;
            let reason = ["startup", "motion", "still", "no-evidence", "absence", "stale",
                "disconnected", "paused", "resumed", "reloaded", "finished", "display-changed",
                "source-present", "connected"].into_iter().find(|&value| value == reason)?;
            let transition = fields.next()?;
            let transition = ["none", "away", "return"].into_iter().find(|&value| value == transition)?;
            let remaining = fields.next()?.parse().ok()?;
            if remaining > 3_600_000 { return None; }
            let verifying = fields.next()?;
            let verifying = ["none", "sleep", "wake"].into_iter().find(|&value| value == verifying)?;
            Event::Detail(PresenceDetail { reason, transition, remaining, verifying })
        }
        "frame" => {
            let presence = match fields.next()? {
                "unknown" => Presence::Unknown,
                "present" => Presence::Present,
                "pending" => Presence::Pending,
                "away" => Presence::Away,
                _ => return None,
            };
            let gate = match fields.next()?.parse::<i8>().ok()? {
                -1 => None,
                value @ 0..=8 => Some(value as u8),
                _ => return None,
            };
            let display_ok = match fields.next()? {
                "0" => false,
                "1" => true,
                _ => return None,
            };
            let mut motion = [0; 9];
            let mut still = [0; 9];
            for energy in motion.iter_mut().chain(still.iter_mut()) {
                *energy = fields.next()?.parse().ok()?;
                if *energy > 100 {
                    return None;
                }
            }
            Event::Sample(Frame {
                presence,
                gate,
                display_ok,
                motion,
                still,
            })
        }
        _ => return None,
    };
    fields.next().is_none().then_some((epoch, stamp, event))
}

pub fn line(reader: &mut impl BufRead, buffer: &mut Vec<u8>) -> io::Result<bool> {
    buffer.clear();
    let mut discard = false;
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            return Ok(false);
        }
        let newline = bytes.iter().position(|byte| *byte == b'\n');
        let count = newline.map_or(bytes.len(), |position| position + 1);
        if !discard && buffer.len() + count <= 256 {
            buffer.extend_from_slice(&bytes[..count]);
        } else {
            discard = true;
            buffer.clear();
        }
        reader.consume(count);
        if newline.is_some() {
            return Ok(true);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Link {
    #[default]
    Waiting,
    Validating,
    Held,
    Tracking,
    Stale,
}

#[derive(Default)]
pub struct Sensor {
    had_report: bool,
    lost_stream: bool,
    link: Link,
    latest: Option<(Instant, Frame)>,
    pub camera: Option<CameraCheck>,
    pub detail: Option<(Instant, PresenceDetail)>,
    calibration: Option<(Instant, CalibrationStatus)>,
    pub generation: u64,
    last_link_receipt: Option<Instant>,
}

#[derive(Clone, Copy, Default)]
pub struct Observation {
    pub interrupted: bool,
    pub rechecking: bool,
    pub link: Link,
    pub frame: Option<Frame>,
    pub expires: Option<Instant>,
    pub age: Option<Duration>,
    pub detail: Option<(Instant, PresenceDetail)>,
    pub calibration: Option<(Instant, CalibrationStatus)>,
}

impl Sensor {
    // Freeze requires this preview's live generation and the edited timeout,
    // even when the saved lane can still display a longer-lived observation.
    pub fn ready_to_freeze(&self, generation: Option<u64>, now: Instant, timeout: Duration) -> bool {
        generation == Some(self.generation) && self.link == Link::Tracking &&
            self.latest.is_some_and(|(at, _)| now.checked_duration_since(at).is_some_and(|age| age < timeout))
    }

    pub fn observation(&self, now: Instant, stale: Duration) -> Observation {
        let (link, frame, expires) = self.view(now, stale);
        // A refocused view can receive only an attachment snapshot. No later
        // sample is guaranteed to wake the dashboard at the stale boundary.
        let validation_deadline = self.last_link_receipt
            .filter(|_| self.had_report && !self.lost_stream && link == Link::Validating)
            .map(|at| at + stale);
        Observation {
            link, frame,
            expires: expires.or(validation_deadline.filter(|at| *at > now)),
            rechecking: self.had_report && frame.is_none(),
            interrupted: self.lost_stream || validation_deadline.is_some_and(|at| now >= at),
            age: self.latest.map(|(at, _)| now.saturating_duration_since(at)),
            detail: self.detail.filter(|_| link == Link::Tracking),
            calibration: self.calibration.filter(|(at, _)| link == Link::Tracking &&
                now.checked_duration_since(*at).is_some_and(|age| age < stale)),
        }
    }

    pub fn last_link_receipt(&self) -> Option<Instant> {
        self.last_link_receipt
    }

    pub fn accept(&mut self, now: Instant, event: Event) {
        let changed_link = matches!(event, Event::Attached | Event::Resumed | Event::Held | Event::Lost);
        if changed_link {
            self.generation = self.generation.wrapping_add(1);
        }
        match event {
            Event::Attached | Event::Resumed => {
                self.latest = None;
                self.camera = None;
                self.detail = None;
                self.calibration = None;
                self.link = Link::Validating;
            }
            Event::Held => {
                self.had_report = false;
                self.lost_stream = false;
                self.latest = None;
                self.camera = None;
                self.detail = None;
                self.calibration = None;
                self.link = Link::Held;
            }
            Event::Lost => *self = Self { generation: self.generation, had_report: self.had_report, lost_stream: self.had_report, ..Self::default() },
            Event::Sample(value) if matches!(self.link, Link::Validating | Link::Tracking) => {
                self.had_report = true;
                self.lost_stream = false;
                self.link = Link::Tracking;
                self.latest = Some((now, value));
                self.detail = None;
                self.calibration = None;
            }
            Event::Camera(check) if matches!(self.link, Link::Validating | Link::Tracking) => {
                self.camera = Some(check)
            }
            Event::Detail(value) if self.link == Link::Tracking => self.detail = Some((now, value)),
            Event::Sample(_) | Event::Camera(_) | Event::Detail(_) => {}
        }
        if changed_link { self.last_link_receipt = Some(now); }
    }

    pub fn view(&self, now: Instant, stale: Duration) -> (Link, Option<Frame>, Option<Instant>) {
        match self.latest {
            Some((stamp, frame)) if now.saturating_duration_since(stamp) < stale => {
                (Link::Tracking, Some(frame), Some(stamp + stale))
            }
            Some(_) => (Link::Stale, None, None),
            None => (self.link, None, None),
        }
    }
}

// Debug builds only. Observe decoded, already subscribed events, never serial bytes.
#[derive(Default, Clone)]
pub struct SessionTrace {
    start: Option<Instant>,
    pub rows: Vec<String>,
    samples: u16,
    losses: u16,
    pub snapshot: Option<String>,
    events: Vec<(u64, &'static str)>,
}

impl SessionTrace {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn begin(&mut self, now: Instant) {
        self.clear();
        self.start = Some(now);
    }

    pub fn recording(&self, now: Instant) -> bool {
        self.start.is_some_and(|start| now.saturating_duration_since(start) < Duration::from_secs(15))
            && self.rows.len() < 128
    }

    fn observe(&mut self, now: Instant, event: Event) {
        if !self.recording(now) { return; }
        self.samples += u16::from(matches!(event, Event::Sample(_)));
        self.losses += u16::from(matches!(event, Event::Lost));
        let item = match event {
            Event::Camera(_) | Event::Detail(_) => return,
            Event::Attached => "attached".into(),
            Event::Held => "hold".into(),
            Event::Resumed => "resumed".into(),
            Event::Lost => "lost".into(),
            Event::Sample(frame) => format!("frame {:?} gate={:?} motion={:?} still={:?}",
                frame.presence, frame.gate, frame.motion, frame.still),
        };
        let elapsed = now.saturating_duration_since(self.start.unwrap()).as_millis();
        self.events.push((elapsed as u64, match event {
            Event::Sample(_) => "sample", Event::Attached => "attached", Event::Held => "held",
            Event::Resumed => "resumed", Event::Lost => "lost", Event::Camera(_) | Event::Detail(_) => return,
        }));
        self.rows.push(format!("{elapsed} ms {item}"));
    }
}

#[cfg(test)]
#[test]
fn dev_trace_decodes_reconnect_and_radar_without_raw_data() {
    let mut inbox = Inbox::default();
    let now = Instant::now();
    let epoch = inbox.set_view(true).unwrap();
    inbox.trace.begin(now);
    for (offset, line) in [
        "PS2 1 1 attached",
        "PS2 1 2 lost",
        "PS2 1 3 attached",
        "PS2 1 100 frame present 2 1 0 4 90 0 0 0 0 0 0 0 0 70 0 0 0 0 0 0",
    ].iter().enumerate() {
        let (generation, _, event) = parse(line.as_bytes()).unwrap();
        assert_eq!(generation, epoch);
        inbox.accept(generation, now + Duration::from_millis(offset as u64), event);
    }
    assert_eq!(inbox.trace.rows[..3], ["0 ms attached", "1 ms lost", "2 ms attached"]);
    assert!(inbox.trace.rows[3].starts_with("3 ms frame Present gate=Some(2)"));
    assert!(!inbox.trace.rows.join("").contains("PS2"));
    let exported = inbox.snapshot(Link::Tracking).to_string();
    assert!(exported.contains("sample") && !exported.contains("motion") && !exported.contains("Present"));
    let report = inbox.report(Link::Tracking, false);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&report).unwrap(),
        serde_json::json!({"status":"healthy","stage":"transport","last_error":"link_loss",
            "state":"Tracking","samples":1,"losses":1}));
    inbox.trace.snapshot = Some(report);
    inbox.set_view(false);
    assert!(inbox.trace.snapshot.is_none());
    assert_eq!(inbox.trace.losses, 0);
}

#[cfg(test)]
#[test]
fn dev_trace_is_scoped_to_view_time_and_count() {
    let mut inbox = Inbox::default();
    let now = Instant::now();
    let epoch = inbox.set_view(true).unwrap();
    inbox.accept(epoch, now, Event::Attached);
    assert!(inbox.trace.rows.is_empty());
    inbox.trace.begin(now);
    inbox.accept(epoch + 1, now, Event::Lost);
    inbox.accept(epoch, now, parse(b"PS2 1 4 camera wake denied 1").unwrap().2);
    assert!(inbox.trace.rows.is_empty());
    inbox.accept(epoch, now, Event::Lost);
    inbox.accept(epoch, now + Duration::from_secs(15), Event::Attached);
    assert_eq!(inbox.trace.rows, ["0 ms lost"]);
    inbox.trace.begin(now);
    for _ in 0..150 { inbox.accept(epoch, now, Event::Attached); }
    assert_eq!(inbox.trace.rows.len(), 128);
    inbox.set_view(false);
    assert!(inbox.trace.rows.is_empty());
    assert!(!inbox.trace.recording(now));
}

#[derive(Default)]
pub struct Inbox {
    pub pending_alert_stops: usize,
    pub alerts: std::collections::VecDeque<crate::alerts::Sample>,
    pub trace: SessionTrace,
    pub sensor: Sensor,
    generation: u64,
    active: bool,
    overview_scope: Option<(u64, u64)>,
    calibration_floor: Option<u64>,
    calibration_frame: Option<(u64, u64, Instant, bool)>,
}

impl Inbox {
    pub fn snapshot(&self, link: Link) -> serde_json::Value {
        let age = self.sensor.latest.map(|(at, _)| at.elapsed().as_millis());
        serde_json::json!({"link":format!("{link:?}"), "last_engineering_report_age_ms":age,
            "trace_active":self.trace.recording(Instant::now()), "samples":self.trace.samples,
            "losses":self.trace.losses, "events":self.trace.events})
    }

    pub fn report(&self, link: Link, test: bool) -> String {
        let error = match link {
            Link::Stale => Some("stale"),
            _ if self.trace.losses > 0 => Some("link_loss"),
            _ => None,
        };
        serde_json::json!({
            "status": if test { "test" } else if link == Link::Tracking { "healthy" } else { "degraded" },
            "stage": "transport", "last_error": error,
            "state": format!("{link:?}"), "samples": self.trace.samples, "losses": self.trace.losses
        }).to_string()
    }

    pub fn set_view(&mut self, active: bool) -> Option<u64> {
        self.set_scoped_view(active, None)
    }

    /// The read-only remote Overview may refocus without the owner observing
    /// the intervening blur. A different scope starts one fresh wire epoch,
    /// but does not restart monitoring or reuse pre-refocus capture evidence.
    pub fn set_scoped_view(&mut self, active: bool, focus_scope: Option<(u64, u64)>) -> Option<u64> {
        let focus_scope = focus_scope.filter(|_| active);
        if self.active == active && self.overview_scope == focus_scope {
            return None;
        }
        self.active = active;
        self.overview_scope = focus_scope;
        self.trace.clear();
        self.sensor = Sensor { had_report: self.sensor.had_report, ..Sensor::default() };
        self.calibration_floor = None;
        self.calibration_frame = None;
        if active {
            self.generation = self.generation.wrapping_add(1).max(1);
            Some(self.generation)
        } else {
            Some(0)
        }
    }

    pub fn accept_wire(&mut self, epoch: u64, stamp: u64, now: Instant, event: Event) -> bool {
        if !self.accept(epoch, now, event) {
            self.break_calibration_pair();
            return false;
        }
        match event {
            Event::Sample(_) if self.sensor.link == Link::Tracking => {
                self.calibration_frame = self.calibration_floor.filter(|last| stamp < *last)
                    .is_none().then_some((stamp, self.sensor.generation, now, false));
                self.calibration_floor = Some(self.calibration_floor.map_or(stamp, |last| stamp.max(last)));
            }
            Event::Detail(_) => {
                self.calibration_frame = self.calibration_frame.filter(|(frame, generation, _, detailed)|
                    *frame == stamp && !detailed && *generation == self.sensor.generation)
                    .map(|(stamp, generation, receipt, _)| (stamp, generation, receipt, true));
            }
            _ => {
                self.calibration_frame = None;
                if matches!(event, Event::Attached | Event::Resumed | Event::Held | Event::Lost) {
                    self.calibration_floor = Some(self.calibration_floor.map_or(stamp, |last| stamp.max(last)));
                }
            }
        }
        true
    }

    pub fn break_calibration_pair(&mut self) { self.calibration_frame = None; }

    pub fn accept_calibration(&mut self, epoch: u64, stamp: u64, status: CalibrationStatus) -> bool {
        if !self.active || self.generation != epoch {
            self.break_calibration_pair();
            return false;
        }
        let Some((_, _, receipt, _)) = self.calibration_frame.take().filter(|(frame, generation, _, detailed)|
            *frame == stamp && *detailed && *generation == self.sensor.generation && self.sensor.link == Link::Tracking)
        else {
            self.sensor.calibration = None;
            return false;
        };
        self.sensor.calibration = Some((receipt, status));
        true
    }

    pub fn accept(&mut self, epoch: u64, now: Instant, event: Event) -> bool {
        if !self.active || self.generation != epoch {
            return false;
        }
        self.trace.observe(now, event);
        self.sensor.accept(now, event);
        true
    }
}

#[derive(Default)]
pub struct View {
    pub selected: bool,
    pub focused: bool,
    pub minimized: bool,
    pub hidden: bool,
    pub closing: bool,
}

impl View {
    pub fn active(&self) -> bool {
        self.selected && self.focused && !self.minimized && !self.hidden && !self.closing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_focus_renews_subscription_without_reusing_presence_evidence() {
        let now = Instant::now();
        let mut inbox = Inbox::default();
        let first = inbox.set_scoped_view(true, Some((5, 1))).unwrap();
        inbox.accept(first, now, Event::Attached);
        inbox.accept(first, now, sample());
        assert_eq!(inbox.sensor.observation(now, Duration::from_secs(1)).frame.map(|f| f.presence), Some(Presence::Present));
        assert_eq!(inbox.set_scoped_view(true, Some((5, 1))), None);
        let new = inbox.set_scoped_view(true, Some((5, 3))).unwrap();
        assert_ne!(new, first);
        assert!(inbox.sensor.observation(now, Duration::from_secs(1)).frame.is_none());
        assert!(!inbox.accept(first, now, sample()));
        assert!(inbox.accept(new, now, Event::Attached));
        let away = parse(b"PS2 1 100 frame away 2 1 0 4 90 0 0 0 0 0 0 0 0 70 0 0 0 0 0 0").unwrap().2;
        assert!(inbox.accept(new, now, away));
        assert_eq!(inbox.sensor.observation(now, Duration::from_secs(1)).frame.map(|f| f.presence), Some(Presence::Away));
        assert_eq!(inbox.set_scoped_view(false, None), Some(0));
        assert!(inbox.sensor.observation(now, Duration::from_secs(1)).frame.is_none());
        assert!(!inbox.accept(new, now, sample()));
    }

    #[test]
    fn freeze_tracks_draft_expiry_and_link_generation() {
        let mut sensor = Sensor::default();
        let t = Instant::now();
        sensor.accept(t, Event::Attached);
        let epoch = Some(sensor.generation);
        let limit = Duration::from_millis(400);
        assert!(!sensor.ready_to_freeze(epoch, t, limit));
        sensor.accept(t, sample());
        for ms in [399, 400, 401] {
            let now = t + Duration::from_millis(ms);
            assert!(sensor.view(now, Duration::from_secs(1)).1.is_some());
            assert_eq!(sensor.ready_to_freeze(epoch, now, limit), ms < 400);
        }
        let next = t + Duration::from_secs(2);
        sensor.accept(next, Event::Lost);
        sensor.accept(next, Event::Attached);
        assert!(!sensor.ready_to_freeze(epoch, next, limit));
        sensor.accept(next, sample());
        assert!(!sensor.ready_to_freeze(epoch, next, limit));
        assert!(sensor.ready_to_freeze(Some(sensor.generation), next, limit));
    }

    fn sample() -> Event {
        parse(b"PS2 1 100 frame present 2 1 0 4 90 0 0 0 0 0 0 0 0 70 0 0 0 0 0 0")
            .unwrap()
            .2
    }

    #[test]
    fn camera_result_is_bounded_to_the_active_view() {
        let now = Instant::now();
        let event = parse(b"PS2 1 940 camera sleep denied 72").unwrap().2;
        assert_eq!(
            event,
            Event::Camera(CameraCheck {
                phase: "sleep",
                result: "denied",
                elapsed: 72
            })
        );
        assert!(parse(b"PS2 1 940 camera after sleep denied 72").is_none());
        assert!(parse(b"PS2 1 940 camera sleep denied 72 extra").is_none());
        let mut inbox = Inbox::default();
        assert!(!inbox.accept(1, now, event));
        assert_eq!(inbox.set_view(true), Some(1));
        assert!(inbox.accept(1, now, Event::Attached));
        assert!(inbox.accept(1, now, event));
        assert!(inbox.sensor.camera.is_some());
        assert_eq!(inbox.set_view(false), Some(0));
        assert!(inbox.sensor.camera.is_none());
        assert!(!inbox.accept(1, now, event));
    }

    #[test]
    fn focused_tab_requires_fresh_events_and_stops_redraws_on_each_exit() {
        let base = || View {
            focused: true,
            selected: true,
            ..Default::default()
        };
        let exits = [
            View {
                selected: false,
                ..base()
            },
            View {
                focused: false,
                ..base()
            },
            View {
                hidden: true,
                ..base()
            },
            View {
                minimized: true,
                ..base()
            },
            View {
                closing: true,
                ..base()
            },
        ];
        let mut inbox = Inbox::default();
        let mut repaint_count = 0;
        let now = Instant::now();
        let stale = Duration::from_millis(900);
        for (index, exit) in exits.into_iter().enumerate() {
            let epoch = index as u64 + 1;
            assert_eq!(inbox.set_view(base().active()), Some(epoch));
            assert!(!inbox.accept(epoch - 1, now, sample()));
            assert_eq!(inbox.sensor.view(now, stale).0, Link::Waiting);
            for event in [Event::Attached, sample()] {
                repaint_count += usize::from(inbox.accept(epoch, now, event));
            }
            assert_eq!(inbox.sensor.view(now, stale).0, Link::Tracking);
            assert_eq!(inbox.set_view(exit.active()), Some(0));
            for _ in 0..100 {
                repaint_count += usize::from(inbox.accept(epoch, now, sample()));
            }
            assert_eq!(inbox.sensor.view(now, stale), (Link::Waiting, None, None));
        }
        assert_eq!(repaint_count, 10);
    }

    #[test]
    fn lost_after_refocus_remembers_only_prior_activity() {
        let now = Instant::now();
        let stale = Duration::from_millis(900);
        let mut inbox = Inbox::default();
        inbox.set_view(true);
        inbox.accept(1, now, Event::Lost);
        assert!(!inbox.sensor.observation(now, stale).interrupted);
        inbox.accept(1, now, Event::Attached);
        inbox.accept(1, now, sample());
        inbox.set_view(false);
        inbox.set_view(true);
        assert!(inbox.sensor.observation(now, stale).frame.is_none());
        inbox.accept(2, now, Event::Attached);
        let waiting = inbox.sensor.observation(now, stale);
        assert!(!waiting.interrupted && waiting.rechecking && waiting.frame.is_none());
        assert_eq!(waiting.expires, Some(now + stale), "idle Overview must repaint on validation timeout");
        let elapsed = inbox.sensor.observation(waiting.expires.unwrap(), stale);
        assert!(elapsed.interrupted && elapsed.frame.is_none());
        assert!(elapsed.expires.is_none());
        inbox.accept(2, now, Event::Lost);
        assert!(inbox.sensor.observation(now, stale).interrupted);
        inbox.accept(2, now, Event::Attached);
        inbox.accept(2, now, sample());
        assert!(!inbox.sensor.observation(now, stale).interrupted);
    }

    #[test]
    fn power_only_and_locked_return_require_current_valid_frame() {
        let mut sensor = Sensor::default();
        let now = Instant::now();
        let stale = Duration::from_millis(500);
        sensor.accept(now, sample());
        assert_eq!(sensor.view(now, stale).0, Link::Waiting);
        sensor.accept(now, Event::Attached);
        assert_eq!(sensor.view(now, stale).0, Link::Validating);
        sensor.accept(now, sample());
        assert_eq!(sensor.view(now + stale, stale).0, Link::Stale);
        sensor.accept(now, Event::Held);
        sensor.accept(now, sample());
        assert_eq!(sensor.view(now, stale).0, Link::Held);
        sensor.accept(now, Event::Resumed);
        assert_eq!(sensor.view(now, stale).0, Link::Validating);
        sensor.accept(now, sample());
        assert_eq!(sensor.view(now, stale).0, Link::Tracking);
        sensor.accept(now, Event::Lost);
        assert_eq!(sensor.view(now, stale).0, Link::Waiting);
        assert!(sensor.observation(now, stale).interrupted);
        sensor.accept(now, Event::Attached);
        assert!(sensor.observation(now, stale).interrupted);
        assert!(sensor.observation(now, stale).frame.is_none());
        sensor.accept(now, sample());
        assert!(!sensor.observation(now, stale).interrupted);
    }

    #[test]
    fn oversized_and_invalid_lines_are_bounded() {
        let mut bytes = vec![b'x'; 4000];
        bytes.extend(b"\nPS2 3 10 resumed\nPS2 0 11 lost\n");
        let mut reader = io::BufReader::with_capacity(11, bytes.as_slice());
        let mut buffer = Vec::new();
        assert!(line(&mut reader, &mut buffer).unwrap() && buffer.is_empty());
        assert!(line(&mut reader, &mut buffer).unwrap());
        assert_eq!(parse(&buffer), Some((3, 10, Event::Resumed)));
        assert!(line(&mut reader, &mut buffer).unwrap());
        assert!(parse(&buffer).is_none());
    }
}

#[cfg(test)]
#[test]
fn native_transition_detail_is_cleared_at_the_next_frame_and_on_loss() {
    let now = Instant::now();
    let mut sensor = Sensor::default();
    let (_, _, detail) = parse(b"PS2 1 300 detail no-evidence away 59700 none").unwrap();
    sensor.accept(now, Event::Attached);
    sensor.accept(now, detail);
    assert!(sensor.detail.is_none());
    let frame = Frame { presence: Presence::Pending, gate: None, display_ok: false, motion: [0; 9], still: [0; 9] };
    sensor.accept(now, Event::Sample(frame));
    sensor.accept(now, detail);
    assert_eq!(sensor.detail.unwrap().1.remaining, 59700);
    sensor.accept(now, Event::Sample(frame));
    assert!(sensor.detail.is_none());
    sensor.accept(now, detail);
    sensor.accept(now, Event::Lost);
    assert!(sensor.detail.is_none());
}

#[test]
fn calibration_status_requires_an_adjacent_current_frame_and_detail() {
    let mut inbox = Inbox::default();
    let now = Instant::now();
    let epoch = inbox.set_view(true).unwrap();
    let parse_event = |line: &str| parse(line.as_bytes()).unwrap().2;
    let frame = parse_event("PS2 1 100 frame present 2 1 0 4 90 0 0 0 0 0 0 0 0 70 0 0 0 0 0 0");
    let detail = parse_event("PS2 1 100 detail no-evidence away 59700 none");
    let (_, _, status) = parse_calibration(b"PS2 1 100 calibration active sit away 500").unwrap();
    assert!(parse(b"PS2 1 100 calibration active sit away 500").is_none(), "replay never sees this event");
    for bad in [
        "PS2 0 100 calibration active sit none 1", "PS2 1 100 calibration unknown sit none 0",
        "PS2 1 100 calibration active jump away 1", "PS2 1 100 calibration active sit none 1",
        "PS2 1 100 calibration active sit away 3600001", "PS2 1 100 calibration active sit away +5",
        "PS2 1 100 calibration active sit away 2 extra",
    ] {
        assert!(parse_calibration(bad.as_bytes()).is_none(), "{bad}");
    }
    let read = |inbox: &Inbox, at| inbox.sensor.observation(at, Duration::from_millis(500)).calibration;
    assert!(inbox.accept_wire(epoch, 10, now, Event::Attached));
    assert!(!inbox.accept_calibration(epoch, 100, status));
    assert!(inbox.accept_wire(epoch, 100, now, frame));
    assert!(!inbox.accept_calibration(epoch, 100, status), "need paired detail");
    assert!(inbox.accept_wire(epoch, 100, now, frame));
    assert!(inbox.accept_wire(epoch, 100, now, detail));
    assert!(!inbox.accept_calibration(epoch + 1, 100, status));
    assert!(!inbox.accept_calibration(epoch, 100, status), "foreign calibration broke adjacency");
    assert!(inbox.accept_wire(epoch, 100, now, frame));
    assert!(inbox.accept_wire(epoch, 100, now, detail));
    assert!(!inbox.accept_wire(epoch + 1, 100, now, detail));
    assert!(!inbox.accept_calibration(epoch, 100, status), "foreign ordinary record broke adjacency");
    assert!(inbox.accept_wire(epoch, 100, now, frame));
    assert!(inbox.accept_wire(epoch, 100, now, detail));
    assert!(inbox.accept_calibration(epoch, 100, status));
    assert_eq!(read(&inbox, now), Some((now, status)));
    assert!(read(&inbox, now + Duration::from_millis(500)).is_none());
    assert!(inbox.accept_wire(epoch, 101, now, frame));
    assert!(read(&inbox, now).is_none(), "next frame cannot inherit previous status");
    assert!(inbox.accept_wire(epoch, 101, now, detail));
    assert!(!inbox.accept_calibration(epoch, 100, status), "wrong frame stamp");
    assert!(inbox.accept_wire(epoch, 110, now, Event::Lost));
    assert!(inbox.accept_wire(epoch, 111, now, Event::Attached));
    assert!(inbox.accept_wire(epoch, 109, now, frame));
    assert!(inbox.accept_wire(epoch, 109, now, detail));
    assert!(!inbox.accept_calibration(epoch, 109, status), "pre-disconnect monotonic stamp");
    assert!(inbox.accept_wire(epoch, 112, now, frame));
    assert!(inbox.accept_wire(epoch, 112, now, detail));
    inbox.break_calibration_pair();
    assert!(!inbox.accept_calibration(epoch, 112, status), "interleaved line");
    let detail_at = now + Duration::from_millis(480);
    assert!(inbox.accept_wire(epoch, 113, now, frame));
    assert!(inbox.accept_wire(epoch, 113, detail_at, detail));
    assert!(inbox.accept_calibration(epoch, 113, status));
    assert_eq!(read(&inbox, detail_at), Some((now, status)), "split detail cannot extend receipt TTL");
    assert!(read(&inbox, now + Duration::from_millis(500)).is_none());
    inbox.set_view(false);
    assert!(read(&inbox, now).is_none());
}
