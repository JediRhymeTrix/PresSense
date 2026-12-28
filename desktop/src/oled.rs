//! Per-screen idle policy. Windows handles and application discovery stay in the adapter.
pub use crate::control::oled_change::{Action, Method, Mode, Overrides, PlaybackPolicy, Sources};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub enabled: bool,
    #[serde(skip_serializing_if = "not_enabled")]
    pub playback_only: bool,
    pub screens: Vec<Screen>,
    pub mode: Mode,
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

fn not_enabled(value: &bool) -> bool { !*value }

pub const ADVANCED_BLACKOUT: &str = "  Advanced color (blackout only)";
pub const MAX_SCREENS: usize = 16;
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
    #[serde(alias = "pause", deserialize_with = "read_action")]
    pub action: Action,
    #[serde(default, skip_serializing_if = "PlaybackPolicy::is_inherit")]
    pub playback: PlaybackPolicy,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, Overrides>,
}

fn read_action<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Action, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Value {
        Current(Action),
        Legacy(bool),
    }
    Ok(match Value::deserialize(d)? {
        Value::Current(a) => a,
        Value::Legacy(true) => Action::Off,
        Value::Legacy(false) => Action::Only,
    })
}

impl Screen {
    pub fn sources(&self) -> Sources {
        Sources {
            pointer: self.pointer,
            focus: self.focus,
            input: self.input,
        }
    }
    pub fn method(&self) -> Method {
        match self.brightness {
            None => Method::Blackout,
            Some(0) => Method::Minimum,
            Some(v) => Method::Dim(v),
        }
    }
    pub fn customized(&self, o: Overrides) -> Self {
        let mut s = self.clone();
        if let Some(e) = o.enabled {
            s.enabled = e
        }
        if let Some(t) = o.seconds {
            s.seconds = t
        }
        if let Some(a) = o.activity {
            s.pointer = a.pointer;
            s.focus = a.focus;
            s.input = a.input
        }
        if let Some(m) = o.method {
            (s.blackout, s.brightness) = match m {
                Method::Blackout => (true, None),
                Method::Minimum => (true, Some(0)),
                Method::Dim(v) => (false, Some(v)),
            };
        }
        s
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        let s = self;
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
        Ok(())
    }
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

#[derive(Debug, PartialEq, Eq)]
pub struct Pause {
    pub reason: &'static str,
    pub rule: Option<usize>,
}
impl From<&'static str> for Pause {
    fn from(reason: &'static str) -> Self {
        Self { reason, rule: None }
    }
}

impl Settings {
    pub fn turn_off_if_empty(&mut self, was_enabled: bool) {
        if was_enabled && !self.screens.iter().any(|s| s.enabled) {
            self.enabled = false;
        }
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.screens.len() > MAX_SCREENS || self.apps.len() > MAX_APPS {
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
            s.validate()?;
        }
        if (self.enabled || self.mode == Mode::ForceOn) && !self.screens.iter().any(|s| s.enabled) {
            return Err("Select at least one screen before turning on OLED protection.");
        }
        let mut names = BTreeSet::new();
        for r in &self.apps {
            if app_name(&r.exe).as_ref() != Some(&r.exe) || !names.insert(&r.exe) {
                return Err("Choose a unique app executable for each rule.");
            }
            for (id, o) in &r.overrides {
                let base = self
                    .screens
                    .iter()
                    .find(|s| s.id == *id)
                    .ok_or("Choose a saved display.")?;
                base.customized(*o).validate()?;
            }
        }
        Ok(())
    }
    pub fn remove_screen(&mut self, index: usize) {
        let id = self.screens.remove(index).id;
        for r in &mut self.apps {
            r.overrides.remove(&id);
        }
        if !self.screens.iter().any(|s| s.enabled) && self.mode == Mode::ForceOn {
            self.mode = Mode::ForceOff;
        }
    }
    pub fn toggle(&mut self, on: bool) {
        if self.apps.is_empty() {
            self.enabled = on;
            self.mode = Mode::Follow;
        } else if !on {
            self.mode = Mode::ForceOff;
        } else {
            self.mode = Mode::Follow;
            if !self.armed() {
                self.enabled = true;
            }
        }
    }
    pub fn armed(&self) -> bool {
        match self.mode {
            Mode::ForceOff => false,
            Mode::ForceOn => true,
            Mode::Follow => {
                self.enabled
                    || (!self.screens.is_empty()
                        && self.apps.iter().any(|r| r.action == Action::On))
            }
        }
    }
    pub fn may_dim(&self) -> bool {
        self.screens.iter().any(|s| s.brightness.is_some())
            || self.apps.iter().any(|r| {
                r.overrides
                    .values()
                    .any(|o| matches!(o.method, Some(Method::Minimum | Method::Dim(_))))
            })
    }
    #[cfg(test)]
    pub fn app_pause_reason(
        &self,
        active: Option<&str>,
        running: Option<&BTreeSet<String>>,
    ) -> Option<&'static str> {
        self.matches(active, running).err().map(|pause| pause.reason)
    }
    pub fn matches(
        &self,
        active: Option<&str>,
        running: Option<&BTreeSet<String>>,
    ) -> Result<u32, Pause> {
        if self.mode == Mode::ForceOn {
            return Ok(0);
        }
        if !self.armed() {
            return Err("OLED protection is off.".into());
        }
        let mut hits = 0;
        let mut enabled = self.enabled;
        let mut allowed = !self.apps.iter().any(|r| r.action == Action::Only);
        for (i, r) in self.apps.iter().enumerate() {
            let hit = if r.foreground {
                active.ok_or("Paused. Cannot check the foreground app.")? == r.exe
            } else {
                running
                    .ok_or("Paused. Cannot check running apps.")?
                    .contains(&r.exe)
            };
            if !hit {
                continue;
            }
            hits |= 1u32 << i;
            match r.action {
                Action::Off => {
                    return Err(Pause { rule: Some(i), reason: if r.foreground {
                        "Paused by an app in front. Check App rules."
                    } else {
                        "Paused by a running app. Check App rules."
                    } })
                }
                Action::Only => allowed = true,
                Action::On => {
                    enabled = true;
                    allowed = true
                }
                Action::Inherit => (),
            }
        }
        if !enabled {
            return Err("Waiting for an app that turns protection on.".into());
        }
        if !allowed {
            return Err("Paused. No app matches your Only for rules.".into());
        }
        Ok(hits)
    }
    // A matching foreground rule outranks the first matching running rule,
    // exactly as screen overrides. Off/Only/On admission is resolved first.
    fn matching_rules(&self, hits: u32) -> impl Iterator<Item = (usize, &Rule)> {
        self.apps.iter().enumerate().filter(move |(i, _)| hits & (1 << i) != 0)
    }

    pub fn playback_choice(&self, hits: u32) -> PlaybackChoice {
        let explicit = self.matching_rules(hits).min_by_key(|(_, rule)| !rule.foreground)
            .and_then(|(i, rule)| match rule.playback {
                PlaybackPolicy::Inherit => None,
                PlaybackPolicy::Require => Some((i, true)),
                PlaybackPolicy::Ignore => Some((i, false)),
            });
        PlaybackChoice { rule: explicit.map(|(i, _)| i),
            required: explicit.map_or(self.playback_only, |(_, required)| required) }
    }

    pub fn effective(&self, hits: u32) -> Self {
        let screens = self
            .screens
            .iter()
            .map(|s| {
                self.matching_rules(hits)
                    .filter_map(|(_, r)| r.overrides.get(&s.id).map(|o| (!r.foreground, o)))
                    .min_by_key(|(running, _)| *running)
                    .map_or_else(|| s.clone(), |(_, o)| s.customized(*o))
            })
            .collect();
        Self {
            enabled: true,
            playback_only: self.playback_choice(hits).required,
            screens,
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackChoice {
    rule: Option<usize>,
    pub required: bool,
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
    pub fn reset_changed(&mut self, previous: &Settings, next: &Settings) {
        for (a, b) in previous.screens.iter().zip(&next.screens) {
            if a != b {
                self.last.remove(&a.id);
            }
        }
    }
    pub fn reset_playback(&mut self, next: &Settings) {
        for s in next.screens.iter().filter(|screen| screen.software_only()) {
            self.last.remove(&s.id);
        }
    }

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
    #[test]
    fn per_app_playback_precedence_inheritance_and_off_are_deterministic() {
        let mut p = policy();
        p.apps=serde_json::from_str(r#"[{"exe":"first.exe","action":"inherit","foreground":false,"playback":"require"},{"exe":"second.exe","action":"inherit","foreground":false,"playback":"ignore"},{"exe":"front.exe","action":"inherit","foreground":true,"playback":"ignore"},{"exe":"legacy.exe","action":"inherit","foreground":true},{"exe":"off.exe","action":"off","foreground":true,"playback":"require"}]"#).unwrap();
        let running = BTreeSet::from(["first.exe".into(), "second.exe".into()]);
        let bits = |front| p.matches(Some(front), Some(&running)).unwrap();
        assert!(p.effective(bits("other.exe")).playback_only);
        assert!(!p.effective(bits("front.exe")).playback_only);
        assert!(!p.effective(bits("legacy.exe")).playback_only);
        assert!(p.matches(Some("off.exe"), Some(&running)).is_err());
        assert!(p.effective(bits("other.exe")).screens == p.effective(bits("front.exe")).screens);
        assert_ne!(p.playback_choice(bits("other.exe")), p.playback_choice(bits("front.exe")));
        let bytes = serde_json::to_vec(&p).unwrap();
        assert_eq!(serde_json::from_slice::<Settings>(&bytes).unwrap(), p);
        assert!(serde_json::to_value(&p.apps[3]).unwrap().get("playback").is_none());
        p.playback_only = true;
        assert!(p.effective(p.matches(Some("legacy.exe"), Some(&running)).unwrap()).playback_only);
        p.mode = Mode::ForceOn;
        assert!(p.effective(p.matches(Some("front.exe"), Some(&running)).unwrap()).playback_only);
    }

    #[test]
    #[cfg(windows)]
    fn app_admission_global_playback_and_independent_output_idle_are_distinct() {
        use crate::oled_playback_gate::Interval;
        let mut p = policy();
        p.enabled = false;
        p.playback_only = false;
        p.screens[0].seconds = 1;
        p.screens[1].seconds = 1;
        p.apps = serde_json::from_str(r#"[{"exe":"editor.exe","action":"on","foreground":true,"playback":"require"},{"exe":"blocked.exe","action":"off","foreground":true,"playback":"ignore"}]"#).unwrap();
        let running = BTreeSet::from(["unrelated-player.exe".into()]);
        assert!(p.matches(Some("unrelated-player.exe"), Some(&running)).is_err());
        assert!(p.matches(Some("blocked.exe"), Some(&running)).is_err());
        let hits = p.matches(Some("editor.exe"), Some(&running)).unwrap();
        let selected = p.effective(hits);
        assert!(selected.enabled && selected.playback_only);
        assert!(!p.playback_only); // the app rule overrides the global setting, and is not player identity.
        let mut idle = Idle::default();
        let mut clock = Interval::default();
        let mut screens = BTreeMap::from([
            ("A".into(), Activity { pointer:false, focus:false }),
            ("B".into(), Activity { pointer:false, focus:false })
        ]);
        assert!(idle.step(&selected, 0, 0, &screens).is_empty()); // boot in background
        assert!(!clock.eligible(1000, 1000)); // idle without supported playback is insufficient
        clock.update(Some(41), 450); // one positive global observation from any player
        assert_eq!(idle.step(&selected, 1000, 0, &screens), vec![0, 1]);
        assert!(!clock.eligible(1449, 1000));
        screens.remove("B"); // independent route/source eligibility
        assert_eq!(idle.step(&selected, 1450, 0, &screens), vec![0]);
        assert!(clock.eligible(1450, 1000));
        clock.update(None, 1451); // unsupported/revoked does not inherit a positive interval
        assert!(!clock.eligible(10_000, 1000));
        p.mode = Mode::ForceOff;
        assert!(!p.armed() && p.matches(Some("editor.exe"), Some(&running)).is_err());
    }

    #[test]
    fn playback_rule_transition_resets_equal_software_screen_only() {
        let mut p = policy();
        p.screens[1].brightness = Some(20);
        p.apps=serde_json::from_str(r#"[{"exe":"a.exe","action":"inherit","foreground":true,"playback":"require"},{"exe":"b.exe","action":"inherit","foreground":true,"playback":"require"},{"exe":"c.exe","action":"inherit","foreground":true,"playback":"ignore"}]"#).unwrap();
        let mut idle = Idle::default();
        idle.last = BTreeMap::from([("A".into(), 1), ("B".into(), 2)]);
        let previous = p.effective(1);
        for next in [2, 4] {
            let effective = p.effective(next);
            assert_eq!(previous.screens, effective.screens);
            assert_ne!(p.playback_choice(1), p.playback_choice(next));
            idle.reset_playback(&effective);
            assert_eq!(idle.last, BTreeMap::from([("B".into(), 2)]));
        }
    }

    #[test]
    fn app_override_profile_loads() {
        let mut p = policy();
        p.enabled = false;
        let mut json = serde_json::to_value(&p).unwrap();
        json["apps"] = serde_json::json!([{"exe":"editor.exe","foreground":true,"action":"on",
            "overrides":{"A":{"seconds":60},"B":{"enabled":false}}}]);
        let loaded: Settings = serde_json::from_value(json).unwrap();
        loaded.validate().unwrap();
    }

    #[test]
    fn matched_off_status_uses_the_first_off_rule_in_saved_order() {
        let mut p = policy();
        p.enabled = true;
        p.apps = serde_json::from_str(r#"[{"exe":"music.exe","action":"on","foreground":false},
            {"exe":"call.exe","action":"off","foreground":false},
            {"exe":"game.exe","action":"off","foreground":true}]"#).unwrap();
        let running = BTreeSet::from(["music.exe".into(), "call.exe".into()]);
        let paused = p.matches(Some("game.exe"), Some(&running)).unwrap_err();
        assert_eq!(paused.rule, Some(1));
        assert!(!paused.reason.contains("call.exe"));
        let paused = p.matches(Some("game.exe"), Some(&BTreeSet::new())).unwrap_err();
        assert_eq!(paused.rule, Some(2));
        assert_eq!(p.matches(None, None).unwrap_err().rule, None);
    }

    #[test]
    fn default_off_can_arm_and_force_modes_bypass_every_app() {
        let mut p = policy();
        p.enabled = false;
        p.apps=serde_json::from_str(r#"[{"exe":"player.exe","action":"on","foreground":true,"overrides":{"A":{"seconds":60,"method":{"dim":24}},"B":{"enabled":false}}},{"exe":"call.exe","foreground":false,"pause":true}]"#).unwrap();
        let empty = BTreeSet::new();
        assert!(p.armed());
        assert!(p.matches(Some("other.exe"), Some(&empty)).is_err());
        let rule = p.matches(Some("player.exe"), Some(&empty)).unwrap();
        let effective = p.effective(rule);
        assert_eq!(effective.screens[0].seconds, 60);
        assert_eq!(effective.screens[0].brightness, Some(24));
        assert!(!effective.screens[1].enabled);
        let call = BTreeSet::from(["call.exe".into()]);
        for default in [false, true] {
            p.enabled = default;
            assert!(p.matches(Some("player.exe"), Some(&call)).is_err());
        }
        p.mode = Mode::ForceOn;
        assert_eq!(
            p.effective(p.matches(None, None).unwrap()).screens,
            p.screens
        );
        p.mode = Mode::ForceOff;
        assert!(!p.armed());
        assert!(p.matches(Some("player.exe"), Some(&empty)).is_err());
        p.enabled = false;
        p.toggle(true);
        assert!(p.armed() && !p.enabled);
        assert_eq!(
            p.effective(p.matches(Some("player.exe"), Some(&empty)).unwrap()),
            effective
        );
    }

    #[test]
    fn app_inherits_live_defaults_and_only_changed_screen_restarts() {
        let mut p = policy();
        p.apps=serde_json::from_str(r#"[{"exe":"music.exe","action":"inherit","foreground":false,"overrides":{"A":{"seconds":8}}},{"exe":"player.exe","action":"inherit","foreground":true,"overrides":{"A":{"activity":{"focus":true,"pointer":false,"input":false}}}}]"#).unwrap();
        p.screens[0].seconds = 3;
        let running = BTreeSet::from(["music.exe".into()]);
        let a = p.effective(p.matches(Some("other.exe"), Some(&running)).unwrap());
        let b = p.effective(p.matches(Some("player.exe"), Some(&running)).unwrap());
        assert_eq!(a.screens[0].seconds, 8);
        assert!(b.screens[0].focus && !b.screens[0].pointer);
        assert_eq!(b.screens[0].seconds, 3);
        assert_eq!(b.screens[1], p.screens[1]);
        let mut idle = Idle::default();
        idle.last = BTreeMap::from([("A".into(), 1), ("B".into(), 1)]);
        idle.reset_changed(&a, &b);
        assert_eq!(idle.last, BTreeMap::from([("B".into(), 1)]));
        assert_eq!(
            serde_json::from_slice::<Settings>(&serde_json::to_vec(&p).unwrap()).unwrap(),
            p
        );
        for bad in [
            r#"{"seconds":0}"#,
            r#"{"activity":{"pointer":false,"focus":false,"input":false}}"#,
            r#"{"method":{"dim":0}}"#,
        ] {
            p.apps[0]
                .overrides
                .insert("A".into(), serde_json::from_str(bad).unwrap());
            assert!(p.validate().is_err());
        }
        p.remove_screen(0);
        assert!(p.apps.iter().all(|r| r.overrides.is_empty()));
        p.validate().unwrap();
    }

    fn policy() -> Settings {
        Settings {
            playback_only: false,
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
            mode: Mode::Follow,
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
            action: Action::Only, playback: Default::default(),
            overrides: Default::default(),
        });
        p.apps.push(Rule {
            exe: "call.exe".into(),
            foreground: false,
            action: Action::Off, playback: Default::default(),
            overrides: Default::default(),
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

#[cfg(any(windows, test))]
#[path = "oled_settings_view.rs"]
mod settings_view;
#[cfg(windows)]
#[path = "oled_windows.rs"]
mod windows;
#[cfg(windows)]
pub use windows::Controller;
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
pub(crate) use windows::{PreparedProtection, StagedProtectionSettings, scoped_running_apps, scoped_foreground_app};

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

#[cfg(test)]
#[test]
fn oled_playback_preferences_are_default_off_and_preserved_by_effective_rules() {
    let old = r#"{"enabled":true,"screens":[],"mode":"follow","apps":[]}"#;
    let mut settings: Settings = serde_json::from_str(old).unwrap();
    assert!(!settings.playback_only);
    assert_eq!(serde_json::to_string(&settings).unwrap(), old);
    settings.playback_only = true;
    assert!(settings.effective(0).playback_only);
    assert!(serde_json::from_str::<Settings>(&serde_json::to_string(&settings).unwrap())
        .unwrap().playback_only);
}

#[cfg(all(test, windows))]
#[test]
fn oled_playback_rule_change_keeps_other_screen_covered() {
    use crate::oled_playback_gate::Interval;
    let mut a = Screen::new("A".into());
    a.seconds = 1;
    let mut b = Screen::new("B".into());
    b.seconds = 1;
    let current = Settings { enabled: true, playback_only: true, screens: vec![a, b], ..Default::default() };
    let now = 1500;
    let mut interval = Interval::default();
    interval.update(Some(2), 0);
    let mut idle = Idle::default();
    let active = BTreeMap::from([("A".into(), Activity { pointer: false, focus: false }),
                                ("B".into(), Activity { pointer: false, focus: false })]);
    idle.step(&current, 0, 0, &active);
    assert_eq!(idle.step(&current, now, 0, &active), vec![0, 1]);
    let mut after = current.clone();
    after.screens[0].seconds = 2;
    idle.reset_changed(&current, &after);
    let mut desired = idle.step(&after, now, 0, &active);
    desired.retain(|&i| interval.eligible(now, u64::from(after.screens[i].seconds) * 1000));
    assert_eq!(desired, vec![1]);
}
