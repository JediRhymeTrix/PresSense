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

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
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
#[derive(serde::Serialize)]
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

// These projections contain only closed categories and counters. In particular,
// do not derive Serialize for Sensor, Frame, CameraCheck, Inbox or SessionTrace.
#[derive(serde::Serialize)]
pub(crate) struct Transport {
    link: Link,
    last_engineering_report_age_ms: Option<u64>,
    interrupted: bool,
    rechecking: bool,
    display_ok: Option<bool>,
    camera_check_pending: Option<bool>,
    calibration: Option<CalibrationMode>,
    trace_active: bool,
    samples: u16,
    losses: u16,
    events: Vec<(u64, &'static str)>,
    capture: Option<Box<Capture>>,
}

#[derive(Clone, Default, serde::Serialize)]
struct Capture {
    wake: std::collections::VecDeque<Wake>,
    media: std::collections::VecDeque<Media>,
    camera: Option<Camera>,
}

#[derive(Clone, Copy, PartialEq, serde::Serialize)]
struct Wake {
    notification: &'static str,
    basis: &'static str,
    learned: Option<bool>,
    rearmed: bool,
    gate: &'static str,
    used: bool,
    request: &'static str,
}

#[derive(Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Media {
    Checking, NoPlayer, PauseBlocked, Expired, Cancelled, Unavailable, PauseAccepted,
    PauseDeclined, PauseUncertain, Busy, Toggle, SaverBlocked, AwaitingReturn,
    NoReceipt, ReturnRetired, ResumeBlocked, SessionChanged, PlayAccepted,
    PlayDeclined, PlayUncertain, PlaybackChanged, ContentChanged, SessionsChanged,
    SessionMissing, PlayDisabled, ReturnUnconfirmed, SaverTransitionExpired,
    NoLongerPaused, LocalSessionUnavailable, DesktopUnavailable, SaverUnverified,
    ScopeChanged,
}

#[derive(Clone, Copy, serde::Serialize)]
struct Camera {
    phase: &'static str,
    status: &'static str,
    elapsed_ms: u64,
}

impl Camera {
    fn redacted(check: CameraCheck) -> Self {
        let phase = match check.phase { "wake" => "wake", "sleep" => "sleep", _ => "unknown" };
        let status = match check.result {
            "person" | "clear" => "completed",
            "dark" | "uncertain" => "inconclusive",
            "denied" => "denied", "busy" => "busy", "missing" => "missing",
            "timeout" => "timeout", "limited" => "limited", _ => "unavailable",
        };
        Self { phase, status, elapsed_ms: check.elapsed.min(60_000) }
    }
}

fn remember<T: PartialEq>(rows: &mut std::collections::VecDeque<T>, entry: T, limit: usize) {
    if rows.back() == Some(&entry) { return; }
    if rows.len() == limit { rows.pop_front(); }
    rows.push_back(entry);
}

// Only an explicit, local capture adds diagnostic categories. A reviewed radar
// trace still observes just the existing bounded transport events.
#[derive(Default)]
pub struct SessionTrace {
    start: Option<Instant>,
    pub rows: Vec<String>,
    samples: u16,
    losses: u16,
    pub snapshot: Option<String>,
    events: Vec<(u64, &'static str)>,
    capture: Option<Box<Capture>>,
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

    fn observe(&mut self, now: Instant, event: Event, link: Link) {
        if !self.recording(now) { return; }
        if let (Event::Camera(check), Some(capture)) = (event, &mut self.capture) {
            if matches!(link, Link::Validating | Link::Tracking) {
                capture.camera = Some(Camera::redacted(check));
            }
        }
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
    let exported = serde_json::to_string(&inbox.snapshot(now, Duration::from_secs(2))).unwrap();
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
    // Monotonic for the lifetime of this helper, independent of sensor focus.
    // Neither clearing trace data nor a view change can reuse a capture ID.
    capture_generation: u64,
    media_debug: bool,
    pub media_status: Option<&'static str>,
    pub wake_status: Option<[String; 2]>,
    calibration_floor: Option<u64>,
    calibration_frame: Option<(u64, u64, Instant, bool)>,
}

impl Inbox {
    pub(crate) fn snapshot(&self, now: Instant, stale: Duration) -> Transport {
        let obs = self.sensor.observation(now, stale);
        Transport {
            link: obs.link,
            last_engineering_report_age_ms: obs.age.map(|age| age.as_millis().min(u64::MAX as u128) as u64),
            interrupted: obs.interrupted, rechecking: obs.rechecking,
            display_ok: obs.frame.map(|frame| frame.display_ok),
            camera_check_pending: obs.detail.map(|(_, detail)| detail.verifying != "none"),
            calibration: obs.calibration.map(|(_, value)| value.mode),
            trace_active: self.trace.recording(now), samples: self.trace.samples, losses: self.trace.losses,
            events: self.trace.events.clone(), capture: self.trace.capture.clone(),
        }
    }

    pub(crate) fn begin_capture(&mut self, now: Instant) -> bool {
        if !self.active || self.overview_scope.is_some() || self.trace.recording(now) { return false; }
        let Some(next) = self.capture_generation.checked_add(1) else { return false };
        self.capture_generation = next;
        self.media_status = None;
        self.wake_status = None;
        self.media_debug = false;
        self.trace.begin(now);
        self.trace.capture = Some(Box::default());
        true
    }

    pub(crate) fn clear_trace(&mut self) {
        self.trace.clear();
        self.media_status = None;
        self.wake_status = None;
    }

    pub(crate) fn close_capture(&mut self) {
        if self.trace.capture.is_some() { self.clear_trace(); }
    }

    // A capture never restarts the ordinary radar subscription. No clock read,
    // command or allocation for an unused or merely visible diagnostic panel.
    pub(crate) fn capture_command(&mut self, permitted: bool) -> Option<(char, u64, u64)> {
        // Revocation also covers the independent radar-only trace and any
        // retained inspection, even when the sensor subscription is unchanged.
        if !permitted && (self.trace.start.is_some() || self.trace.capture.is_some()
            || self.trace.snapshot.is_some() || self.media_status.is_some() || self.wake_status.is_some()) {
            self.clear_trace();
        }
        let enabled = self.active && self.trace.capture.is_some() && self.trace.start.is_some()
            && self.trace.recording(Instant::now());
        if !enabled && self.trace.capture.is_some() && self.trace.start.is_some() {
            self.trace.start = None;
        }
        if !enabled && self.media_debug && self.trace.capture.is_none() {
            self.media_status = None;
            self.wake_status = None;
        }
        if enabled == self.media_debug { return None; }
        self.media_debug = enabled;
        Some((if enabled { 'M' } else { 'm' }, self.generation, self.capture_generation))
    }

    fn diagnostic_payload<'a>(&self, bytes: &'a [u8], prefix: &str) -> Option<&'a str> {
        if !self.active || !self.media_debug || self.trace.capture.is_none()
            || !self.trace.recording(Instant::now()) { return None; }
        let line = std::str::from_utf8(bytes).ok()?.strip_prefix(prefix)?.strip_suffix('\n')?;
        let (epoch, rest) = line.strip_suffix('\r').unwrap_or(line).split_once(' ')?;
        let (capture, payload) = rest.split_once(' ')?;
        let matches = |field: &str, expected: u64| expected != 0 && !field.starts_with('0')
            && field.bytes().all(|c| c.is_ascii_digit()) && field.parse::<u64>().ok() == Some(expected);
        (matches(epoch, self.generation) && matches(capture, self.capture_generation)).then_some(payload)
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
        if self.active == active && self.overview_scope == focus_scope { return None; }
        self.active = active;
        self.overview_scope = focus_scope;
        self.media_debug = false;
        self.clear_trace();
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

    // One coalesced snapshot behind the same local debug subscription as
    // media. Only the seven defined categories can reach Overview.
    pub fn accept_wake_status(&mut self, bytes: &[u8]) -> bool {
        let Some(data) = self.diagnostic_payload(bytes, "PSW2 ") else { return false };
        let mut fields = data.split(' ');
        let mut pick = |labels: &[&'static str]| -> Option<&'static str> {
            let [value] = fields.next()?.as_bytes() else { return None };
            labels.get(value.checked_sub(b'0')? as usize).copied()
        };
        let Some((lines, projection)) = (|| {
            let power = ["unknown", "On", "Dim", "Off", "unsubscribed"];
            let raw = pick(&power)?;
            let basis = pick(&power)?;
            let radar = pick(&["no edge", "Away", "learned Away", "Return", "learned Return", "qualified", "learned qualified"])?;
            let rearm = pick(&["no rearm", "rearmed"])?;
            let gate = pick(&["idle", "no Off", "confirming", "scope denied", "camera", "camera veto", "already used", "sent"])?;
            let used = pick(&["unused", "used"])?;
            let result = pick(&["no request", "OS accepted", "OS unconfirmed", "inferred accepted", "inferred unconfirmed"])?;
            let projection = Wake {
                notification: raw, basis, learned: (radar != "no edge").then(|| radar.starts_with("learned")),
                rearmed: rearm == "rearmed", gate, used: used == "used", request: result,
            };
            Some(([format!("Wake · Win {raw} · basis {basis} · {radar} · {rearm}"),
                  format!("Wake · {gate} · {used} · {result}")], projection))
        })() else { return false };
        if fields.next().is_some() || self.wake_status.as_ref() == Some(&lines) { return false; }
        if let Some(capture) = &mut self.trace.capture { remember(&mut capture.wake, projection, 4); }
        self.wake_status = Some(lines);
        true
    }

    // Display only a known local label. Never copy helper text into a view,
    // diagnostics share, event, radar trace or persistent preference.
    pub fn accept_media_status(&mut self, bytes: &[u8]) -> bool {
        let Some(code) = self.diagnostic_payload(bytes, "PSM2 ") else { return false };
        let (status, projection) = match code {
            "1" => ("Media · Checking for eligible playback", Media::Checking),
            "2" => ("Media · No playing session with Pause enabled", Media::NoPlayer),
            "3" => ("Media · Session or desktop check failed", Media::PauseBlocked),
            "4" => ("Media · Request expired before Pause", Media::Expired),
            "5" => ("Media · Request cancelled before Pause", Media::Cancelled),
            "6" => ("Media · Windows session information unavailable", Media::Unavailable),
            "7" => ("Media · Windows accepted at least one Pause", Media::PauseAccepted),
            "8" => ("Media · Windows declined Pause", Media::PauseDeclined),
            "9" => ("Media · Pause outcome unknown", Media::PauseUncertain),
            "10" => ("Media · Previous worker still active", Media::Busy),
            "11" => ("Media · Toggle mode selected", Media::Toggle),
            "12" => ("Media · Saver or session check failed", Media::SaverBlocked),
            "13" => ("Media · Pause accepted, waiting for return", Media::AwaitingReturn),
            "14" => ("Media · Pause accepted, no verified Resume receipt", Media::NoReceipt),
            "15" => ("Media · Return expired or cancelled", Media::ReturnRetired),
            "16" => ("Media · Desktop or session blocked Resume", Media::ResumeBlocked),
            "17" => ("Media · Unchanged paused player or Play control could not be verified", Media::SessionChanged),
            "18" => ("Media · Windows accepted at least one Play", Media::PlayAccepted),
            "19" => ("Media · Windows declined Play", Media::PlayDeclined),
            "20" => ("Media · Play outcome unknown", Media::PlayUncertain),
            "22" => ("Media · Playback changed after Pause", Media::PlaybackChanged),
            "25" => ("Media · Media change cancelled Resume", Media::ContentChanged),
            "26" => ("Media · Session list change cancelled Resume", Media::SessionsChanged),
            "27" => ("Media · Windows could not verify the same player session", Media::SessionMissing),
            "28" => ("Media · The paused player did not offer Play", Media::PlayDisabled),
            "30" => ("Media · Pause accepted, no valid return arrived in time", Media::ReturnUnconfirmed),
            "31" => ("Media · Return expired or was cancelled while the saver was closing", Media::SaverTransitionExpired),
            "32" => ("Media · The same player was no longer confirmed paused on return", Media::NoLongerPaused),
            "36" => ("Media · Could not verify an unlocked local session on return", Media::LocalSessionUnavailable),
            "37" => ("Media · Input desktop unavailable or protected on return", Media::DesktopUnavailable),
            "38" => ("Media · Could not verify the original nonsecure saver on return", Media::SaverUnverified),
            "39" => ("Media · Desktop or session changed during the final Play check", Media::ScopeChanged),
            _ => return false,
        };
        if let Some(capture) = &mut self.trace.capture { remember(&mut capture.media, projection, 8); }
        self.media_status.replace(status) != Some(status)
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
        self.trace.observe(now, event, self.sensor.link);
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
    fn diagnostics_off_and_enabled_idle_have_no_capture_work() {
        use std::hint::black_box;
        let mut inbox = Inbox::default();
        let now = Instant::now();
        assert!(!inbox.begin_capture(now));
        let epoch = inbox.set_view(true).unwrap();
        inbox.accept(epoch, now, Event::Attached);
        let frame = sample();
        for permitted in [false, true] {
            let start = Instant::now();
            for _ in 0..100_000 {
                let state = black_box(&mut inbox);
                assert_eq!(state.set_scoped_view(true, None), None);
                assert_eq!(state.capture_command(black_box(permitted)), None);
                assert!(state.accept(epoch, now, frame));
                assert!(!state.accept_wake_status(b"PSW2 1 1 3 3 2 1 4 1 1\n"));
                assert!(!state.accept_media_status(b"PSM2 1 1 7\n"));
            }
            println!("visible={permitted} iterations=100000 elapsed_us={} commands=0 queues=0", start.elapsed().as_micros());
            assert!(inbox.trace.capture.is_none() && inbox.trace.start.is_none());
            assert_eq!((inbox.trace.events.capacity(), inbox.trace.rows.capacity()), (0, 0));
            assert!(inbox.media_status.is_none() && inbox.wake_status.is_none() && !inbox.media_debug);
            assert_eq!(inbox.sensor.link, Link::Tracking);
            assert_eq!(inbox.generation, epoch);
        }
    }

    #[test]
    fn diagnostics_capture_retires_without_changing_monitoring() {
        let mut inbox = Inbox::default();
        let now = Instant::now();
        let epoch = inbox.set_view(true).unwrap();
        inbox.accept(epoch, now, Event::Attached);
        inbox.accept(epoch, now, sample());
        let before = inbox.sensor.latest;
        assert!(inbox.begin_capture(now));
        assert!(!inbox.begin_capture(now));
        assert_eq!(inbox.capture_command(true), Some(('M', epoch, 1)));
        assert_eq!(inbox.capture_command(true), None);
        assert!(!inbox.accept_media_status(b"PSM2 2 1 7\n"));
        assert!(inbox.accept_media_status(b"PSM2 1 1 7\n"));
        inbox.trace.start = Some(now - Duration::from_secs(16));
        assert!(!inbox.accept_media_status(b"PSM2 1 1 4\n"));
        assert_eq!(inbox.capture_command(true), Some(('m', epoch, 1)));
        assert!(inbox.trace.start.is_none() && inbox.trace.capture.is_some());
        assert_eq!(inbox.capture_command(true), None);
        assert_eq!(inbox.sensor.latest, before);
        assert_eq!(inbox.capture_command(false), None);
        assert!(inbox.trace.capture.is_none() && inbox.media_status.is_none());
        assert!(inbox.begin_capture(now));
        assert_eq!(inbox.capture_command(true), Some(('M', epoch, 2)));
        assert_eq!(inbox.capture_command(false), Some(('m', epoch, 2)));
        assert!(!inbox.accept_media_status(b"PSM2 1 1 7\n"));
        inbox.trace.begin(now);
        assert_eq!(inbox.capture_command(true), None); // radar-only
        assert!(!inbox.accept_wake_status(b"PSW2 1 1 3 3 2 1 4 1 1\n"));
        inbox.clear_trace();
        assert!(inbox.begin_capture(now));
        assert_eq!(inbox.capture_command(true), Some(('M', epoch, 3)));
        inbox.close_capture();
        assert_eq!(inbox.capture_command(true), Some(('m', epoch, 3)));
        assert_eq!(inbox.sensor.latest, before);
        assert!(inbox.begin_capture(now));
        assert_eq!(inbox.set_view(false), Some(0));
        assert!(inbox.trace.capture.is_none());
        assert!(!inbox.begin_capture(now));
        inbox.set_scoped_view(true, Some((10, 4)));
        assert!(!inbox.begin_capture(now));
    }

    #[test]
    fn diagnostics_withdrawal_clears_both_modes_without_a_view_change() {
        for combined in [false, true] {
            for expired in [false, true] {
                let mut inbox = Inbox::default();
                let epoch = inbox.set_view(true).unwrap();
                let now = Instant::now();
                inbox.accept(epoch, now, Event::Attached);
                if combined {
                    assert!(inbox.begin_capture(now));
                    assert_eq!(inbox.capture_command(true), Some(('M', epoch, 1)));
                    assert!(inbox.accept_media_status(b"PSM2 1 1 7\n"));
                    assert!(inbox.accept_wake_status(b"PSW2 1 1 3 3 2 1 4 1 1\n"));
                } else {
                    inbox.trace.begin(now);
                    assert_eq!(inbox.capture_command(true), None);
                }
                inbox.accept(epoch, now, sample());
                let latest = inbox.sensor.latest;
                inbox.trace.snapshot = Some(inbox.report(Link::Tracking, false));
                assert_eq!(inbox.trace.rows.len(), 1);
                if expired {
                    inbox.trace.start = Some(now - Duration::from_secs(16));
                    assert_eq!(inbox.capture_command(true), combined.then_some(('m', epoch, 1)));
                }
                assert_eq!(inbox.capture_command(false), (combined && !expired).then_some(('m', epoch, 1)));
                assert_eq!(inbox.sensor.latest, latest);
                assert_eq!(inbox.set_view(true), None);
                assert!(inbox.accept(epoch, now, Event::Lost)); // ordinary monitoring still active
                assert!(!inbox.trace.recording(now));
                assert!(inbox.trace.capture.is_none() && inbox.trace.snapshot.is_none());
                assert!(inbox.trace.rows.is_empty() && inbox.trace.events.is_empty());
                assert_eq!((inbox.trace.losses, inbox.trace.samples), (0, 0));
                assert!(inbox.media_status.is_none() && inbox.wake_status.is_none());
                assert_eq!(inbox.capture_command(true), None); // permission alone cannot restart
                assert!(!inbox.accept_media_status(b"PSM2 1 1 7\n"));
            }
        }
    }

    #[test]
    fn diagnostics_capture_ids_survive_refocus_and_never_wrap() {
        let mut inbox = Inbox::default();
        let now = Instant::now();
        for n in 1..=2 {
            assert_eq!(inbox.set_view(true), Some(n));
            assert!(inbox.begin_capture(now));
            assert_eq!(inbox.capture_command(true), Some(('M', n, n)));
            assert_eq!(inbox.set_view(false), Some(0));
        }
        inbox.set_view(true);
        inbox.capture_generation = u64::MAX;
        assert!(!inbox.begin_capture(now));
        assert!(inbox.trace.capture.is_none());
        assert!(inbox.capture_command(true).is_none());
    }

    #[test]
    fn diagnostics_categories_are_bounded_and_omit_sensitive_values() {
        let mut inbox = Inbox::default();
        let now = Instant::now();
        let epoch = inbox.set_view(true).unwrap();
        assert!(inbox.begin_capture(now));
        assert!(inbox.capture_command(true).is_some());
        let event = |result| Event::Camera(CameraCheck { phase: "sleep", result, elapsed: 88_888 });
        inbox.accept(epoch, now, event("denied"));
        assert!(inbox.trace.capture.as_ref().unwrap().camera.is_none());
        inbox.accept(epoch, now, Event::Attached);
        for (result, status) in [("denied", "denied"), ("busy", "busy"), ("missing", "missing"),
            ("timeout", "timeout"), ("limited", "limited"), ("unavailable", "unavailable"),
            ("dark", "inconclusive"), ("uncertain", "inconclusive"), ("token", "unavailable"),
            ("person", "completed"), ("clear", "completed")] {
            inbox.accept(epoch, now, event(result));
            let camera = inbox.trace.capture.as_ref().unwrap().camera.unwrap();
            assert_eq!((camera.status, camera.elapsed_ms), (status, 60_000));
        }
        assert!(!inbox.accept_wake_status(b"PSW2 1 1 3 4 3 1 2 1 1 token\n"));
        assert!(!inbox.accept_media_status(b"PSM2 1 1 18 token\n"));
        for code in [1, 7, 13, 25, 27, 28, 30, 31, 32, 36, 37, 38, 39] {
            let line = format!("PSM2 1 1 {code}\n");
            assert!(inbox.accept_media_status(line.as_bytes()));
            assert!(!inbox.accept_media_status(line.as_bytes()));
        }
        for gate in 0..8 {
            assert!(inbox.accept_wake_status(format!("PSW2 1 1 3 4 4 1 {gate} 1 4\n").as_bytes()));
        }
        inbox.accept(epoch, now, sample());
        let detail = parse(b"PS2 1 20 detail motion none 0 wake").unwrap().2;
        inbox.accept(epoch, now, detail);
        assert_eq!(inbox.snapshot(now, Duration::from_secs(1)).camera_check_pending, Some(true));
        let data = serde_json::to_value(inbox.snapshot(now + Duration::from_secs(4), Duration::from_secs(1))).unwrap();
        assert!(data["camera_check_pending"].is_null());
        assert_eq!(data["link"], "Stale");
        assert_eq!(data["last_engineering_report_age_ms"], 4000);
        assert_eq!(data["capture"]["wake"].as_array().unwrap().len(), 4);
        assert_eq!(data["capture"]["media"].as_array().unwrap().len(), 8);
        assert_eq!(data["capture"]["media"][7], "scope_changed");
        assert_eq!(data["capture"]["wake"][3]["learned"], true);
        let encoded = data.to_string();
        for excluded in ["token", "Present", "Away", "Return", "motion", "still", "person", "clear", "PSW2", "PSM2"] {
            assert!(!encoded.contains(excluded), "{excluded}");
        }
        inbox.accept(epoch, now, Event::Lost);
        assert!(inbox.snapshot(now, Duration::from_secs(1)).interrupted);
        inbox.accept(epoch, now, Event::Attached);
        assert!(inbox.snapshot(now, Duration::from_secs(1)).rechecking);
    }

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
