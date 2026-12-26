//! Per-screen idle policy. Windows handles and application discovery stay in the adapter.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub enabled: bool,
    pub screens: Vec<Screen>,
    pub apps: Vec<Rule>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Screen {
    pub id: String,
    pub enabled: bool,
    pub seconds: u32,
    pub pointer: bool,
    pub focus: bool,
    pub input: bool,
    pub blackout: bool,
    pub brightness: Option<u8>,
}

pub const ADVANCED_BLACKOUT: &str = "  Advanced color (blackout only)";
pub const MAX_APPS: usize = 32;

impl Screen {
    pub fn software_only(&self) -> bool {
        self.blackout && self.brightness.is_none()
    }
    pub fn new(id: String) -> Self {
        Self {
            id,
            enabled: true,
            seconds: 30,
            pointer: true,
            focus: false,
            input: false,
            blackout: true,
            brightness: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub exe: String,
    pub foreground: bool,
    pub pause: bool,
}

pub fn app_name(value: &str) -> Option<String> {
    let name = value.trim().to_lowercase();
    (name.ends_with(".exe")
        && name.len() > 4
        && name.len() <= 255
        && !name.starts_with("pressense")
        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control))
    .then_some(name)
}

impl Settings {
    pub fn turn_off_if_empty(&mut self, was_enabled: bool) {
        if was_enabled && !self.screens.iter().any(|s| s.enabled) {
            self.enabled = false;
        }
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.screens.len() > 16 || self.apps.len() > MAX_APPS {
            return Err("Use up to 16 screens and 32 apps.");
        }
        let mut ids = BTreeSet::new();
        for s in &self.screens {
            if s.id.is_empty()
                || s.id.len() > 512
                || !s.id.is_ascii()
                || s.id.chars().any(char::is_control)
                || !ids.insert(s.id.to_ascii_lowercase())
            {
                return Err("List displays again and select each screen once.");
            }
            if !(1..=86400).contains(&s.seconds) {
                return Err("Set the delay to 1–86,400 seconds.");
            }
            if !(s.pointer || s.focus || s.input) {
                return Err("Keep at least one activity option selected for this screen.");
            }
            if !matches!(
                (s.blackout, s.brightness),
                (true, None | Some(0)) | (false, Some(1..=99))
            ) {
                return Err("Choose blackout or a brightness between 1 and 99%.");
            }
        }
        if self.enabled && !self.screens.iter().any(|s| s.enabled) {
            return Err("Select at least one screen before turning on OLED protection.");
        }
        let mut names = BTreeSet::new();
        for r in &self.apps {
            if app_name(&r.exe).as_ref() != Some(&r.exe) || !names.insert(&r.exe) {
                return Err("Choose a unique app executable for each rule.");
            }
        }
        Ok(())
    }
    pub fn app_pause_reason(
        &self,
        active: Option<&str>,
        running: Option<&BTreeSet<String>>,
    ) -> Option<&'static str> {
        if !self.enabled {
            return Some("OLED protection is off.");
        }
        let mut allowed = !self.apps.iter().any(|r| !r.pause);
        for r in &self.apps {
            let hit = if r.foreground {
                let Some(name) = active else {
                    return Some("Paused. Cannot check the foreground app.");
                };
                name == r.exe
            } else {
                let Some(set) = running else {
                    return Some("Paused. Cannot check running apps.");
                };
                set.contains(&r.exe)
            };
            if hit {
                if r.pause {
                    return Some(if r.foreground {
                        "Paused by an app in front. Check App rules."
                    } else {
                        "Paused by a running app. Check App rules."
                    });
                }
                allowed = true;
            }
        }
        (!allowed).then_some("Paused. No app matches your Only for rules.")
    }
}

#[derive(Default)]
pub struct Idle {
    last: BTreeMap<String, u64>,
    sample: Option<(u64, u32)>,
}

#[derive(Clone, Copy)]
pub struct Activity {
    pub pointer: bool,
    pub focus: bool,
}

impl Activity {
    fn matches(self, s: &Screen, input_changed: bool) -> bool {
        (s.pointer && self.pointer) || (s.focus && self.focus) || (s.input && input_changed)
    }
}

impl Idle {
    // Begin every route with a full delay. Never catch up after suspension or a lost sample.
    pub fn step(
        &mut self,
        settings: &Settings,
        now: u64,
        input: u32,
        screens: &BTreeMap<String, Activity>,
    ) -> Vec<usize> {
        let prior = self.sample.replace((now, input));
        let changed = prior.is_some_and(|(_, tick)| tick != input);
        if !settings.enabled || prior.is_none_or(|(t, _)| now < t || now - t > 2000) {
            self.last.clear();
        }
        let mut idle = vec![];
        for (i, s) in settings.screens.iter().enumerate() {
            let Some(a) = screens.get(&s.id).filter(|_| settings.enabled && s.enabled) else {
                self.last.remove(&s.id);
                continue;
            };
            let last = self.last.entry(s.id.clone()).or_insert(now);
            let elapsed = now.saturating_sub(*last);
            let due = elapsed >= u64::from(s.seconds) * 1000;
            if a.matches(s, changed) {
                *last = now;
            } else if due {
                idle.push(i)
            }
        }
        idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn policy() -> Settings {
        Settings {
            enabled: true,
            screens: vec![
                Screen {
                    seconds: 1,
                    ..Screen::new("A".into())
                },
                Screen {
                    seconds: 2,
                    focus: true,
                    pointer: false,
                    ..Screen::new("B".into())
                },
            ],
            apps: vec![],
        }
    }
    fn activity() -> BTreeMap<String, Activity> {
        ["A", "B"]
            .map(|id| {
                (
                    id.to_string(),
                    Activity {
                        pointer: false,
                        focus: false,
                    },
                )
            })
            .into()
    }
    #[test]
    fn per_screen_idle_then_input_and_reconnect() {
        let p = policy();
        let mut a = activity();
        let mut timer = Idle::default();
        assert!(timer.step(&p, 0, 0, &a).is_empty());
        assert_eq!(timer.step(&p, 1000, 0, &a), [0]);
        assert_eq!(timer.step(&p, 2000, 0, &a), [0, 1]);
        assert_eq!(timer.step(&p, 2001, 1, &a), [0, 1]);
        a.remove("A");
        assert_eq!(timer.step(&p, 3001, 1, &a), [1]);
        assert_eq!(timer.step(&p, 4001, 1, &activity()), [1]);
        assert!(timer.step(&p, 8000, 1, &activity()).is_empty());
    }
    #[test]
    fn selected_activity_is_local_even_after_blackout() {
        for mask in 1..8 {
            for event in 0..8 {
                let mut p = policy();
                let s = &mut p.screens[0];
                s.pointer = mask & 1 != 0;
                s.focus = mask & 2 != 0;
                s.input = mask & 4 != 0;
                let mut timer = Idle::default();
                let mut a = activity();
                timer.step(&p, 0, 0, &a);
                assert_eq!(timer.step(&p, 2000, 0, &a), [0, 1]);
                a.insert("A".into(), Activity { pointer: event & 1 != 0, focus: event & 2 != 0 });
                let idle = timer.step(&p, 2001, event & 4, &a);
                assert_eq!(idle.contains(&0), mask & event == 0, "mask {mask}, event {event}");
                assert!(idle.contains(&1));
            }
        }
        let mut p = policy();
        p.screens[0].enabled = false;
        let mut timer = Idle::default();
        timer.step(&p, 0, 0, &activity());
        assert_eq!(timer.step(&p, 2000, 0, &activity()), [1]);
    }
    #[test]
    fn stationary_pointer_focus_overlap_and_system_input() {
        let mut p = policy();
        let mut a = activity();
        a.get_mut("A").unwrap().pointer = true;
        a.get_mut("B").unwrap().focus = true;
        let mut timer = Idle::default();
        for t in [0, 1000, 2000] {
            assert!(timer.step(&p, t, 0, &a).is_empty())
        }
        p.screens[0].input = true;
        assert!(timer.step(&p, 2600, 1, &activity()).is_empty());
        assert!(timer.step(&p, 3000, 1, &activity()).is_empty());
        assert_eq!(timer.step(&p, 3600, 1, &activity()), [0]);
    }
    #[test]
    fn foreground_and_running_are_independent_and_exceptions_win() {
        let mut p = policy();
        p.apps.push(Rule {
            exe: "editor.exe".into(),
            foreground: true,
            pause: false,
        });
        p.apps.push(Rule {
            exe: "call.exe".into(),
            foreground: false,
            pause: true,
        });
        let mut running = BTreeSet::from(["editor.exe".into()]);
        assert!(p
            .app_pause_reason(Some("other.exe"), Some(&running))
            .unwrap()
            .contains("Only for"));
        assert_eq!(p.app_pause_reason(Some("editor.exe"), Some(&running)), None);
        running.insert("call.exe".into());
        assert_eq!(
            p.app_pause_reason(Some("editor.exe"), Some(&running)),
            Some("Paused by a running app. Check App rules.")
        );
        assert!(p
            .app_pause_reason(Some("editor.exe"), None)
            .unwrap()
            .contains("Cannot check running"));
        assert!(p
            .app_pause_reason(None, Some(&running))
            .unwrap()
            .contains("Cannot check the foreground"));
        p.apps[1].foreground = true;
        assert_eq!(
            p.app_pause_reason(Some("call.exe"), Some(&running)),
            Some("Paused by an app in front. Check App rules.")
        );
        assert_eq!(app_name(" Game.EXE ").as_deref(), Some("game.exe"));
        assert_eq!(app_name("PresSense-desktop.exe"), None);
        assert_eq!(app_name(r"C:\private\app.exe"), None);
    }
    #[test]
    fn invalid_screen_edits_name_only_the_invalid_setting() {
        let mut p = policy();
        p.screens[0].seconds = 0;
        assert_eq!(
            p.validate().unwrap_err(),
            "Set the delay to 1–86,400 seconds."
        );
        p.screens[0].seconds = 1;
        p.screens[0].pointer = false;
        assert_eq!(
            p.validate().unwrap_err(),
            "Keep at least one activity option selected for this screen."
        );
    }
    #[test]
    fn empty_duplicate_and_invalid_routes_fail_closed() {
        let mut p: Settings = serde_json::from_str("{}").unwrap();
        assert!(!p.enabled);
        p.enabled = true;
        assert!(p.validate().is_err());
        p = policy();
        assert!(p.validate().is_ok());
        p.screens[1].id = "a".into();
        assert!(p.validate().is_err());
        p.screens.pop();
        p.screens[0].pointer = false;
        assert!(p.validate().is_err());
    }
}

#[cfg(windows)]
#[path = "oled_windows.rs"]
mod windows;
#[cfg(windows)]
pub use windows::Controller;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[repr(C)]
struct Level {
    low: u32,
    value: u32,
    high: u32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Held {
    original: Level,
    target: u32,
}
impl Held {
    fn new(original: Level, percent: u8) -> Option<Self> {
        let range = original.high.checked_sub(original.low)?;
        let target = original.low.checked_add(
            (u64::from(range) * u64::from(percent) / 100)
                .try_into()
                .ok()?,
        )?;
        (percent < 100 && target < original.value && original.value <= original.high)
            .then_some(Self { original, target })
    }
    fn restore(self, current: Level) -> Restore {
        if self.original.low != current.low
            || self.original.high != current.high
            || self.target < current.low
            || self.target >= self.original.value
            || self.original.value > current.high
        {
            Restore::Hold
        } else if self.target == current.value {
            Restore::Set(self.original.value)
        } else {
            Restore::Leave
        }
    }
}
#[derive(Debug, PartialEq)]
enum Restore {
    Hold,
    Leave,
    Set(u32),
}

#[test]
fn dim_never_brightens_or_overwrites_a_manual_change() {
    let start = Level {
        low: 5,
        value: 75,
        high: 105,
    };
    let held = Held::new(start, 15).unwrap();
    assert_eq!(held.target, 20);
    assert!(Held::new(start, 90).is_none());
    assert_eq!(held.restore(Level { value: 20, ..start }), Restore::Set(75));
    assert_eq!(held.restore(Level { value: 60, ..start }), Restore::Leave);
    assert_eq!(
        held.restore(Level {
            high: 200,
            value: 20,
            ..start
        }),
        Restore::Hold
    );
}
