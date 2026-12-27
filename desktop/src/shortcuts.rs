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
pub const FEATURES: [(&str, &str); 10] = [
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
                        Ok(_) => { *value = candidate; self.cancel(); }
                        Err(reason) => self.error = Some(reason),
                    }
                }
                ui.ctx().request_repaint();
            }
        }
        if self.active == Some(action) {
            ui.label(if cfg!(windows) {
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
    ) -> Result<Option<Self>, String> {
        let bindings = validate_impl(values, true)?;
        if bindings.is_empty() {
            return Ok(None);
        }
        let repaint = ctx.clone();
        native::Registered::new(&bindings, move |id| {
            route.dispatch(&repaint, &output, activation(id, input_epoch));
        })
        .map(|native| Some(Self { _native: native }))
    }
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
        fn GetMessageW(msg: *mut Message, window: *mut c_void, low: u32, high: u32) -> i32;
        fn PostThreadMessageW(id: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
        fn GetLastError() -> u32;
    }

    pub struct Registered(u32, Option<thread::JoinHandle<()>>);
    impl Registered {
        pub fn new(
            bindings: &[(usize, Chord)],
            publish: impl Fn(usize) + Send + 'static,
        ) -> Result<Self, String> {
            let (send, receive) = mpsc::sync_channel(1);
            let layout = unsafe { GetKeyboardLayout(0) };
            let mut mapped = Vec::new();
            for &(index, chord) in bindings {
                let title = action_item(index).1;
                if chord.bits & 8 != 0 || chord.key == 123 {
                    return Err(format!("{title}: reserved by Windows."));
                }
                let binding = if PUNCTUATION.contains(&chord.key) {
                    let scan = unsafe { VkKeyScanExW(u16::from(chord.key), layout) };
                    windows_layout_mapping(scan, chord.bits)
                        .ok_or_else(|| format!("{title}: unsupported key on the active keyboard layout."))?
                } else {
                    (chord.bits, u32::from(chord.key))
                };
                if mapped.iter().any(|&(_, previous)| previous == binding) {
                    return Err(format!("{title}: conflicts with another shortcut on this keyboard layout."));
                }
                mapped.push((index, binding));
            }
            let thread = thread::Builder::new()
                .name("pressense-hotkeys".into())
                .spawn(move || unsafe {
                    let window = ptr::null_mut();
                    let mut msg: Message = std::mem::zeroed();
                    PeekMessageW(&mut msg, window, 0, 0, 0);
                    let mut registered = Vec::new();
                    for (index, (mods, key)) in mapped {
                        if RegisterHotKey(
                            window,
                            index as i32,
                            mods | 0x4000,
                            key,
                        ) == 0
                        {
                            let error = GetLastError();
                            let title = action_item(index).1;
                            let message = if error == 1409 {
                                format!("{title}: shortcut is already occupied.")
                            } else {
                                format!("{title}: Windows refused registration (error {error}).")
                            };
                            let _ = send.send(Err(message));
                            for id in registered {
                                UnregisterHotKey(window, id);
                            }
                            return;
                        }
                        registered.push(index as i32);
                    }
                    if send.send(Ok(GetCurrentThreadId())).is_ok() {
                        while GetMessageW(&mut msg, window, 0, 0) > 0 {
                            if msg.message == HOTKEY && registered.contains(&(msg.wparam as i32)) {
                                publish(msg.wparam);
                            }
                        }
                    }
                    for id in registered {
                        UnregisterHotKey(window, id);
                    }
                })
                .map_err(|error| error.to_string())?;
            let id = receive.recv().map_err(|error| error.to_string())??;
            Ok(Self(id, Some(thread)))
        }
    }

    impl Drop for Registered {
        fn drop(&mut self) {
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
