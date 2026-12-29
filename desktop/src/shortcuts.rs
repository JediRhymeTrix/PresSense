use std::collections::BTreeMap;
use std::sync::mpsc::Sender;

use eframe::egui;

use crate::{inputs, platform::Action};

pub fn action_label(label: &str, keys: &BTreeMap<String, String>, action: &str) -> String {
    match keys.get(action).map(|key| key.trim()).filter(|key| !key.is_empty()) {
        Some(key) => format!("{label} · {key}"),
        None => label.to_owned(),
    }
}

pub const OLED:usize=8;
pub const MEDIA: usize = 9;
pub const HDR: usize = 10;
pub const HDR_KEY: &str = "hdr_toggle";
pub const FEATURES: [(&str, &str); 11] = [
    ("pause", "Pause / resume presence monitoring"),
    ("camera_master", "Toggle camera use"),
    ("camera_pre_sleep", "Toggle camera check when I step away"),
    ("camera_pre_wake", "Toggle camera check when I return"),
    ("keep_awake_display", "Toggle keep display awake"),
    ("keep_awake_system", "Toggle keep system awake"),
    ("auto_lock_ms", "Toggle lock on absence"),
    ("away_action", "Toggle presence display sleep"),
    ("oled", "Toggle OLED protection"),
    (crate::profile_fields::MEDIA_ENABLED, "Toggle automatic media pause"),
    (HDR_KEY, "Toggle Dolby Vision"),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Chord {
    bits: u32,
    key: u8,
}

const PUNCTUATION: &[u8] = b"`~-=+[],.;'/\\";
const TAB: u8 = 9;

fn named_key(part: &str) -> Option<u8> {
    Some(match part {
        "TAB" => TAB, "BACKTICK" | "BACKQUOTE" | "GRAVE" => b'`', "TILDE" => b'~',
        "MINUS" => b'-', "EQUALS" => b'=', "PLUS" => b'+', "OPENBRACKET" => b'[',
        "CLOSEBRACKET" => b']', "COMMA" => b',', "PERIOD" => b'.', "SEMICOLON" => b';',
        "QUOTE" => b'\'', "SLASH" => b'/', "BACKSLASH" => b'\\',
        _ => match part.as_bytes() {
            [code] if code.is_ascii_alphanumeric() || PUNCTUATION.contains(code) => *code,
            _ => part.strip_prefix('F')?.parse::<u8>().ok().filter(|n| (1..=12).contains(n))? + 111,
        },
    })
}

#[cfg(any(windows, test))]
fn windows_layout_mapping(scan: i16, modifiers: u32) -> Option<(u32, u32)> {
    if scan == -1 || (scan as u16 >> 8) & !1 != 0 {
        // Avoid binding AltGr/dead-key sequences as ordinary Ctrl+Alt shortcuts.
        return None;
    }
    Some((modifiers | (u32::from(scan as u16 >> 8) << 2), u32::from(scan as u8)))
}

impl Chord {
    fn parse(value: &str) -> Result<Self, &'static str> {
        let mut bits = 0;
        let mut key = None;
        for part in value.trim().to_ascii_uppercase().split('+').map(str::trim) {
            let bit = match part {
                "ALT" | "OPTION" => 1,
                "CTRL" | "CONTROL" => 2,
                "SHIFT" => 4,
                "CMD" | "COMMAND" | "SUPER" | "WIN" => 8,
                _ => {
                    let code = named_key(part).ok_or("Unsupported key for a global shortcut.")?;
                    if key.replace(code).is_some() {
                        return Err("Enter exactly one key.");
                    }
                    continue;
                }
            };
            if bits & bit != 0 {
                return Err("Enter each modifier only once.");
            }
            bits |= bit;
        }
        let key = key.ok_or("Enter a key after the modifiers.")?;
        if bits == 0 || (bits == 4 && key != TAB) {
            return Err("Use a non-Shift modifier for this key, or use Shift+Tab.");
        }
        if (bits == 8 && matches!(key, b'Q' | b'L' | b'W' | TAB)) ||
            (bits & 1 != 0 && key == TAB)
        {
            return Err("Reserved system shortcut.");
        }
        Ok(Self { bits, key })
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) fn validate_chord(value: &str) -> Result<(), &'static str> {
    Chord::parse(value).map(|_| ())
}

#[derive(Default)]
pub struct Recorder {
    active: Option<&'static str>,
    error: Option<&'static str>,
}

impl Recorder {
    pub fn cancel(&mut self) {
        *self = Self::default();
    }

    pub fn capture(&mut self, ui: &mut egui::Ui, action: &'static str, value: &mut String) {
        self.capture_inner(ui, action, value, true);
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn capture_private(&mut self, ui: &mut egui::Ui, action: &'static str, value: &mut String) {
        self.capture_inner(ui, action, value, false);
    }

    fn capture_inner(&mut self, ui: &mut egui::Ui, action: &'static str, value: &mut String, punctuation: bool) {
        let listening = self.active == Some(action);
        let button = ui.button(if listening { "Cancel recording" } else if value.is_empty() {
            "Record shortcut"
        } else { "Change shortcut" });
        if button.clicked() {
            self.cancel();
            if !listening { self.active = Some(action); }
            button.surrender_focus();
            ui.ctx().request_repaint();
        } else if listening {
            if !ui.input(|i| i.focused) || button.clicked_elsewhere() {
                self.cancel();
            } else if let Some((key, mods)) = ui.input(|i| i.events.iter().find_map(|event| match event {
                egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })) {
                ui.input_mut(|input| { input.consume_key(mods, key); });
                if key == egui::Key::Escape {
                    self.cancel();
                } else {
                    let mut parts = Vec::new();
                    if mods.ctrl { parts.push("Ctrl"); }
                    if mods.alt { parts.push("Alt"); }
                    if mods.shift { parts.push("Shift"); }
                    if mods.mac_cmd { parts.push("Cmd"); }
                    parts.push(key.name());
                    let candidate = parts.join("+");
                    match Chord::parse(&candidate) {
                        Ok(chord) if !punctuation && PUNCTUATION.contains(&chord.key) =>
                            self.error = Some("Use standard Settings for punctuation shortcuts."),
                        Ok(_) => { *value = candidate; self.cancel(); }
                        Err(reason) => self.error = Some(reason),
                    }
                }
                ui.ctx().request_repaint();
            }
        }
        if self.active == Some(action) {
            ui.label(if !punctuation {
                "Listening. Try Shift+Tab or Ctrl/Alt with a letter, digit or function key. Esc cancels."
            } else if cfg!(windows) {
                "Listening. Try Shift+Tab or Ctrl/Alt with a letter, digit, punctuation or function key. Esc cancels."
            } else { "Listening. Try Shift+Tab or a modified letter, digit, punctuation or function key. Esc cancels." });
            if let Some(reason) = self.error { ui.colored_label(egui::Color32::YELLOW, reason); }
        }
        if !value.is_empty() {
            ui.strong(value.as_str());
            if ui.small_button("Clear").clicked() { self.cancel(); value.clear(); }
        }
    }
}

#[test]
fn pointer_capture_tracks_the_selected_row() {
    use egui::{Event, Key, Modifiers, PointerButton, Pos2};
    let ctx = egui::Context::default();
    let mut values = [String::new(), String::new()];
    let mut point = Pos2::ZERO;
    let mut recorder = Recorder::default();
    const BINDINGS_FOR_TEST: [&str; 2] = ["input_1", "input_cycle_1"];
    for frame in 0..=9 {
        let mut input = egui::RawInput::default();
        if frame == 1 || frame == 2 {
            input.events.push(Event::PointerMoved(point));
            input.events.push(Event::PointerButton {
                pos: point, button: PointerButton::Primary, pressed: frame == 1, modifiers: Modifiers::NONE,
            });
        }
        if frame == 5 || frame == 6 {
            input.events.push(Event::Key {
                key: if frame == 5 { Key::F13 } else { Key::F9 }, physical_key: None, pressed: true, repeat: false,
                modifiers: Modifiers { ctrl: true, alt: true, ..Default::default() },
            });
        }
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if frame >= 4 { ui.label("Scan complete"); }
                for (index, value) in values.iter_mut().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Shortcut");
                        if index == 1 && frame == 0 { point = ui.cursor().min + egui::vec2(10., 8.); }
                        recorder.capture(ui, BINDINGS_FOR_TEST[index], value);
                    });
                }
            });
        });
        if (2..=5).contains(&frame) { assert_eq!(recorder.active, Some("input_cycle_1")); }
        if frame == 5 { assert!(recorder.error.is_some()); }
        if frame >= 6 { assert!(recorder.active.is_none()); assert_eq!(values[1], "Ctrl+Alt+F9"); }
    }
    assert_eq!(values, ["", "Ctrl+Alt+F9"]);
}

#[test]
fn recorder_accepts_shift_tab_and_escape_discards_a_draft() {
    use egui::{Event, Key, Modifiers};
    let ctx = egui::Context::default();
    let mut recorder = Recorder { active: Some("pause"), error: None };
    let mut value = String::new();
    for (key, modifiers) in [(Key::Tab, Modifiers::SHIFT), (Key::Escape, Modifiers::NONE)] {
        recorder.active = Some("pause");
        let mut input = egui::RawInput::default();
        input.events.push(Event::Key {
            key, physical_key: Some(key), pressed: true, repeat: false, modifiers,
        });
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| recorder.capture(ui, "pause", &mut value));
        });
        assert_eq!(value, "Shift+Tab");
        assert!(recorder.active.is_none());
    }
}

pub fn supported(index: usize) -> bool {
    crate::platform::SUPPORTED && index < FEATURES.len() && (index != OLED || cfg!(windows))
        && (index != MEDIA || crate::profile_fields::media_session_eligible())
        && (index != HDR || cfg!(windows))
}

const ACTION_COUNT: usize = FEATURES.len() + inputs::BINDINGS.len();

fn action_item(index: usize) -> (&'static str, &'static str) {
    if index < FEATURES.len() { FEATURES[index] } else { inputs::BINDINGS[index - FEATURES.len()] }
}

fn validate_impl(
    values: &BTreeMap<String, String>,
    platform_only: bool,
) -> Result<Vec<(usize, Chord)>, String> {
    let mut seen = BTreeMap::new();
    let mut bindings = Vec::new();
    for index in 0..ACTION_COUNT {
        let (key, title) = action_item(index);
        if platform_only && (!crate::platform::SUPPORTED || (index < FEATURES.len() && !supported(index))) {
            continue;
        }
        let Some(value) = values
            .get(key)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        let chord = Chord::parse(value).map_err(|reason| format!("{title}. {reason}"))?;
        if let Some(earlier) = seen.insert(chord, title) {
            return Err(format!("{title} conflicts with {earlier}."));
        }
        bindings.push((index, chord));
    }
    Ok(bindings)
}

pub fn validate(values: &BTreeMap<String, String>) -> Result<(), String> {
    validate_impl(values, true).map(|_| ())
}

fn activation(id: usize, input_epoch: u64) -> Action {
    if id < FEATURES.len() {
        Action::Shortcut(id)
    } else {
        Action::Input(input_epoch, id - FEATURES.len())
    }
}

// Windows assigns each staged reservation an ID never reused by the live
// registrar. An enqueued WM_HOTKEY from before activation is *not* consent
// to invoke the newly saved shortcut.
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[allow(dead_code)]
mod handoff {
    use std::sync::{Arc, atomic::{AtomicU64, Ordering}};
    const REVOKED: u64 = 1;
    const PENDING: u64 = 0;
    const ACTIVE: u64 = 2;

    #[derive(Clone, Default)]
    pub(super) struct Reservation(Arc<AtomicU64>);

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum State { Pending, Revoked, Active(u64) }

    impl Reservation {
        pub(super) fn state(&self) -> State {
            match self.0.load(Ordering::Acquire) {
                PENDING => State::Pending,
                REVOKED => State::Revoked,
                value => State::Active(value >> 2),
            }
        }

        pub(super) fn activate(&self, tick: u64) {
            let _ = self.0.compare_exchange(PENDING, (tick << 2) | ACTIVE,
                Ordering::AcqRel, Ordering::Acquire);
        }

        pub(super) fn revoke(&self) {
            let _ = self.0.compare_exchange(PENDING, REVOKED, Ordering::AcqRel, Ordering::Acquire);
        }
    }

    pub(super) fn follows(when: u32, now: u64, activation: u64) -> bool {
        // Reconstruct the nearest past tick from MSG.time and full uptime.
        // Keep this check even after a later message wins: Windows can put
        // WM_HOTKEY at the head of the queue, ahead of a still-queued old key.
        let elapsed = u64::from((now as u32).wrapping_sub(when));
        now.checked_sub(elapsed).is_some_and(|message| message > activation)
    }

    #[cfg(test)]
    #[test]
    fn reservation_cannot_activate_after_revocation_or_emit_queued_hotkeys() {
        let canceled = Reservation::default();
        canceled.revoke();
        canceled.activate(100);
        assert_eq!(canceled.state(), State::Revoked);
        let accepted = Reservation::default();
        let edge = u64::from(u32::MAX);
        accepted.activate(edge);
        accepted.revoke();
        assert_eq!(accepted.state(), State::Active(edge));
        assert!(!follows(u32::MAX - 1, edge + 2, edge));
        assert!(!follows(u32::MAX, edge + 2, edge));
        assert!(follows(0, edge + 2, edge));
        assert!(!follows(u32::MAX - 1, edge + 2, edge));
        assert!(follows(37, edge + 138, edge));
    }
}

#[cfg(windows)]
pub(crate) fn hdr_activation(index: usize, epoch: Option<u64>, registration: Option<(u64, i32)>) -> Option<Action> {
    (index == HDR).then_some(epoch).flatten().map(|epoch| Action::HdrHotkey { epoch, registration })
}

pub(crate) fn without_dormant_hdr(keys: &mut BTreeMap<String, String>, eligible: bool) {
    if !eligible { keys.remove(HDR_KEY); }
}

pub struct Shortcuts {
    _native: native::Registered,
}

impl Shortcuts {
    pub fn register(
        values: &BTreeMap<String, String>,
        ctx: &egui::Context,
        output: Sender<Action>,
        route: crate::platform::WindowRoute,
        input_epoch: u64,
        hdr_epoch: Option<u64>,
    ) -> Result<Option<Self>, String> {
        let bindings = validate_impl(values, true)?;
        if bindings.is_empty() {
            return Ok(None);
        }
        let repaint = ctx.clone();
        #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
        let registered = {
            let _ = input_epoch; // Windows carries the actual registrar token instead.
            native::Registered::new(&bindings, move |index, actor, token| {
                if index == HDR {
                    if let Some(action) = hdr_activation(index, hdr_epoch, Some((actor, token))) {
                        route.dispatch(&repaint, &output, action);
                    }
                } else {
                    route.dispatch(&repaint, &output, Action::RegisteredShortcut { index, actor, token });
                }
            })
        };
        #[cfg(not(all(windows, any(debug_assertions, pressense_transient))))]
        let registered = native::Registered::new(&bindings, move |id| {
            #[cfg(windows)]
            if id == HDR {
                if let Some(action) = hdr_activation(id, hdr_epoch, None) { route.dispatch(&repaint, &output, action); }
                return;
            }
            let _ = hdr_epoch;
            route.dispatch(&repaint, &output, activation(id, input_epoch));
        });
        registered.map(|native| Some(Self { _native: native }))
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn accepts_registered(&self, index: usize, actor: u64, token: i32) -> bool {
        self._native.accepts(index, actor, token)
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn input_registered(&self, slot: usize) -> bool {
        self._native.currently_registered(FEATURES.len() + slot)
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn registrar_id(&self) -> u64 { self._native.actor_id() }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn registered_mask(&self) -> u16 { self._native.registered_mask() }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn start_empty(
        ctx: &egui::Context, output: Sender<Action>, route: crate::platform::WindowRoute, until: std::time::Instant, hdr_epoch: Option<u64>,
    ) -> Result<Self, String> {
        let repaint = ctx.clone();
        let native = native::Registered::start_empty(until, move |index, actor, token| {
            if index == HDR {
                if let Some(action) = hdr_activation(index, hdr_epoch, Some((actor, token))) {
                    route.dispatch(&repaint, &output, action);
                }
            } else {
                route.dispatch(&repaint, &output, Action::RegisteredShortcut { index, actor, token });
            }
        })?;
        Ok(Self { _native: native })
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn retire_unpublished(mut self) { self._native.detach(); }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn registrar_handle(&self) -> Registrar {
        Registrar(self._native.handle())
    }

}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) struct Registrar(native::Registrar);

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl Registrar {
    pub(crate) fn reserve_monitor_group(&self, actions: &[usize], until: std::time::Instant,
        wake: impl Fn() + Send + Sync + 'static) -> Result<MonitorReservation, String>
    {
        let mut group = self.0.reserve_input_group(actions.to_vec(), until, std::sync::Arc::new(wake))?;
        group.recv(until)?;
        Ok(MonitorReservation(group))
    }

    pub(crate) fn reserve(&self, index: usize, target: &BTreeMap<String, String>) -> Result<ScopedRegistration, String> {
        if index >= FEATURES.len() || !supported(index) { return Err("This shortcut is not available.".into()); }
        let chord = validate_impl(target, true)?.into_iter().find(|(action, _)| *action == index)
            .map(|(_, chord)| chord);
        self.0.reserve(index, chord).map(ScopedRegistration)
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) struct MonitorReservation(native::InputGroupCandidate);

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl MonitorReservation {
    pub(crate) fn actor(&self) -> u64 { self.0.actor() }
    pub(crate) fn begin_write(&self, now: std::time::Instant) -> bool { self.0.begin_write(now) }
    pub(crate) fn publish(self, now: std::time::Instant) -> Option<MonitorReceipt> {
        self.0.finish(true, now).map(MonitorReceipt)
    }
    pub(crate) fn cancel(self, now: std::time::Instant) -> Option<MonitorReceipt> {
        self.0.cancel(now).map(MonitorReceipt)
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) struct MonitorReceipt(native::InputGroupReceipt);

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl MonitorReceipt {
    pub(crate) fn until(&self) -> std::time::Instant { self.0.until() }
    pub(crate) fn poll(&mut self, now: std::time::Instant) -> Option<Result<(usize, usize), &'static str>> {
        self.0.poll(now)
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) struct ScopedRegistration(native::Candidate);

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl ScopedRegistration {
    pub(crate) fn wait(&mut self, until: std::time::Instant) -> Result<(), String> { self.0.recv(until) }
    pub(crate) fn available(&self) -> bool { self.0.available() }
    pub(crate) fn activate(self) -> bool { self.0.activate() }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod native {
    use super::Chord;
    pub struct Registered;
    impl Registered {
        pub fn new(
            _: &[(usize, Chord)],
            _: impl Fn(usize) + Send + 'static,
        ) -> Result<Self, String> {
            Err("Global shortcuts are available on Windows and macOS.".into())
        }
    }
}

#[cfg(windows)]
mod native {
    use super::{action_item, windows_layout_mapping, Chord, PUNCTUATION};
    use std::{ffi::c_void, ptr, sync::mpsc, thread};
    #[cfg(any(debug_assertions, pressense_transient))]
    use super::{handoff::{Reservation, State}, FEATURES};
    #[cfg(any(debug_assertions, pressense_transient))]
    use std::sync::{Arc, atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering}};
    #[cfg(any(debug_assertions, pressense_transient))]
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    #[cfg(any(debug_assertions, pressense_transient))]
    use windows_sys::Win32::{System::Threading::SetEvent,
        UI::WindowsAndMessaging::{MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT}};


    #[repr(C)]
    struct Message {
        window: *mut c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        point: [i32; 2],
        private: u32,
    }
    const QUIT: u32 = 0x0012;
    const HOTKEY: u32 = 0x0312;
    type Mapped = (u32, u32);

    #[cfg(any(debug_assertions, pressense_transient))]
    struct Request {
        action: usize,
        desired: Option<Chord>,
        input_turnover: bool,
        lease: Reservation,
        reply: mpsc::SyncSender<Result<i32, String>>,
        terminal: Option<SettlementReporter>,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl Request {
        fn settle_input(&self, value: InputSettlement) {
            if let Some(report) = &self.terminal {
                if report.send.try_send(value).is_ok() { (report.wake)(); }
            }
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    struct SettlementReporter {
        send: mpsc::SyncSender<InputSettlement>,
        wake: Arc<dyn Fn() + Send + Sync>,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum InputSettlement { Activated, Restored, Unchanged, Unavailable }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(super) struct InputReceipt {
        result: mpsc::Receiver<InputSettlement>,
        until: std::time::Instant,
        resolved: bool,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl InputReceipt {
        // Never block the owner pump. None means a worker is still retiring;
        // timeout/disconnect is not evidence that the old key was restored.
        pub(super) fn poll(&mut self, now: std::time::Instant) -> Option<Result<InputSettlement, &'static str>> {
            if self.resolved { return None; }
            let result = if now >= self.until { Err("Shortcut registrar did not confirm in time.") }
                else { match self.result.try_recv() {
                    Ok(value) => Ok(value),
                    Err(mpsc::TryRecvError::Disconnected) => Err("Shortcut registrar closed before confirming."),
                    Err(mpsc::TryRecvError::Empty) => return None,
                } };
            self.resolved = true;
            Some(result)
        }
    }

    // Monotone Windows registration IDs prevent a queued message from an
    // abandoned candidate being mistaken for a later registration.
    #[cfg(any(debug_assertions, pressense_transient))]
    struct Pending {
        request: Request,
        registration: Option<(i32, Mapped)>,
        previous: Option<i32>,
        alias: bool,
        input_recovery: Option<i32>,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(super) struct Candidate {
        wake: Arc<Wake>,
        lease: Reservation,
        reply: mpsc::Receiver<Result<i32, String>>,
        actor: Arc<Actor>,
        index: usize,
        staged: Option<i32>,
        terminal: Option<mpsc::Receiver<InputSettlement>>,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl Candidate {
        pub(super) fn settle_input(mut self, committed: bool, until: std::time::Instant) -> Option<InputReceipt> {
            let result = self.terminal.take()?;
            if committed { let _ = self.activate(); } else { drop(self); }
            let until = until.min(std::time::Instant::now() + std::time::Duration::from_secs(1));
            Some(InputReceipt { result, until, resolved: false })
        }

        pub(super) fn recv(&mut self, until: std::time::Instant) -> Result<(), String> {
            self.staged = Some(self.reply.recv_timeout(until.saturating_duration_since(std::time::Instant::now()))
                .map_err(|_| "Shortcut registration timed out.".to_owned())??);
            Ok(())
        }

        pub(super) fn available(&self) -> bool {
            self.staged.is_some() && self.actor.alive.load(Ordering::Acquire)
                && self.lease.state() == State::Pending
        }

        pub(super) fn activate(self) -> bool {
            if !self.available() { return false; }
            let Some(token) = self.staged else { return false; };
            self.actor.active[self.index].store(token, Ordering::Release);
            self.lease.activate(unsafe { GetTickCount64() });
            self.actor.alive.load(Ordering::Acquire)
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl Drop for Candidate {
        fn drop(&mut self) {
            // Already committed tickets cannot be revoked by dropping the receipt.
            self.lease.revoke();
            self.wake.signal();
        }
    }

    fn map_key(index: usize, chord: Chord) -> Result<Mapped, String> {
        let title = action_item(index).1;
        if chord.bits & 8 != 0 || chord.key == 123 {
            return Err(format!("{title}: reserved by Windows."));
        }
        if PUNCTUATION.contains(&chord.key) {
            let layout = unsafe { GetKeyboardLayout(0) };
            let scan = unsafe { VkKeyScanExW(u16::from(chord.key), layout) };
            windows_layout_mapping(scan, chord.bits)
                .ok_or_else(|| format!("{title}: unsupported key on the active keyboard layout."))
        } else {
            Ok((chord.bits, u32::from(chord.key)))
        }
    }

    fn register_key(index: usize, id: i32, (mods, key): Mapped) -> Result<(), String> {
        if unsafe { RegisterHotKey(ptr::null_mut(), id, mods | 0x4000, key) } != 0 { return Ok(()); }
        let error = unsafe { GetLastError() };
        let title = action_item(index).1;
        Err(if error == 1409 { format!("{title}: shortcut is already occupied.") }
            else { format!("{title}: Windows refused registration (error {error}).") })
    }

    type RegisteredKey = (i32, usize, Mapped, Option<u64>);

    #[cfg(any(debug_assertions, pressense_transient))]
    fn reserve(
        request: Request, held: &[RegisteredKey], sequence: &mut i32,
        register: impl FnOnce(usize, i32, Mapped) -> Result<(), String>,
        unregister: impl FnOnce(i32),
    ) -> Option<Pending> {
        if request.lease.state() != State::Pending { return None; }
        if request.action >= FEATURES.len() {
            let _ = request.reply.send(Err("Unknown shortcut action.".into()));
            return None;
        }
        let previous = held.iter().find(|entry| entry.1 == request.action);
        let registration = (|| match request.desired {
            None => Ok(None),
            Some(chord) => {
                let key = map_key(request.action, chord)?;
                if previous.is_some_and(|entry| entry.2 == key) { return Ok(None); }
                if held.iter().any(|entry| entry.2 == key) {
                    return Err("This shortcut conflicts with another registered action.".into());
                }
                if *sequence >= 0xbfff {
                    return Err("Reopen PresSense to continue editing shortcuts.".into());
                }
                let id = *sequence;
                *sequence += 1;
                register(request.action, id, key)?;
                Ok(Some((id, key)))
            }
        })();
        match registration {
            Ok(registration) => {
                let alias = request.desired.is_some() && registration.is_none();
                let token = registration.map(|(id, _)| id)
                    .or_else(|| previous.filter(|_| alias).map(|entry| entry.0)).unwrap_or(-1);
                if request.reply.send(Ok(token)).is_err() {
                    if let Some((id, _)) = registration { unregister(id); }
                    return None;
                }
                Some(Pending { request, registration, previous: previous.map(|entry| entry.0), alias, input_recovery: None })
            }
            Err(error) => { let _ = request.reply.send(Err(error)); None }
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    fn settle(pending: &mut Option<Pending>, held: &mut Vec<RegisteredKey>, unregister: impl FnOnce(i32)) {
        let Some(wait) = pending.as_ref() else { return; };
        let state = wait.request.lease.state();
        if state == State::Pending { return; }
        let Some(wait) = pending.take() else { return; };
        if let State::Active(tick) = state {
            if !wait.alias {
                if let Some(previous) = wait.previous {
                    held.retain(|entry| entry.0 != previous);
                    unregister(previous);
                }
                if let Some((id, key)) = wait.registration {
                    held.push((id, wait.request.action, key, Some(tick)));
                }
            }
        } else if let Some((id, _)) = wait.registration {
            unregister(id);
        }
    }

    /// Plans a same-chord transfer for one affected input binding. Win32
    /// will not reserve the same chord twice. Both candidate and possible
    /// fallback use fresh IDs, so a queued old message is never accepted.
    /// This primitive is not used by a live config commit yet.
    #[cfg(any(debug_assertions, pressense_transient))]
    #[derive(Debug, PartialEq, Eq)]
    enum TokenTurnover {
        Prepared { candidate: i32, recovery: i32 },
        Restored(i32),
        Unavailable,
        Unchanged,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    fn turn_over_input_token(
        actor: &Actor, binding: RegisteredKey, sequence: &mut i32,
        unregister: impl FnOnce(i32) -> bool,
        mut register: impl FnMut(usize, i32, Mapped) -> bool,
    ) -> TokenTurnover {
        let (old, action, key, _) = binding;
        let reserved = *sequence;
        let Some(recovery) = reserved.checked_add(1).filter(|next| *next < 0xbfff)
            else { return TokenTurnover::Unchanged; };
        if action < FEATURES.len() || reserved < super::ACTION_COUNT as i32 || !actor.accepts(action, actor.id, old)
        {
            return TokenTurnover::Unchanged;
        }
        *sequence = recovery + 1;
        // The owner can no longer consume a prior-generation input action.
        actor.active[action].store(-1, Ordering::Release);
        if !unregister(old) {
            actor.active[action].store(old, Ordering::Release);
            return TokenTurnover::Unchanged;
        }
        if register(action, reserved, key) {
            // The actual reservation remains muted until durable commit.
            TokenTurnover::Prepared { candidate: reserved, recovery }
        } else if register(action, recovery, key) {
            // Same old route, but never the old native message identity.
            TokenTurnover::Restored(recovery)
        } else {
            TokenTurnover::Unavailable
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    struct InputTransferGroup(Vec<InputTransfer>);

    #[cfg(any(debug_assertions, pressense_transient))]
    struct InputTransfer {
        action: usize,
        key: Mapped,
        candidate: i32,
        recovery: i32,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum InputPublish { Commit, Rollback, LeaveUnbound }

    /// The owner fences disk replacement before the registrar may restore
    /// any old route. Expiry or abandonment after that fence can only leave
    /// affected chords inactive, since disk/controller settlement is unknown.
    #[cfg(any(debug_assertions, pressense_transient))]
    struct InputCommitFence {
        state: std::sync::atomic::AtomicU8,
        admit_until: std::time::Instant,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl InputCommitFence {
        const STAGED: u8 = 0;
        const WRITING: u8 = 1;
        const ACTIVATE: u8 = 2;
        const RESTORE: u8 = 3;
        const UNBOUND: u8 = 4;

        fn new(admit_until: std::time::Instant) -> Self {
            Self { state: std::sync::atomic::AtomicU8::new(Self::STAGED), admit_until }
        }

        fn writing_until(&self) -> std::time::Instant {
            self.admit_until + std::time::Duration::from_secs(1)
        }

        fn begin_write(&self, now: std::time::Instant) -> bool {
            now < self.admit_until && self.state.compare_exchange(Self::STAGED, Self::WRITING,
                Ordering::AcqRel, Ordering::Acquire).is_ok()
        }

        fn complete_write(&self, committed: bool, now: std::time::Instant) -> bool {
            let next = if now >= self.writing_until() { Self::UNBOUND }
                else if committed { Self::ACTIVATE } else { Self::RESTORE };
            self.state.compare_exchange(Self::WRITING, next, Ordering::AcqRel, Ordering::Acquire).is_ok()
                && next != Self::UNBOUND
        }

        fn abandon(&self) {
            let _ = self.state.fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| match current {
                Self::STAGED => Some(Self::RESTORE),
                Self::WRITING => Some(Self::UNBOUND),
                _ => None,
            });
        }

        fn read(&self, now: std::time::Instant) -> Result<InputPublish, std::time::Instant> {
            let _ = self.state.fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| match current {
                Self::STAGED if now >= self.admit_until => Some(Self::RESTORE),
                Self::WRITING if now >= self.writing_until() => Some(Self::UNBOUND),
                _ => None,
            });
            match self.state.load(Ordering::Acquire) {
                Self::STAGED => Err(self.admit_until),
                Self::WRITING => Err(self.writing_until()),
                Self::ACTIVATE => Ok(InputPublish::Commit),
                Self::RESTORE => Ok(InputPublish::Rollback),
                _ => Ok(InputPublish::LeaveUnbound),
            }
        }
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn input_hotkeys_fence_restores_only_before_writing_or_after_known_failed_replace() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let until = now + Duration::from_secs(1);
        let unused = InputCommitFence::new(until);
        assert_eq!(unused.read(now), Err(until));
        assert_eq!(unused.read(until), Ok(InputPublish::Rollback));
        assert!(!unused.begin_write(until));

        let interrupted = InputCommitFence::new(until);
        assert!(interrupted.begin_write(now));
        assert_eq!(interrupted.read(until), Err(until + Duration::from_secs(1)));
        assert_eq!(interrupted.read(until + Duration::from_secs(1)), Ok(InputPublish::LeaveUnbound));
        assert!(!interrupted.complete_write(true, until + Duration::from_secs(1)));
        interrupted.abandon();
        assert_eq!(interrupted.read(until), Ok(InputPublish::LeaveUnbound));

        let canceled = InputCommitFence::new(until);
        assert!(canceled.begin_write(now));
        canceled.abandon();
        assert_eq!(canceled.read(now), Ok(InputPublish::LeaveUnbound));

        let failed = InputCommitFence::new(until);
        assert!(failed.begin_write(now));
        assert!(failed.complete_write(false, until));
        assert_eq!(failed.read(until), Ok(InputPublish::Rollback));

        let saved = InputCommitFence::new(until);
        assert!(saved.begin_write(now));
        assert!(saved.complete_write(true, until));
        assert_eq!(saved.read(until), Ok(InputPublish::Commit));
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct InputGroupSettlement {
        active: usize,
        unavailable: usize,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum InputGroupError {
        InvalidSet,
        MissingRegistration,
        TokenExhausted,
        Rollback(InputGroupSettlement),
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    struct GroupRequest {
        actions: Vec<usize>,
        fence: Arc<InputCommitFence>,
        ready: mpsc::SyncSender<Result<(), InputGroupError>>,
        report: mpsc::SyncSender<InputGroupSettlement>,
        wake_owner: Arc<dyn Fn() + Send + Sync>,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    struct NativeInputGroup {
        group: Option<InputTransferGroup>,
        request: GroupRequest,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl NativeInputGroup {
        fn timeout(&self, now: std::time::Instant) -> u32 {
            match self.request.fence.read(now) {
                Ok(_) => 0,
                Err(until) => {
                    let ns = until.saturating_duration_since(now).as_nanos();
                    ((ns + 999_999) / 1_000_000).min(u128::from(u32::MAX - 1)) as u32
                }
            }
        }

        fn settle(&mut self, actor: &Actor, held: &mut Vec<RegisteredKey>) -> bool {
            let Ok(decision) = self.request.fence.read(std::time::Instant::now()) else { return false; };
            if let Some(group) = self.group.take() {
                let outcome = group.finish(decision, actor, held, || unsafe { GetTickCount64() },
                    |action, token, key| register_key(action, token, key).is_ok(),
                    |id| unsafe { UnregisterHotKey(ptr::null_mut(), id) != 0 });
                if self.request.report.try_send(outcome).is_ok() { (self.request.wake_owner)(); }
            }
            true
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl Drop for NativeInputGroup {
        fn drop(&mut self) {
            // This object is never moved off its native registration thread.
            // Actor exit/unwind retires every unpublished key, including
            // keys absent from the ordinary registered vector.
            if let Some(group) = self.group.take() {
                let outcome = group.retire_on_actor_exit(unregister_key);
                if self.request.report.try_send(outcome).is_ok() { (self.request.wake_owner)(); }
            }
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(super) struct InputGroupCandidate {
        fence: Arc<InputCommitFence>,
        actor: Arc<Actor>,
        wake: Arc<Wake>,
        staged: bool,
        ready: mpsc::Receiver<Result<(), InputGroupError>>,
        receipt: Option<mpsc::Receiver<InputGroupSettlement>>,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl InputGroupCandidate {
        pub(super) fn recv(&mut self, until: std::time::Instant) -> Result<(), String> {
            let until = until.min(self.fence.admit_until);
            self.ready.recv_timeout(until.saturating_duration_since(std::time::Instant::now()))
                .map_err(|_| "Monitor shortcut reservation timed out.".to_owned())?
                .map_err(|error| match error {
                    InputGroupError::InvalidSet => "No valid monitor shortcuts could be reserved.".to_owned(),
                    InputGroupError::MissingRegistration => "A required monitor shortcut is not registered. Use standard Settings.".to_owned(),
                    InputGroupError::TokenExhausted => "Relaunch PresSense to continue editing monitor shortcuts.".to_owned(),
                    InputGroupError::Rollback(outcome) => if outcome.unavailable == 0 {
                        "Could not reserve every monitor shortcut. The previous shortcuts were restored.".into()
                    } else {
                        "No settings changed, but Windows could not restore every shortcut.".into()
                    },
                })?;
            self.staged = true;
            Ok(())
        }

        pub(super) fn actor(&self) -> u64 { self.actor.id }

        pub(super) fn begin_write(&self, now: std::time::Instant) -> bool {
            if !self.staged || !self.actor.alive.load(Ordering::Acquire) || !self.fence.begin_write(now) { return false; }
            self.wake.signal();
            true
        }

        pub(super) fn finish(mut self, committed: bool, now: std::time::Instant) -> Option<InputGroupReceipt> {
            self.fence.complete_write(committed, now);
            self.wake.signal();
            Some(InputGroupReceipt { result: self.receipt.take()?, until: now + std::time::Duration::from_secs(1), resolved: false })
        }

        pub(super) fn cancel(mut self, now: std::time::Instant) -> Option<InputGroupReceipt> {
            self.fence.abandon();
            self.wake.signal();
            Some(InputGroupReceipt { result: self.receipt.take()?, until: now + std::time::Duration::from_secs(1), resolved: false })
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl Drop for InputGroupCandidate {
        fn drop(&mut self) {
            self.fence.abandon();
            self.wake.signal();
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(super) struct InputGroupReceipt {
        result: mpsc::Receiver<InputGroupSettlement>,
        until: std::time::Instant,
        resolved: bool,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl InputGroupReceipt {
        pub(super) fn until(&self) -> std::time::Instant { self.until }

        pub(super) fn poll(&mut self, now: std::time::Instant) -> Option<Result<(usize, usize), &'static str>> {
            if self.resolved { return None; }
            let result = if now >= self.until { Err("Shortcut readiness could not be confirmed in time.") }
                else { match self.result.try_recv() {
                    Ok(value) => Ok((value.active, value.unavailable)),
                    Err(mpsc::TryRecvError::Disconnected) => Err("Shortcut registrar stopped before confirming."),
                    Err(mpsc::TryRecvError::Empty) => return None,
                }};
            self.resolved = true;
            Some(result)
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl InputTransferGroup {
        fn prepare(
            actor: &Actor, held: &mut Vec<RegisteredKey>, actions: &[usize], sequence: &mut i32,
            now: impl Fn() -> u64, mut register: impl FnMut(usize, i32, Mapped) -> bool,
            mut unregister: impl FnMut(i32) -> bool,
        ) -> Result<Self, InputGroupError> {
            // Validate the complete affected set before changing a single key.
            let mut original = Vec::new();
            if actions.is_empty() || actions.len() > crate::inputs::SLOTS * 2 {
                return Err(InputGroupError::InvalidSet);
            }
            for (index, &action) in actions.iter().enumerate() {
                if action < FEATURES.len() || actions[..index].contains(&action) {
                    return Err(InputGroupError::InvalidSet);
                }
                let Some(binding) = held.iter().copied().find(|entry|
                    entry.1 == action && actor.accepts(action, actor.id, entry.0))
                else { return Err(InputGroupError::MissingRegistration); };
                original.push(binding);
            }
            let Some(last) = sequence.checked_add((original.len() * 2) as i32) else {
                return Err(InputGroupError::TokenExhausted);
            };
            if last > 0xbfff || *sequence < super::ACTION_COUNT as i32 {
                return Err(InputGroupError::TokenExhausted);
            }
            let mut group = Self(Vec::with_capacity(original.len()));
            for binding in original {
                let (old, action, key, _) = binding;
                match turn_over_input_token(actor, binding, sequence, &mut unregister, &mut register) {
                    TokenTurnover::Prepared { candidate, recovery } => {
                        held.retain(|entry| entry.0 != old);
                        group.0.push(InputTransfer { action, key, candidate, recovery });
                    }
                    failed => {
                        match failed {
                            TokenTurnover::Restored(token) => {
                                held.retain(|entry| entry.0 != old);
                                held.push((token, action, key, Some(now())));
                                actor.active[action].store(token, Ordering::Release);
                            }
                            TokenTurnover::Unavailable => held.retain(|entry| entry.0 != old),
                            _ => {}
                        }
                        let _ = group.finish(InputPublish::Rollback, actor, held, now, register, unregister);
                        let active = actions.iter().filter(|&&requested|
                            held.iter().any(|entry| entry.1 == requested && actor.accepts(requested, actor.id, entry.0))).count();
                        return Err(InputGroupError::Rollback(InputGroupSettlement { active, unavailable: actions.len() - active }));
                    }
                }
            }
            Ok(group)
        }

        fn retire_on_actor_exit(self, mut unregister: impl FnMut(i32)) -> InputGroupSettlement {
            let unavailable = self.0.len();
            for item in self.0 { unregister(item.candidate); }
            InputGroupSettlement { active: 0, unavailable }
        }

        fn finish(self, decision: InputPublish, actor: &Actor, held: &mut Vec<RegisteredKey>,
            now: impl Fn() -> u64, mut register: impl FnMut(usize, i32, Mapped) -> bool,
            mut unregister: impl FnMut(i32) -> bool,
        ) -> InputGroupSettlement {
            let total = self.0.len();
            let activate = decision == InputPublish::Commit && actor.alive.load(Ordering::Acquire)
                && self.0.iter().all(|item| actor.active[item.action].load(Ordering::Acquire) < 0);
            let mut active = 0;
            let activated_at = now();
            for item in self.0 {
                let InputTransfer { action, key, candidate, recovery } = item;
                if activate {
                    held.push((candidate, action, key, Some(activated_at)));
                    actor.active[action].store(candidate, Ordering::Release);
                    active += 1;
                } else if !unregister(candidate) {
                    // Still owned by the actor, but permanently muted and
                    // tracked for eventual cleanup. Never authorize it.
                    held.push((candidate, action, key, Some(u64::MAX)));
                } else if decision == InputPublish::Rollback && actor.alive.load(Ordering::Acquire)
                    && register(action, recovery, key)
                {
                    held.push((recovery, action, key, Some(now())));
                    actor.active[action].store(recovery, Ordering::Release);
                    active += 1;
                }
            }
            InputGroupSettlement { active, unavailable: total - active }
        }
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn input_hotkeys_group_rolls_back_both_routes_on_second_reservation_failure() {
        let direct = super::FEATURES.len();
        let cycle = direct + crate::inputs::SLOTS;
        let unrelated = direct + 1;
        let actor = Actor::new();
        for (action, token) in [(direct, 11), (cycle, 12), (unrelated, 13)] {
            actor.active[action].store(token, Ordering::Release);
        }
        let mut held = vec![(11, direct, (1, 65), None), (12, cycle, (1, 66), None),
            (13, unrelated, (1, 67), None)];
        let mut sequence = 200;
        let result = InputTransferGroup::prepare(&actor, &mut held, &[direct, cycle], &mut sequence, || 100,
            |_, token, _| token != 202, |token| matches!(token, 11 | 12 | 200));
        assert!(matches!(result, Err(InputGroupError::Rollback(InputGroupSettlement { active: 2, unavailable: 0 }))));
        assert!(actor.accepts(direct, actor.id, 201) && actor.accepts(cycle, actor.id, 203));
        assert!(!actor.accepts(direct, actor.id, 11) && !actor.accepts(cycle, actor.id, 12));
        assert!(actor.accepts(unrelated, actor.id, 13));
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn input_hotkeys_group_distinguishes_preflight_and_reports_failed_recovery_without_skipping_prior() {
        let first = super::FEATURES.len();
        let second = first + 1;
        let other = second + 1;
        let actor = Actor::new();
        actor.active[first].store(11, Ordering::Release);
        actor.active[other].store(13, Ordering::Release);
        let mut held = vec![(11, first, (1, 65), None), (13, other, (1, 67), None)];
        let mut sequence = 200;
        assert!(matches!(InputTransferGroup::prepare(&actor, &mut held, &[first, second], &mut sequence,
            || 100, |_, _, _| panic!("preflight before reserving"), |_| panic!("preflight before unregistering")),
            Err(InputGroupError::MissingRegistration)));
        assert!(matches!(InputTransferGroup::prepare(&actor, &mut held, &[first, first], &mut sequence,
            || 100, |_, _, _| panic!("duplicate action"), |_| panic!("duplicate action")),
            Err(InputGroupError::InvalidSet)));
        actor.active[second].store(12, Ordering::Release);
        held.push((12, second, (1, 66), None));
        let result = InputTransferGroup::prepare(&actor, &mut held, &[first, second], &mut sequence, || 110,
            |_, token, _| matches!(token, 200 | 201), |_| true);
        assert!(matches!(result, Err(InputGroupError::Rollback(InputGroupSettlement { active: 1, unavailable: 1 }))));
        assert!(actor.accepts(first, actor.id, 201));
        assert!(!actor.accepts(second, actor.id, 12));
        assert!(actor.accepts(other, actor.id, 13));
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn input_hotkeys_group_queue_rejects_unregistered_routes_on_an_empty_native_actor() {
        use std::time::{Duration, Instant};
        let actor = Registered::new(&[], |_, _, _| panic!("an empty actor must not emit a shortcut")).unwrap();
        let registrar = actor.handle();
        for _ in 0..2 {
            let until = Instant::now() + Duration::from_secs(1);
            let mut reservation = registrar.reserve_input_group(vec![super::FEATURES.len()], until, Arc::new(|| {})).unwrap();
            let denial = reservation.recv(until).unwrap_err();
            assert!(denial.contains("not registered"));
            assert!(!reservation.begin_write(Instant::now()));
        }
        assert_eq!(actor.registered_mask(), 0);
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn input_hotkeys_group_actor_exit_retires_every_muted_temporary_registration() {
        let first = super::FEATURES.len();
        let second = first + 1;
        let actor = Actor::new();
        actor.active[first].store(11, Ordering::Release);
        actor.active[second].store(12, Ordering::Release);
        let mut held = vec![(11, first, (1, 65), None), (12, second, (1, 66), None)];
        let staged = InputTransferGroup::prepare(&actor, &mut held, &[first, second], &mut 200,
            || 100, |_, _, _| true, |_| true).ok().unwrap();
        let mut retired = Vec::new();
        actor.alive.store(false, Ordering::Release);
        assert_eq!(staged.retire_on_actor_exit(|token| retired.push(token)),
            InputGroupSettlement { active: 0, unavailable: 2 });
        assert_eq!(retired, [200, 202]);
        assert!(held.is_empty());
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn input_hotkeys_group_commit_and_failed_publication_never_restore_stale_target_authority() {
        let first = super::FEATURES.len();
        let second = first + 1;
        let actor = Actor::new();
        actor.active[first].store(11, Ordering::Release);
        actor.active[second].store(12, Ordering::Release);
        let mut held = vec![(11, first, (1, 65), None), (12, second, (1, 66), None)];
        let mut sequence = 200;
        let staged = InputTransferGroup::prepare(&actor, &mut held, &[first, second],
            &mut sequence, || 100, |_, _, _| true, |_| true).ok().unwrap();
        assert!(!actor.accepts(first, actor.id, 200) && !actor.accepts(second, actor.id, 202));
        let success = staged.finish(InputPublish::Commit, &actor, &mut held, || 110,
            |_, _, _| panic!("committed chord stays reserved"), |_| panic!("commit does not unregister"));
        assert_eq!(success, InputGroupSettlement { active: 2, unavailable: 0 });
        assert!(actor.accepts(first, actor.id, 200) && actor.accepts(second, actor.id, 202));

        let staged = InputTransferGroup::prepare(&actor, &mut held, &[first, second],
            &mut sequence, || 115, |_, _, _| true, |_| true).ok().unwrap();
        let abandoned = staged.finish(InputPublish::LeaveUnbound, &actor, &mut held, || 120,
            |_, _, _| panic!("persisted target cannot authorize old input"), |_| true);
        assert_eq!(abandoned, InputGroupSettlement { active: 0, unavailable: 2 });
        assert!(!actor.accepts(first, actor.id, 200) && !actor.accepts(second, actor.id, 202));
        assert!(held.is_empty());
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn input_hotkeys_rotate_only_the_changed_identity_and_never_revive_stale_tokens() {
        use std::cell::RefCell;
        let binding = super::FEATURES.len() + 2;
        let other = super::FEATURES.len() + 4;
        let key = (1, 66);
        let actor = Actor::new();
        actor.active[binding].store(2, Ordering::Release);
        actor.active[other].store(4, Ordering::Release);
        let start = 200;
        let mut sequence = start;
        let events = RefCell::new(Vec::new());
        let status = turn_over_input_token(&actor, (2, binding, key, None), &mut sequence,
            |old| { events.borrow_mut().push(old); true },
            |index, token, mapped| {
                assert_eq!((index, mapped), (binding, key));
                events.borrow_mut().push(token);
                token != start
            });
        assert_eq!(status, TokenTurnover::Restored(start + 1));
        assert_eq!(events.into_inner(), [2, start, start + 1]);
        assert!(!actor.accepts(binding, actor.id, 2));
        assert!(!actor.accepts(binding, actor.id, start + 1), "actor has not published rollback");
        assert!(actor.accepts(other, actor.id, 4));
        actor.active[binding].store(start + 1, Ordering::Release);
        assert!(!actor.accepts(binding, actor.id, 2));
        assert!(actor.accepts(binding, actor.id, start + 1));
        assert_eq!(turn_over_input_token(&actor, (start + 1, binding, key, None), &mut sequence,
            |_| true, |_, _, _| true), TokenTurnover::Prepared { candidate: start + 2, recovery: start + 3 });
        assert!(!actor.accepts(binding, actor.id, start + 1));
        assert!(!actor.accepts(binding, actor.id, start + 2), "durable commit not yet accepted");
        assert!(actor.accepts(other, actor.id, 4));

        let committed = u64::from(u32::MAX);
        actor.active[binding].store(start + 2, Ordering::Release);
        let can_deliver = |token, received_tick, now| {
            actor.accepts(binding, actor.id, token) && super::handoff::follows(received_tick, now, committed)
        };
        assert!(!can_deliver(start + 1, 1, committed + 2)); // Late old ID, even if its timestamp looks newer.
        assert!(!can_deliver(start + 2, u32::MAX - 1, committed + 2)); // New ID queued before commit.
        assert!(!can_deliver(start + 2, u32::MAX, committed + 2)); // Equal tick is not after commit.
        assert!(!can_deliver(start + 2, 3, committed + 2)); // Future/ambiguous value.
        assert!(can_deliver(start + 2, 0, committed + 2)); // First clear post-commit tick across wrap.
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    fn settle_input_turnover(
        pending: &mut Option<Pending>, held: &mut Vec<RegisteredKey>, actor: &Actor,
        tick: impl Fn() -> u64, mut register: impl FnMut(usize, i32, Mapped) -> bool,
        unregister: impl FnOnce(i32) -> bool,
    ) -> bool {
        let Some(wait) = pending.as_ref().filter(|wait| wait.input_recovery.is_some()) else { return false; };
        let state = wait.request.lease.state();
        if state == State::Pending { return true; }
        let Some(wait) = pending.take() else { return true; };
        let (Some((new, key)), Some(recovery)) = (wait.registration, wait.input_recovery) else { return true; };
        let action = wait.request.action;
        let outcome = match state {
            State::Active(at) => {
                held.push((new, action, key, Some(at)));
                if actor.accepts(action, actor.id, new) { InputSettlement::Activated } else { InputSettlement::Unavailable }
            }
            State::Revoked => {
                let released = unregister(new);
                if !released {
                    // The OS still owns this ID: keep it muted and tracked
                    // for eventual actor cleanup. Never publish it on cancel.
                    held.push((new, action, key, Some(u64::MAX)));
                    InputSettlement::Unavailable
                } else if register(action, recovery, key) {
                    let restored_at = tick();
                    held.push((recovery, action, key, Some(restored_at)));
                    actor.active[action].store(recovery, Ordering::Release);
                    InputSettlement::Restored
                } else { InputSettlement::Unavailable }
            }
            State::Pending => unreachable!("pending checked before consuming"),
        };
        wait.request.settle_input(outcome);
        true
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn input_hotkeys_settle_new_or_restore_old_binding_with_fresh_native_ids() {
        let binding = super::FEATURES.len() + 1;
        let unrelated = super::FEATURES.len() + 2;
        let actor = Actor::new();
        actor.active[unrelated].store(9, Ordering::Release);
        let make = |candidate, recovery| {
            let (reply, _) = mpsc::sync_channel(1);
            let (terminal, observed) = mpsc::sync_channel(1);
            let woke = Arc::new(AtomicBool::new(false));
            let worker = woke.clone();
            let terminal = SettlementReporter { send: terminal, wake: Arc::new(move || worker.store(true, Ordering::Release)) };
            let lease = Reservation::default();
            let pending = Pending {
                request: Request { action: binding, desired: None, input_turnover: true, lease: lease.clone(), reply, terminal: Some(terminal) },
                registration: Some((candidate, (1, 66))), previous: None, alias: false, input_recovery: Some(recovery),
            };
            (Some(pending), lease, observed, woke)
        };
        let mut held = vec![(9, unrelated, (1, 67), None)];
        let (mut revoked, revoke, restored, woke) = make(201, 202);
        assert_eq!(restored.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert!(!woke.load(Ordering::Acquire));
        revoke.revoke();
        assert!(settle_input_turnover(&mut revoked, &mut held, &actor, || 89,
            |index, token, key| (index, token, key) == (binding, 202, (1, 66)), |token| token == 201));
        assert_eq!(restored.try_recv(), Ok(InputSettlement::Restored));
        assert!(woke.load(Ordering::Acquire));
        assert_eq!(held, [(9, unrelated, (1, 67), None), (202, binding, (1, 66), Some(89))]);
        assert!(actor.accepts(binding, actor.id, 202) && actor.accepts(unrelated, actor.id, 9));
        assert!(!actor.accepts(binding, actor.id, 201));

        // The old key has already been muted/removed by the reservation.
        actor.active[binding].store(203, Ordering::Release);
        held.retain(|entry| entry.1 != binding);
        let (mut committed, approve, active, _) = make(203, 204);
        approve.activate(100);
        assert!(settle_input_turnover(&mut committed, &mut held, &actor, || 99,
            |_, _, _| panic!("commit must not restore"), |_| panic!("commit keeps new token")));
        assert_eq!(held, [(9, unrelated, (1, 67), None), (203, binding, (1, 66), Some(100))]);
        assert!(!actor.accepts(binding, actor.id, 202));
        assert_eq!(active.try_recv(), Ok(InputSettlement::Activated));

        actor.active[binding].store(-1, Ordering::Release);
        let (mut canceled, cancel, failed, _) = make(205, 206);
        cancel.revoke();
        assert!(settle_input_turnover(&mut canceled, &mut held, &actor, || 103,
            |_, _, _| panic!("failed unregister cannot restore old chord"), |_| false));
        assert_eq!(failed.try_recv(), Ok(InputSettlement::Unavailable));
        assert!(!actor.accepts(binding, actor.id, 205));
        assert!(actor.accepts(unrelated, actor.id, 9));
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn input_hotkeys_receipt_never_claims_late_old_binding_recovery() {
        let now = std::time::Instant::now();
        let until = now + std::time::Duration::from_millis(100);
        let (report, result) = mpsc::sync_channel(1);
        let mut receipt = InputReceipt { result, until, resolved: false };
        assert!(receipt.poll(now).is_none());
        assert!(receipt.poll(until).unwrap().is_err());
        report.try_send(InputSettlement::Restored).unwrap();
        assert!(receipt.poll(until).is_none());
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    fn reserve_input_turnover(
        request: Request, held: &mut Vec<RegisteredKey>, actor: &Actor, sequence: &mut i32,
    ) -> Option<Pending> {
        if request.lease.state() != State::Pending {
            request.settle_input(InputSettlement::Unchanged);
            return None;
        }
        let Some(binding) = held.iter().copied().find(|entry| entry.1 == request.action
            && actor.accepts(entry.1, actor.id, entry.0))
        else {
            request.settle_input(InputSettlement::Unavailable);
            let _ = request.reply.try_send(Err("The saved monitor shortcut is not registered.".into()));
            return None;
        };
        let register = |index, token, key| register_key(index, token, key).is_ok();
        let unregister = |id| unsafe { UnregisterHotKey(ptr::null_mut(), id) != 0 };
        let now = || unsafe { GetTickCount64() };
        match turn_over_input_token(actor, binding, sequence, unregister, register) {
            TokenTurnover::Prepared { candidate, recovery } => {
                held.retain(|entry| entry.0 != binding.0);
                if request.reply.try_send(Ok(candidate)).is_err() { request.lease.revoke(); }
                let mut pending = Some(Pending { request, registration: Some((candidate, binding.2)),
                    previous: None, alias: false, input_recovery: Some(recovery) });
                settle_input_turnover(&mut pending, held, actor, now, register, unregister);
                pending
            }
            TokenTurnover::Restored(token) => {
                held.retain(|entry| entry.0 != binding.0);
                held.push((token, binding.1, binding.2, Some(now())));
                actor.active[binding.1].store(token, Ordering::Release);
                request.settle_input(InputSettlement::Restored);
                let _ = request.reply.try_send(Err("The shortcut was restored; no input settings were changed.".into()));
                None
            }
            TokenTurnover::Unavailable => {
                held.retain(|entry| entry.0 != binding.0);
                request.settle_input(InputSettlement::Unavailable);
                let _ = request.reply.try_send(Err("Windows couldn't restore this shortcut; input settings did not change.".into()));
                None
            }
            TokenTurnover::Unchanged => {
                request.settle_input(InputSettlement::Unchanged);
                let _ = request.reply.try_send(Err("Could not reserve the monitor shortcut.".into()));
                None
            }
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    fn unregister_key(id: i32) {
        unsafe { UnregisterHotKey(ptr::null_mut(), id) };
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn empty_registrar_wakes_to_retire_without_window_or_registered_keys() {
        use std::time::{Duration, Instant};
        let until = || Instant::now() + Duration::from_secs(2);
        let never = |_, _, _| panic!("empty registrar must never emit an action");
        let mut actor = Registered::start_empty(until(), never).unwrap();
        assert_eq!(actor.registered_mask(), 0);
        assert!(Registered::start_empty(until(), never).is_err(), "only one lazy registrar at a time");
        actor.detach();
        assert!(LAZY_RETIRING.lock().unwrap().as_ref().is_some_and(|handle| !handle.is_finished()));
        drop(actor); // Signals the private event; no join and no queue/WM_QUIT needed.
        let deadline = until();
        let second = loop {
            if let Ok(next) = Registered::start_empty(deadline, never) { break next; }
            assert!(Instant::now() < deadline, "retired actor never finished");
            thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(second.registered_mask(), 0);
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn incremental_registrar_holds_old_and_unrelated_keys_on_conflict_and_rollback() {
        use std::cell::RefCell;
        let actor = Actor::new();
        actor.alive.store(true, Ordering::Release);
        actor.active[0].store(0, Ordering::Release);
        actor.active[1].store(1, Ordering::Release);
        let queued_old = super::Action::RegisteredShortcut { index: 0, actor: actor.id, token: 0 };
        let queued_unrelated = super::Action::RegisteredShortcut { index: 1, actor: actor.id, token: 1 };
        let eligible = |action| match action {
            super::Action::RegisteredShortcut { index, actor: origin, token } => actor.accepts(index, origin, token),
            _ => false,
        };
        assert!(eligible(queued_old) && eligible(queued_unrelated));
        let initial = vec![(0, 0, (3, u32::from(b'K')), None), (1, 1, (3, u32::from(b'P')), None)];
        let mut held = initial.clone();
        let mut seq = 30;
        let retired = RefCell::new(Vec::new());
        let unregister = |id| retired.borrow_mut().push(id);
        let command = |value: Option<&str>| {
            let (reply, receive) = mpsc::sync_channel(1);
            let lease = Reservation::default();
            (Request { action: 0, desired: value.map(|value| Chord::parse(value).unwrap()), input_turnover: false,
                lease: lease.clone(), reply, terminal: None }, lease, receive)
        };
        let (request, _, reply) = command(Some("Ctrl+Alt+M"));
        assert!(reserve(request, &held, &mut seq, |_, _, _| Err("occupied".into()), unregister).is_none());
        assert!(reply.recv().unwrap().is_err());
        assert_eq!(held, initial);
        let (request, lease, reply) = command(Some("Ctrl+Alt+M"));
        let mut pending = reserve(request, &held, &mut seq, |_, _, _| Ok(()), unregister);
        assert!(reply.recv().unwrap().is_ok());
        settle(&mut pending, &mut held, unregister);
        assert_eq!(held, initial);
        lease.revoke();
        settle(&mut pending, &mut held, unregister);
        assert_eq!(held, initial);
        assert_eq!(*retired.borrow(), vec![31]);
        let (request, lease, reply) = command(Some("Control+Alt+K"));
        let mut pending = reserve(request, &held, &mut seq, |_, _, _| panic!("same mapped chord"), unregister);
        assert!(reply.recv().unwrap().is_ok());
        lease.activate(123);
        settle(&mut pending, &mut held, unregister);
        assert_eq!(held, initial);
        let (request, lease, reply) = command(None);
        let mut pending = reserve(request, &held, &mut seq, |_, _, _| panic!("clear never registers"), unregister);
        assert!(reply.recv().unwrap().is_ok());
        actor.active[0].store(-1, Ordering::Release);
        lease.activate(500);
        assert!(!eligible(queued_old) && eligible(queued_unrelated));
        settle(&mut pending, &mut held, unregister);
        assert_eq!(held, initial[1..]);
        actor.alive.store(false, Ordering::Release);
        assert!(!eligible(queued_unrelated));
        assert_eq!(*retired.borrow(), vec![31, 0]);
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetKeyboardLayout(thread: u32) -> isize;
        fn VkKeyScanExW(ch: u16, layout: isize) -> i16;
        fn RegisterHotKey(window: *mut c_void, id: i32, mods: u32, key: u32) -> i32;
        fn UnregisterHotKey(window: *mut c_void, id: i32) -> i32;
        fn PeekMessageW(
            msg: *mut Message,
            window: *mut c_void,
            low: u32,
            high: u32,
            remove: u32,
        ) -> i32;
        #[cfg(not(any(debug_assertions, pressense_transient)))]
        fn GetMessageW(msg: *mut Message, window: *mut c_void, low: u32, high: u32) -> i32;
        fn PostThreadMessageW(id: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
        fn GetLastError() -> u32;
        #[cfg(any(debug_assertions, pressense_transient))]
        fn GetTickCount64() -> u64;
        #[cfg(any(debug_assertions, pressense_transient))]
        fn CreateEventW(attributes: *const c_void, manual_reset: i32, initial: i32, name: *const u16) -> *mut c_void;
    }

    pub struct Registered(
        u32, Option<thread::JoinHandle<()>>,
        #[cfg(any(debug_assertions, pressense_transient))] mpsc::SyncSender<Request>,
        #[cfg(any(debug_assertions, pressense_transient))] Arc<Actor>,
        #[cfg(any(debug_assertions, pressense_transient))] Arc<Wake>,
        #[cfg(any(debug_assertions, pressense_transient))] mpsc::SyncSender<GroupRequest>,
    );

    #[cfg(any(debug_assertions, pressense_transient))]
    struct Actor { id: u64, alive: AtomicBool, active: [AtomicI32; super::ACTION_COUNT] }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl Actor {
        fn new() -> Self {
            static SEQUENCE: AtomicU64 = AtomicU64::new(1);
            Self { id: SEQUENCE.fetch_add(1, Ordering::Relaxed), alive: AtomicBool::new(true),
                active: std::array::from_fn(|_| AtomicI32::new(-1)) }
        }

        fn accepts(&self, index: usize, actor: u64, token: i32) -> bool {
            actor == self.id && token >= 0 && self.alive.load(Ordering::Acquire)
               && self.active.get(index).is_some_and(|state| state.load(Ordering::Acquire) == token)
        }
    }

    #[cfg(all(test, any(debug_assertions, pressense_transient)))]
    #[test]
    fn input_hotkeys_carry_actual_actor_and_native_binding_token() {
        let old = Actor::new();
        let replacement = Actor::new();
        let input = super::FEATURES.len() + 3;
        let other = super::FEATURES.len() + 5;
        old.active[input].store(17, Ordering::Release);
        replacement.active[input].store(23, Ordering::Release);
        replacement.active[other].store(26, Ordering::Release);
        assert!(old.accepts(input, old.id, 17));
        assert!(!replacement.accepts(input, old.id, 17));
        assert!(!replacement.accepts(input, replacement.id, 17));
        assert!(replacement.accepts(input, replacement.id, 23));
        assert!(replacement.accepts(other, replacement.id, 26));
        replacement.active[input].store(-1, Ordering::Release);
        assert!(!replacement.accepts(input, replacement.id, 23));
        assert!(replacement.accepts(other, replacement.id, 26));
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    struct ThreadLife(Arc<Actor>);

    #[cfg(any(debug_assertions, pressense_transient))]
    impl Drop for ThreadLife {
        fn drop(&mut self) { self.0.alive.store(false, Ordering::Release); }
    }
    #[cfg(any(debug_assertions, pressense_transient))]
    struct LazyPermit;

    #[cfg(any(debug_assertions, pressense_transient))]
    static LAZY_FLIGHT: AtomicBool = AtomicBool::new(false);
    #[cfg(any(debug_assertions, pressense_transient))]
    static LAZY_RETIRING: std::sync::Mutex<Option<thread::JoinHandle<()>>> = std::sync::Mutex::new(None);

    #[cfg(any(debug_assertions, pressense_transient))]
    fn retain_lazy_thread(thread: thread::JoinHandle<()>) {
        let mut retiring = LAZY_RETIRING.lock().unwrap_or_else(|error| error.into_inner());
        if retiring.as_ref().is_none_or(thread::JoinHandle::is_finished) {
            *retiring = Some(thread);
        }
        // The old native flight also retains its own permit until exit.
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl LazyPermit {
        fn take() -> Option<Self> {
            let mut retiring = LAZY_RETIRING.lock().ok()?;
            if retiring.as_ref().is_some_and(|thread| !thread.is_finished()) { return None; }
            retiring.take();
            LAZY_FLIGHT.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| Self)
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl Drop for LazyPermit {
        fn drop(&mut self) { LAZY_FLIGHT.store(false, Ordering::Release); }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    struct Wake(OwnedHandle);

    #[cfg(any(debug_assertions, pressense_transient))]
    impl Wake {
        fn new() -> Result<Self, String> {
            let handle = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
            if handle.is_null() { return Err("Could not create a shortcut registrar event.".into()); }
            Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle) }))
        }

        fn signal(&self) -> bool { unsafe { SetEvent(self.0.as_raw_handle()) != 0 } }

        fn wait(&self, timeout: u32) -> bool {
            let handle = self.0.as_raw_handle();
            let code = unsafe { MsgWaitForMultipleObjectsEx(1, &handle, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
            code <= 1 || code == 258 // WAIT_TIMEOUT; only an active group sets a finite wait.
        }
    }

    impl Registered {
        pub fn new(
            bindings: &[(usize, Chord)],
            #[cfg(not(any(debug_assertions, pressense_transient)))] publish: impl Fn(usize) + Send + 'static,
            #[cfg(any(debug_assertions, pressense_transient))] publish: impl Fn(usize, u64, i32) + Send + 'static,
        ) -> Result<Self, String> {
            Self::open(bindings, publish, #[cfg(any(debug_assertions, pressense_transient))] None)
        }

        #[cfg(any(debug_assertions, pressense_transient))]
        pub(super) fn start_empty(until: std::time::Instant, publish: impl Fn(usize, u64, i32) + Send + 'static) -> Result<Self, String> {
            let permit = LazyPermit::take().ok_or("A previous shortcut registrar is still closing.")?;
            Self::open(&[], publish, Some((until, permit)))
        }

        fn open(
            bindings: &[(usize, Chord)],
            #[cfg(not(any(debug_assertions, pressense_transient)))] publish: impl Fn(usize) + Send + 'static,
            #[cfg(any(debug_assertions, pressense_transient))] publish: impl Fn(usize, u64, i32) + Send + 'static,
            #[cfg(any(debug_assertions, pressense_transient))] lazy: Option<(std::time::Instant, LazyPermit)>,
        ) -> Result<Self, String> {
            let (send, receive) = mpsc::sync_channel(1);
            let mut mapped = Vec::new();
            for &(index, chord) in bindings {
                let binding = map_key(index, chord)?;
                if mapped.iter().any(|&(_, previous)| previous == binding) {
                    let title = action_item(index).1;
                    return Err(format!("{title}: conflicts with another shortcut on this keyboard layout."));
                }
                mapped.push((index, binding));
            }
            #[cfg(any(debug_assertions, pressense_transient))]
            let (updates, inbox) = mpsc::sync_channel::<Request>(1);
            #[cfg(any(debug_assertions, pressense_transient))]
            let (group_updates, group_inbox) = mpsc::sync_channel::<GroupRequest>(1);
            #[cfg(any(debug_assertions, pressense_transient))]
            let actor = Arc::new(Actor::new());
            #[cfg(any(debug_assertions, pressense_transient))]
            let life = ThreadLife(actor.clone());
            #[cfg(any(debug_assertions, pressense_transient))]
            let wake = Arc::new(Wake::new()?);
            #[cfg(any(debug_assertions, pressense_transient))]
            let worker_wake = wake.clone();
            #[cfg(any(debug_assertions, pressense_transient))]
            let (deadline, lazy_permit) = lazy.map_or((None, None), |(until, permit)| (Some(until), Some(permit)));
            let thread = thread::Builder::new()
                .name("pressense-hotkeys".into())
                .spawn(move || unsafe {
                    #[cfg(any(debug_assertions, pressense_transient))]
                    let _permit = lazy_permit;
                    #[cfg(any(debug_assertions, pressense_transient))]
                    let life = life;
                    let window = ptr::null_mut();
                    let mut msg: Message = std::mem::zeroed();
                    PeekMessageW(&mut msg, window, 0, 0, 0);
                    let mut registered: Vec<RegisteredKey> = Vec::new();
                    for (index, key) in mapped {
                        let id = index as i32;
                        if let Err(error) = register_key(index, id, key) {
                            let _ = send.send(Err(error));
                            for (id, _, _, _) in registered { UnregisterHotKey(window, id); }
                            return;
                        }
                        #[cfg(any(debug_assertions, pressense_transient))]
                        if let Some(slot) = life.0.active.get(index) { slot.store(id, Ordering::Release); }
                        registered.push((id, index, key, None));
                    }
                    #[cfg(any(debug_assertions, pressense_transient))]
                    let mut pending = None;
                    #[cfg(any(debug_assertions, pressense_transient))]
                    let mut pending_group: Option<NativeInputGroup> = None;
                    #[cfg(any(debug_assertions, pressense_transient))]
                    let mut sequence = super::ACTION_COUNT as i32;
                    if send.send(Ok(GetCurrentThreadId())).is_ok() {
                        loop {
                            #[cfg(any(debug_assertions, pressense_transient))]
                            let received = {
                                let timeout = pending_group.as_ref()
                                    .map_or(u32::MAX, |group| group.timeout(std::time::Instant::now()));
                                if !life.0.alive.load(Ordering::Acquire) || !worker_wake.wait(timeout)
                                    || !life.0.alive.load(Ordering::Acquire) { break; }
                                let message = PeekMessageW(&mut msg, window, 0, 0, 1) != 0;
                                if message && msg.message == QUIT { break; }
                                message
                            };
                            #[cfg(not(any(debug_assertions, pressense_transient)))]
                            let received = {
                                if GetMessageW(&mut msg, window, 0, 0) <= 0 { break; }
                                true
                            };
                            #[cfg(any(debug_assertions, pressense_transient))]
                            {
                                if !settle_input_turnover(&mut pending, &mut registered, &life.0,
                                    || GetTickCount64(), |action, token, key| register_key(action, token, key).is_ok(),
                                    |id| UnregisterHotKey(window, id) != 0)
                                {
                                    settle(&mut pending, &mut registered, unregister_key);
                                }
                                if pending_group.as_mut().is_some_and(|group| group.settle(&life.0, &mut registered)) {
                                    pending_group = None;
                                }
                                if let Ok(request) = group_inbox.try_recv() {
                                    if pending.is_some() || pending_group.is_some() || request.fence.read(std::time::Instant::now()).is_ok() {
                                        let _ = request.ready.try_send(Err(InputGroupError::InvalidSet));
                                    } else {
                                        match InputTransferGroup::prepare(&life.0, &mut registered, &request.actions, &mut sequence,
                                            || GetTickCount64(), |action, token, key| register_key(action, token, key).is_ok(),
                                            |id| UnregisterHotKey(window, id) != 0)
                                        {
                                            Ok(group) => {
                                                if request.ready.try_send(Ok(())).is_err() { request.fence.abandon(); }
                                                pending_group = Some(NativeInputGroup { group: Some(group), request });
                                            }
                                            Err(error) => { let _ = request.ready.try_send(Err(error)); }
                                        }
                                    }
                                }
                                if let Ok(update) = inbox.try_recv() {
                                    if pending.is_none() && pending_group.is_none() {
                                        pending = if update.input_turnover {
                                            reserve_input_turnover(update, &mut registered, &life.0, &mut sequence)
                                        } else { reserve(update, &registered, &mut sequence, register_key, unregister_key) };
                                    } else {
                                        update.settle_input(InputSettlement::Unchanged);
                                        let _ = update.reply.send(Err("Another shortcut is being saved.".into()));
                                    }
                                }
                            }
                            if received && msg.message == HOTKEY {
                                if let Some((_token, index, _, active)) = registered.iter().find(|entry| entry.0 == msg.wparam as i32) {
                                    #[cfg(any(debug_assertions, pressense_transient))]
                                    if let Some(tick) = *active {
                                        if !super::handoff::follows(msg.time, GetTickCount64(), tick) { continue; }
                                    }
                                    #[cfg(not(any(debug_assertions, pressense_transient)))]
                                    let _ = active;
                                    #[cfg(not(any(debug_assertions, pressense_transient)))]
                                    publish(*index);
                                    #[cfg(any(debug_assertions, pressense_transient))]
                                    publish(*index, life.0.id, *_token);
                                }
                            }
                        }
                    }
                    #[cfg(any(debug_assertions, pressense_transient))]
                    drop(pending_group);
                    #[cfg(any(debug_assertions, pressense_transient))]
                    if let Some((id, _)) = pending.and_then(|wait| wait.registration) { UnregisterHotKey(window, id); }
                    for (id, _, _, _) in registered { UnregisterHotKey(window, id); }
                })
                .map_err(|error| error.to_string())?;
            #[cfg(not(any(debug_assertions, pressense_transient)))]
            let id = receive.recv().map_err(|error| error.to_string())??;
            #[cfg(any(debug_assertions, pressense_transient))]
            let id = match deadline {
                None => receive.recv().map_err(|error| error.to_string())??,
                Some(until) => match receive.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
                    Ok(id) => id?,
                    Err(_) => {
                        actor.alive.store(false, Ordering::Release);
                        wake.signal();
                        retain_lazy_thread(thread);
                        return Err("Shortcut registrar startup timed out.".into());
                    }
                }
            };
            Ok(Self(id, Some(thread), #[cfg(any(debug_assertions, pressense_transient))] updates, #[cfg(any(debug_assertions, pressense_transient))] actor,
                #[cfg(any(debug_assertions, pressense_transient))] wake, #[cfg(any(debug_assertions, pressense_transient))] group_updates))
        }

        #[cfg(any(debug_assertions, pressense_transient))]
        pub(super) fn accepts(&self, index: usize, actor: u64, token: i32) -> bool {
            self.3.accepts(index, actor, token)
        }

        #[cfg(any(debug_assertions, pressense_transient))]
        pub(super) fn currently_registered(&self, index: usize) -> bool {
            self.3.alive.load(Ordering::Acquire) && self.3.active.get(index)
                .is_some_and(|token| token.load(Ordering::Acquire) >= 0)
        }

        #[cfg(any(debug_assertions, pressense_transient))]
        pub(super) fn actor_id(&self) -> u64 { self.3.id }

        #[cfg(any(debug_assertions, pressense_transient))]
        pub(super) fn registered_mask(&self) -> u16 {
            if !self.3.alive.load(Ordering::Acquire) { return 0; }
            self.3.active.iter().take(FEATURES.len()).enumerate().fold(0, |mask, (index, token)|
                if token.load(Ordering::Acquire) >= 0 { mask | 1 << index } else { mask })
        }

        #[cfg(any(debug_assertions, pressense_transient))]
        pub(super) fn detach(&mut self) {
            // Only used for a privately staged registrar with no committed bindings.
            // Drop requests quit but never joins this thread on the owner pump.
            if let Some(handle) = self.1.take() { retain_lazy_thread(handle); }
        }

        #[cfg(any(debug_assertions, pressense_transient))]
        pub(super) fn handle(&self) -> Registrar {
            Registrar { wake: self.4.clone(), queue: self.2.clone(), actor: self.3.clone(), groups: self.5.clone() }
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(super) struct Registrar {
        wake: Arc<Wake>,
        queue: mpsc::SyncSender<Request>,
        actor: Arc<Actor>,
        groups: mpsc::SyncSender<GroupRequest>,
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    impl Registrar {
        pub(super) fn reserve(&self, action: usize, desired: Option<Chord>) -> Result<Candidate, String> {
            self.enqueue(action, desired, None)
        }

        pub(super) fn reserve_input_group(&self, actions: Vec<usize>, until: std::time::Instant,
            wake_owner: Arc<dyn Fn() + Send + Sync>) -> Result<InputGroupCandidate, String>
        {
            if !self.actor.alive.load(Ordering::Acquire) || actions.is_empty() || actions.len() > crate::inputs::SLOTS * 2 {
                return Err("No live monitor shortcuts can be reserved.".into());
            }
            let fence = Arc::new(InputCommitFence::new(until));
            let (ready, admission) = mpsc::sync_channel(1);
            let (report, receipt) = mpsc::sync_channel(1);
            self.groups.try_send(GroupRequest { actions, fence: fence.clone(), ready, report, wake_owner })
                .map_err(|_| "The shortcut registrar is busy.".to_owned())?;
            let candidate = InputGroupCandidate { fence, actor: self.actor.clone(), wake: self.wake.clone(),
                staged: false, ready: admission, receipt: Some(receipt) };
            if !self.wake.signal() { return Err("The shortcut registrar could not wake.".into()); }
            Ok(candidate)
        }

        pub(super) fn reserve_input_token(&self, action: usize, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Candidate, String> {
            if !(FEATURES.len()..super::ACTION_COUNT).contains(&action) { return Err("Invalid monitor shortcut.".into()); }
            self.enqueue(action, None, Some(wake))
        }

        fn enqueue(&self, action: usize, desired: Option<Chord>, wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Result<Candidate, String> {
            if !self.actor.alive.load(Ordering::Acquire) { return Err("The shortcut registrar is no longer running.".into()); }
            if desired.is_some_and(|chord| PUNCTUATION.contains(&chord.key)) {
                return Err("Use standard PresSense Settings to bind a punctuation shortcut.".into());
            }
            let lease = Reservation::default();
            let (reply, receiver) = mpsc::sync_channel(1);
            let input_turnover = wake.is_some();
            let (terminal, result) = if let Some(wake) = wake {
                let (send, result) = mpsc::sync_channel(1);
                (Some(SettlementReporter { send, wake }), Some(result))
            } else { (None, None) };
            self.queue.try_send(Request { action, desired, input_turnover, lease: lease.clone(), reply, terminal })
                .map_err(|_| "Shortcut registration is busy.".to_owned())?;
            let candidate = Candidate { wake: self.wake.clone(), lease, reply: receiver, actor: self.actor.clone(), index: action, staged: None, terminal: result };
            if !self.wake.signal() {
                return Err("The shortcut registrar could not be reached.".into());
            }
            Ok(candidate)
        }
    }

    impl Drop for Registered {
        fn drop(&mut self) {
            #[cfg(any(debug_assertions, pressense_transient))]
            self.3.alive.store(false, Ordering::Release);
            #[cfg(any(debug_assertions, pressense_transient))]
            if !self.4.signal() { unsafe { PostThreadMessageW(self.0, QUIT, 0, 0) }; }
            #[cfg(not(any(debug_assertions, pressense_transient)))]
            unsafe { PostThreadMessageW(self.0, QUIT, 0, 0) };
            if let Some(thread) = self.1.take() {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::{action_item, Chord, ACTION_COUNT, TAB};
    use std::{ffi::c_void, ptr};

    type CarbonRef = *mut c_void;
    type Callback = Box<dyn Fn(usize) + Send>;
    const CLASS: u32 = u32::from_be_bytes(*b"keyb");
    const SIGNATURE: u32 = u32::from_be_bytes(*b"PSHK");
    #[repr(C)]
    struct EventType {
        class: u32,
        kind: u32,
    }
    #[repr(C)]
    struct HotKeyId {
        signature: u32,
        index: u32,
    }

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        fn GetApplicationEventTarget() -> CarbonRef;
        fn InstallEventHandler(
            target: CarbonRef,
            handler: extern "C" fn(CarbonRef, CarbonRef, CarbonRef) -> i32,
            count: u32,
            types: *const EventType,
            data: CarbonRef,
            installed: *mut CarbonRef,
        ) -> i32;
        fn RemoveEventHandler(handler: CarbonRef) -> i32;
        fn RegisterEventHotKey(
            key: u32,
            mods: u32,
            id: HotKeyId,
            target: CarbonRef,
            options: u32,
            registered: *mut CarbonRef,
        ) -> i32;
        fn UnregisterEventHotKey(hotkey: CarbonRef) -> i32;
        fn GetEventParameter(
            event: CarbonRef,
            name: u32,
            kind: u32,
            actual_kind: *mut u32,
            size: u32,
            actual_size: *mut u32,
            value: *mut HotKeyId,
        ) -> i32;
    }

    fn hardware_key(key: u8) -> u32 {
        const LETTERS: [u8; 26] = [
            0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7,
            16, 6,
        ];
        const DIGITS: [u8; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
        const FUNCTIONS: [u8; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];
        u32::from(match key {
            b'A'..=b'Z' => LETTERS[usize::from(key - b'A')],
            b'0'..=b'9' => DIGITS[usize::from(key - b'0')],
            TAB => 48,
            b'`' | b'~' => 50, b'-' => 27, b'=' | b'+' => 24, b'[' => 33, b']' => 30,
            b',' => 43, b'.' => 47, b';' => 41, b'\'' => 39, b'/' => 44, b'\\' => 42,
            _ => FUNCTIONS[usize::from(key - 112)],
        })
    }

    extern "C" fn pressed(_: CarbonRef, event: CarbonRef, data: CarbonRef) -> i32 {
        let mut hotkey = HotKeyId {
            signature: 0,
            index: 0,
        };
        let status = unsafe {
            GetEventParameter(
                event,
                u32::from_be_bytes(*b"----"),
                u32::from_be_bytes(*b"hkid"),
                ptr::null_mut(),
                std::mem::size_of::<HotKeyId>() as u32,
                ptr::null_mut(),
                &mut hotkey,
            )
        };
        if status != 0 || hotkey.signature != SIGNATURE || hotkey.index as usize >= ACTION_COUNT {
            return -9874; // eventNotHandledErr
        }
        let callback = unsafe { &*data.cast::<Callback>() };
        callback(hotkey.index as usize);
        0
    }

    pub struct Registered {
        handler: CarbonRef,
        keys: Vec<CarbonRef>,
        _callback: Box<Callback>,
    }

    impl Registered {
        pub fn new(
            bindings: &[(usize, Chord)],
            publish: impl Fn(usize) + Send + 'static,
        ) -> Result<Self, String> {
            let mut callback: Box<Callback> = Box::new(Box::new(publish));
            let context = (&mut *callback as *mut Callback).cast();
            let mut registered = Self {
                handler: ptr::null_mut(),
                keys: Vec::new(),
                _callback: callback,
            };
            unsafe {
                let target = GetApplicationEventTarget();
                // Release fires once even while the chosen key is held.
                let event = EventType {
                    class: CLASS,
                    kind: 6,
                };
                if InstallEventHandler(target, pressed, 1, &event, context, &mut registered.handler)
                    != 0
                {
                    return Err("macOS could not install the global shortcut handler.".into());
                }
                for &(index, chord) in bindings {
                    let bits = chord.bits | if matches!(chord.key, b'~' | b'+') { 4 } else { 0 };
                    let modifiers = ((bits & 1) << 11)
                        | ((bits & 2) << 11)
                        | ((bits & 4) << 7)
                        | ((bits & 8) << 5);
                    let id = HotKeyId {
                        signature: SIGNATURE,
                        index: index as u32,
                    };
                    let mut native = ptr::null_mut();
                    let status = RegisterEventHotKey(
                        hardware_key(chord.key),
                        modifiers,
                        id,
                        target,
                        1,
                        &mut native,
                    );
                    if status != 0 {
                        let title = action_item(index).1;
                        return Err(if status == -9878 {
                            format!("{title}: shortcut is already occupied.")
                        } else {
                            format!("{title}: macOS refused registration (error {status}).")
                        });
                    }
                    registered.keys.push(native);
                }
            }
            Ok(registered)
        }
    }

    impl Drop for Registered {
        fn drop(&mut self) {
            unsafe {
                for &key in &self.keys {
                    UnregisterEventHotKey(key);
                }
                if !self.handler.is_null() {
                    RemoveEventHandler(self.handler);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_chords_preserve_explicit_and_layout_required_modifiers() {
        assert_eq!(Chord::parse("Shift+Tab"), Ok(Chord { bits: 4, key: TAB }));
        assert_eq!(Chord::parse("Ctrl+Backtick"), Chord::parse("control+`"));
        assert_eq!(Chord::parse("Alt+Tilde").unwrap().key, b'~');
        assert_eq!(Chord::parse("Ctrl+Plus").unwrap().key, b'+');
        assert!(Chord::parse("Alt+Tab").unwrap_err().contains("Reserved"));
        assert!(Chord::parse("Ctrl+Unknown").unwrap_err().contains("Unsupported"));
        assert!(Chord::parse("Shift+Backtick").is_err());
        assert_eq!(windows_layout_mapping(0x01c0, 2), Some((6, 0xc0)));
        assert_eq!(windows_layout_mapping(0x06c0, 2), None);
        assert_eq!(windows_layout_mapping(-1, 2), None);
    }

    #[test]
    fn extended_shortcuts_round_trip_to_their_actions() {
        let values = BTreeMap::from([
            ("pause".to_owned(), "Shift+Tab".to_owned()),
            ("input_1".to_owned(), "Ctrl+Backtick".to_owned()),
        ]);
        let encoded = serde_json::to_string(&values).unwrap();
        let decoded = serde_json::from_str(&encoded).unwrap();
        assert_eq!(values, decoded);
        let bindings = validate_impl(&decoded, false).unwrap();
        assert!(matches!(activation(bindings[0].0, 42), Action::Shortcut(0)));
        assert!(matches!(activation(bindings[1].0, 42), Action::Input(42, 0)));
    }

    #[test]
    fn oled_respects_input_and_monitor_shortcuts() {
        let mut keys=BTreeMap::from([("oled".into(),"Ctrl+Alt+K".into())]);
        let index=validate_impl(&keys,false).unwrap()[0].0;
        assert!(matches!(activation(index,0),Action::Shortcut(OLED)));
        for other in ["pause","input_1","input_cycle_1"] {
            keys.insert(other.into(),"Ctrl+Alt+K".into());
            assert!(validate_impl(&keys,false).unwrap_err().contains("conflicts"));
            keys.remove(other);
        }
    }

    #[test]
    fn media_shortcut_targets_the_parent_and_rejects_conflicts() {
        let mut values = BTreeMap::from([("pause_media_on_idle".into(), "Ctrl+Alt+F9".into())]);
        assert_eq!(validate_impl(&values, false).unwrap()[0].0, MEDIA);
        for action in ["pause", "oled", "input_1"] {
            values.insert(action.into(), "Ctrl+Alt+F9".into());
            assert!(validate_impl(&values, false).unwrap_err().contains("conflicts"));
            values.remove(action);
        }
    }

    #[test]
    fn validates_optional_and_conflicting_shortcuts() {
        let mut values = BTreeMap::from([("pause".into(), "Ctrl+Alt+F9".into())]);
        assert_eq!(
            validate_impl(&values, false).unwrap()[0].1,
            Chord { bits: 3, key: 120 }
        );
        values.insert("camera_master".into(), "control+Option+f9".into());
        assert!(validate_impl(&values, false)
            .unwrap_err()
            .contains("conflicts"));
        for bad in ["Shift+F9", "Ctrl+A+A", "Ctrl", "A", "Cmd+Q"] {
            assert!(Chord::parse(bad).is_err(), "{bad}");
        }
        assert!(Chord::parse("Cmd+Shift+1").is_ok());
        values.remove("camera_master");
        values.insert("input_1".into(), "Ctrl+Alt+F9".into());
        assert!(validate_impl(&values, false).unwrap_err().contains("conflicts"));
        values.insert("input_cycle_1".into(), "Ctrl+Alt+F9".into());
        values.remove("input_1");
        assert!(validate_impl(&values, false).unwrap_err().contains("conflicts"));
        values.remove("pause");
        values.insert("input_1".into(), "Ctrl+Alt+F9".into());
        assert!(validate_impl(&values, false).unwrap_err().contains("conflicts"));
        values.remove("input_cycle_1");
        assert_eq!(validate_impl(&values, false).unwrap()[0].0, FEATURES.len());
    }
}

#[cfg(test)]
#[test]
fn labels_use_current_registered_value_and_drop_unbound_hints() {
    let mut keys = BTreeMap::from([("pause".into(), "Shift+Tab".into())]);
    assert_eq!(action_label("Pause monitoring", &keys, "pause"), "Pause monitoring · Shift+Tab");
    keys.insert("pause".into(), "Ctrl+Backtick".into());
    let encoded = serde_json::to_vec(&keys).unwrap();
    let keys = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(action_label("Resume monitoring", &keys, "pause"), "Resume monitoring · Ctrl+Backtick");
    assert_eq!(action_label("Use camera for presence checks", &keys, "camera_master"), "Use camera for presence checks");
}

#[cfg(test)]
#[test]
fn hdr_dormant_shortcut_does_not_reserve_a_chord_for_unrelated_settings() {
    let key = "Ctrl+Alt+F9";
    let saved = BTreeMap::from([(HDR_KEY.to_owned(), key.into()), ("pause".to_owned(), key.into())]);
    let mut active = saved.clone();
    without_dormant_hdr(&mut active, false);
    assert!(validate(&active).is_ok());
    assert!(!active.contains_key(HDR_KEY));
    assert_eq!(active.get("pause").map(String::as_str), Some(key));
    assert_eq!(saved.get(HDR_KEY).map(String::as_str), Some(key));

    let mut eligible = saved.clone();
    without_dormant_hdr(&mut eligible, true);
    assert_eq!(eligible, saved);
    if cfg!(windows) {
        assert!(validate(&eligible).unwrap_err().contains("conflicts"));
    } else {
        // Unsupported HDR may be saved, but must never claim a native chord.
        assert_eq!(validate_impl(&eligible, true).unwrap(), validate_impl(&active, true).unwrap());
    }
}

#[cfg(windows)]
#[test]
fn hdr_shortcut_is_unassigned_and_collision_checked_with_existing_actions() {
    assert_eq!(FEATURES[HDR],(HDR_KEY,"Toggle Dolby Vision"));
    assert!(!crate::native::Preferences::default().shortcuts.contains_key(HDR_KEY));
    let bindings=BTreeMap::from([(HDR_KEY.to_owned(),"Ctrl+Alt+F9".into()),("input_1".into(),"Ctrl+Alt+F9".into())]);
    assert!(validate_impl(&bindings,false).is_err());
}
