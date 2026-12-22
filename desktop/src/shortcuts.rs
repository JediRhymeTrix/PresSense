use std::collections::BTreeMap;
use std::sync::mpsc::Sender;

use eframe::egui;

use crate::{inputs, platform::Action};

pub const FEATURES: [(&str, &str); 8] = [
    ("pause", "Pause / resume presence monitoring"),
    ("camera_master", "Toggle camera use"),
    ("camera_pre_sleep", "Toggle camera before sleep"),
    ("camera_pre_wake", "Toggle camera before wake"),
    ("keep_awake_display", "Toggle keep display awake"),
    ("keep_awake_system", "Toggle keep system awake"),
    ("auto_lock_ms", "Toggle lock on absence"),
    ("away_action", "Toggle presence display sleep"),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Chord {
    bits: u32,
    key: u8,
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
                    let bytes = part.as_bytes();
                    let code = match bytes {
                        [c] if c.is_ascii_alphanumeric() => *c,
                        _ => part
                            .strip_prefix('F')
                            .and_then(|num| num.parse::<u8>().ok())
                            .filter(|num| (1..=12).contains(num))
                            .map(|num| 111 + num)
                            .ok_or("Use one letter, digit or F1–F12 as the key.")?,
                    };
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
        if bits & 11 == 0 || (bits == 8 && matches!(key, Some(b'Q' | b'L' | b'W'))) {
            return Err("Use Ctrl, Alt or Command and choose a shortcut outside reserved system combinations.");
        }
        Ok(Self {
            bits,
            key: key.ok_or("Enter a key after the modifiers.")?,
        })
    }
}

pub fn capture(ui: &mut egui::Ui, value: &mut String) {
    let id = ui.next_auto_id();
    let armed = ui.memory(|m| m.has_focus(id));
    let label = if armed { "Press combination or Esc" } else if value.is_empty() { "Record shortcut" } else { value.as_str() };
    let button = ui.button(label);
    if button.clicked() { button.request_focus(); }
    if armed && button.has_focus() {
        let key = ui.input(|i| i.events.iter().find_map(|event| match event {
            egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some((*key, *modifiers)),
            _ => None,
        }));
        if let Some((key, mods)) = key {
            let mut parts = Vec::new();
            if mods.ctrl { parts.push("Ctrl"); }
            if mods.alt { parts.push("Alt"); }
            if mods.shift { parts.push("Shift"); }
            if mods.mac_cmd { parts.push("Cmd"); }
            parts.push(key.name());
            let candidate = parts.join("+");
            if key == egui::Key::Escape {
                button.surrender_focus();
            } else if Chord::parse(&candidate).is_ok() {
                *value = candidate;
                button.surrender_focus();
            } else {
                ui.label("Use Ctrl, Alt or Command with a letter, digit or F1-F12.");
            }
        }
    }
    if !value.is_empty() && ui.small_button("Clear").clicked() { value.clear(); }
}

#[test]
fn capture_in_focused_widget_without_os_registration() {
    let ctx = egui::Context::default();
    let mut value = String::new();
    for second in [false, true] {
        let mut input = egui::RawInput::default();
        if second {
            input.events.push(egui::Event::Key {
                key: egui::Key::F9, physical_key: None, pressed: true, repeat: false,
                modifiers: egui::Modifiers { ctrl: true, alt: true, ..Default::default() },
            });
        }
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let id = ui.next_auto_id();
                if !second { ui.memory_mut(|m| m.request_focus(id)); }
                capture(ui, &mut value);
            });
        });
    }
    assert_eq!(value, "Ctrl+Alt+F9");
}

pub fn supported(index: usize) -> bool {
    crate::platform::SUPPORTED && index < FEATURES.len()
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
        if platform_only && !crate::platform::SUPPORTED {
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

pub struct Shortcuts {
    _native: native::Registered,
}

impl Shortcuts {
    pub fn register(
        values: &BTreeMap<String, String>,
        ctx: &egui::Context,
        output: Sender<Action>,
        input_epoch: u64,
    ) -> Result<Option<Self>, String> {
        let bindings = validate_impl(values, true)?;
        if bindings.is_empty() {
            return Ok(None);
        }
        let repaint = ctx.clone();
        native::Registered::new(&bindings, move |id| {
            let action = if id < FEATURES.len() {
                Action::Shortcut(id)
            } else {
                Action::Input(input_epoch, id - FEATURES.len())
            };
            let _ = output.send(action);
            repaint.request_repaint();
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
    use super::{action_item, Chord};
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
    }

    pub struct Registered(u32, Option<thread::JoinHandle<()>>);
    impl Registered {
        pub fn new(
            bindings: &[(usize, Chord)],
            publish: impl Fn(usize) + Send + 'static,
        ) -> Result<Self, String> {
            let (send, receive) = mpsc::sync_channel(1);
            let bindings = bindings.to_vec();
            let thread = thread::Builder::new()
                .name("pressense-hotkeys".into())
                .spawn(move || unsafe {
                    let window = ptr::null_mut();
                    let mut msg: Message = std::mem::zeroed();
                    PeekMessageW(&mut msg, window, 0, 0, 0);
                    let mut registered = Vec::new();
                    for (index, chord) in bindings {
                        if RegisterHotKey(
                            window,
                            index as i32,
                            chord.bits | 0x4000,
                            u32::from(chord.key),
                        ) == 0
                        {
                            let _ = send.send(Err(format!(
                                "Windows could not register {}. Choose an unused combination.",
                                action_item(index).1
                            )));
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
    use super::{action_item, Chord, ACTION_COUNT};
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
                    let bits = chord.bits;
                    let modifiers = ((bits & 1) << 11)
                        | ((bits & 2) << 11)
                        | ((bits & 4) << 7)
                        | ((bits & 8) << 5);
                    let id = HotKeyId {
                        signature: SIGNATURE,
                        index: index as u32,
                    };
                    let mut native = ptr::null_mut();
                    if RegisterEventHotKey(
                        hardware_key(chord.key),
                        modifiers,
                        id,
                        target,
                        1,
                        &mut native,
                    ) != 0
                    {
                        return Err(format!(
                            "macOS could not register {}. Choose an unused combination.",
                            action_item(index).1
                        ));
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
