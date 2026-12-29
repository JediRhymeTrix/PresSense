//! Review one local OLED edit. External clients never receive display paths or app names.
use super::{inputs, shortcuts, Desktop};
use crate::{
    control::{Answer, Fault, OledChange},
    oled::{app_name, Action, Overrides, PlaybackPolicy, Settings},
};
use eframe::egui;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

fn token(kind: &str, name: &str) -> Result<String, Fault> {
    static SESSION: OnceLock<Option<[u8; 32]>> = OnceLock::new();
    let key = SESSION
        .get_or_init(|| {
            let mut key = [0; 32];
            getrandom::getrandom(&mut key).ok()?;
            Some(key)
        })
        .as_ref()
        .ok_or(Fault::Unavailable)?;
    let hash = Sha256::new()
        .chain_update(key)
        .chain_update(kind)
        .chain_update(name)
        .finalize();
    Ok(hex::encode(&hash[..16]))
}

enum Change {
    Settings(Settings),
    Shortcut(String),
}
pub(super) struct Proposal {
    pub text: String,
    change: Change,
}

impl Desktop {
    fn oled_choices(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        let listed = &self.display_choices;
        listed
            .iter()
            .map(|(label, id)| (id.as_str(), Some(label.as_str())))
            .chain(
                self.oled
                    .settings
                    .screens
                    .iter()
                    .filter(|s| !listed.iter().any(|(_, id)| id == &s.id))
                    .map(|s| (s.id.as_str(), None)),
            )
    }

    pub(super) fn oled_options(&self) -> Answer {
        let mut screens = Vec::new();
        for (i, (id, label)) in self.oled_choices().enumerate() {
            if i >= 48 {
                return Err(Fault::Unavailable);
            }
            let saved = self.oled.settings.screens.iter().find(|s| s.id == id);
            screens.push(json!({"target":token("screen",id)?,"list_position":label.map(|_|i+1),
                "listed_sdr":label.map(|l|l.ends_with("  SDR")),
                "software_blackout_only":label.map(|l|l.ends_with(crate::oled::ADVANCED_BLACKOUT)),
                "settings":saved.map(|s|json!({"enabled":s.enabled,"seconds":s.seconds,"pointer":s.pointer,
                    "input":s.input,"focus":s.focus,"blackout":s.blackout,"brightness":s.brightness}))}));
        }
        let mut rules = vec![];
        for rule in &self.oled.settings.apps {
            let mut overrides = vec![];
            for (id, settings) in &rule.overrides {
                overrides.push(json!({"screen":token("screen",id)?,"settings":settings}));
            }
            rules.push(json!({"target":token("rule",&rule.exe)?,"foreground":rule.foreground,"pause":rule.action==Action::Off,"action":rule.action,"playback":rule.playback,"overrides":overrides}));
        }
        let options=
            json!({"screens":screens,"rules":rules,"enabled":self.oled.settings.armed(),"default_enabled":self.oled.settings.enabled,"mode":self.oled.settings.mode,
            "shortcut_assigned":self.saved_prefs.shortcuts.get("oled").is_some_and(|s|!s.is_empty()),
            "source":"loaded_settings_and_last_display_list","live_verified":false});
        // Leave space for the versioned response envelope in the 32 KiB pipe.
        if serde_json::to_vec(&options).map_err(|_|Fault::Internal)?.len()>31*1024 {
            return Err(Fault::TooLarge);
        }
        Ok(options)
    }

    pub(super) fn oled_proposal(&self, change: &OledChange) -> Result<Proposal, Fault> {
        use OledChange::*;
        let mut next = self.oled.settings.clone();
        let mut text = match change {
            Shortcut { chord } => {
                let mut keys = self.shortcut_draft.clone();
                if keys.get("oled").map_or("", String::as_str) == chord {
                    return Err(Fault::Conflict);
                }
                keys.insert("oled".into(), chord.clone());
                shortcuts::validate(&inputs::bindings(&keys, &self.input_targets))
                    .map_err(|_| Fault::Invalid)?;
                return Ok(Proposal {
                    text: if chord.is_empty() {
                        "Clear the global OLED protection shortcut?".into()
                    } else {
                        format!("Assign {chord} as the global shortcut for OLED protection?")
                    },
                    change: Change::Shortcut(chord.clone()),
                });
            }
            Screen { target, .. } | RemoveScreen { target } => {
                let (id, label) = self
                    .oled_choices()
                    .find(|(id, _)| token("screen", id).as_ref() == Ok(target))
                    .ok_or(Fault::Conflict)?;
                let pos = next.screens.iter().position(|s| s.id == id);
                let name = label
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("saved screen {}", pos.unwrap_or_default() + 1));
                if let Screen {
                    enabled,
                    seconds,
                    pointer,
                    focus,
                    input,
                    blackout,
                    brightness,
                    ..
                } = change
                {
                    let screen = crate::oled::Screen {
                        id: id.into(),
                        enabled: *enabled,
                        seconds: *seconds,
                        pointer: *pointer,
                        focus: *focus,
                        input: *input,
                        blackout: *blackout,
                        brightness: *brightness,
                    };
                    if *enabled
                        && !label.is_some_and(|l| {
                            l.ends_with("  SDR")
                                || (screen.software_only()
                                    && l.ends_with(crate::oled::ADVANCED_BLACKOUT))
                        })
                    {
                        return Err(Fault::Unavailable);
                    }
                    if let Some(i) = pos {
                        next.screens[i] = screen
                    } else {
                        next.screens.push(screen)
                    }
                    let mut sources = vec![];
                    if *pointer {
                        sources.push("pointer on screen")
                    }
                    if *focus {
                        sources.push("focused window overlaps")
                    }
                    if *input {
                        sources.push("input anywhere")
                    }
                    let effect = match brightness {
                        None => "software blackout".into(),
                        Some(0) => "blackout plus minimum monitor brightness over DDC/CI".into(),
                        Some(v) => format!("change monitor brightness to {v}% over DDC/CI"),
                    };
                    format!("{} {name} for OLED protection? After {seconds} s, {effect}. Keep active for {}.",if *enabled{"Select"}else{"Deselect"},sources.join(", "))
                } else {
                    next.remove_screen(pos.ok_or(Fault::Conflict)?);
                    format!("Remove {name} from OLED protection?")
                }
            }
            Policy { enabled, mode } => {
                next.enabled = *enabled;
                next.mode = *mode;
                format!(
                    "Set OLED default to {} and {}?",
                    if *enabled { "on" } else { "off" },
                    match mode {
                        crate::oled::Mode::Follow => "follow app rules",
                        crate::oled::Mode::ForceOff => "force off, ignoring apps",
                        crate::oled::Mode::ForceOn => "force on, ignoring apps",
                    }
                )
            }
            Rule {
                exe, foreground, ..
            }
            | App {
                exe, foreground, ..
            } => {
                if next.apps.len() >= crate::oled::MAX_APPS {
                    return Err(Fault::Conflict);
                }
                let name = app_name(exe).ok_or(Fault::Invalid)?;
                let action = rule_action(change);
                let playback = rule_playback(change);
                if let Some(rule) = next.apps.iter_mut().find(|r| r.exe == name) {
                    rule.foreground = *foreground;
                    rule.action = action;
                    if let Some(playback) = playback { rule.playback = playback; }
                } else {
                    next.apps.push(crate::oled::Rule {
                        exe: name.clone(),
                        foreground: *foreground,
                        action,
                        playback: playback.unwrap_or_default(),
                        overrides: Default::default(),
                    });
                }
                describe_app(&name, *foreground, action, playback)
            }
            UpdateRule { target, .. }
            | AppMode { target, .. }
            | Override { target, .. }
            | RemoveRule { target } => {
                let i = next
                    .apps
                    .iter()
                    .position(|r| token("rule", &r.exe).as_ref() == Ok(target))
                    .ok_or(Fault::Conflict)?;
                let rule = &mut next.apps[i];
                match change {
                    UpdateRule { foreground, .. } | AppMode { foreground, .. } => {
                        rule.foreground = *foreground;
                        rule.action = rule_action(change);
                        let playback = rule_playback(change);
                        if let Some(playback) = playback { rule.playback = playback; }
                        describe_app(&rule.exe, *foreground, rule.action, playback)
                    }
                    Override {
                        screen, settings, ..
                    } => {
                        let (id, label) = self
                            .oled_choices()
                            .find(|(id, _)| token("screen", id).as_ref() == Ok(screen))
                            .ok_or(Fault::Conflict)?;
                        let pos = next
                            .screens
                            .iter()
                            .position(|s| s.id == id)
                            .ok_or(Fault::Conflict)?;
                        let base = &next.screens[pos];
                        let name = label
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("saved screen {}", pos + 1));
                        if *settings == Overrides::default() {
                            rule.overrides.remove(id);
                            format!("Reset {} on {name} to the display defaults?", rule.exe)
                        } else {
                            let s = base.customized(*settings);
                            s.validate().map_err(|_| Fault::Invalid)?;
                            if (s.enabled || settings.method.is_some())
                                && !label.is_some_and(|l| {
                                    l.ends_with("  SDR")
                                        || (s.software_only()
                                            && l.ends_with(crate::oled::ADVANCED_BLACKOUT))
                                })
                            {
                                return Err(Fault::Unavailable);
                            }
                            rule.overrides.insert(id.into(), *settings);
                            format!("Replace {} overrides on {name}? {}. Other settings follow display defaults.",rule.exe,describe_overrides(settings))
                        }
                    }
                    _ => format!("Remove the OLED rule for {}?", next.apps.remove(i).exe),
                }
            }
        };
        next.turn_off_if_empty(self.oled.settings.enabled);
        next.validate().map_err(|_| Fault::Invalid)?;
        // A guessed executable must not disclose whether that rule already exists.
        if next == self.oled.settings && !matches!(change, Rule { .. } | App { .. }) {
            return Err(Fault::Conflict);
        }
        if next.armed() {
            text.push_str(" Protection may darken screens.");
            if next.may_dim() {
                text.push_str(" Includes monitor brightness control over DDC/CI.")
            }
        } else if self.oled.settings.armed() {
            text.push_str(" This turns protection off.")
        } else {
            text.push_str(" Protection stays off.")
        }
        Ok(Proposal {
            text,
            change: Change::Settings(next),
        })
    }

    pub(super) fn commit_oled(
        &mut self,
        change: &OledChange,
        approved: &str,
        ctx: &egui::Context,
    ) -> Result<(), Fault> {
        let proposal = self.oled_proposal(change)?;
        if proposal.text != approved {
            return Err(Fault::Conflict);
        }
        match proposal.change {
            Change::Settings(next) => {
                self.oled
                    .update(&self.paths, ctx, next)
                    .map_err(|_| Fault::Conflict)?;
                self.refresh_tray();
            }
            Change::Shortcut(chord) => {
                let before = self.shortcut_draft.clone();
                self.shortcut_draft.insert("oled".into(), chord.clone());
                self.save(ctx);
                if self
                    .saved_prefs
                    .shortcuts
                    .get("oled")
                    .map_or("", String::as_str)
                    != chord
                {
                    self.shortcut_draft = before;
                    return Err(Fault::Conflict);
                }
            }
        }
        Ok(())
    }
}
fn describe_rule(name: &str, foreground: bool, pause: bool) -> String {
    format!(
        "Set the OLED rule for {name}? {} when this app is {}.",
        if pause {
            "Pause protection"
        } else {
            "Allow protection only for matching apps"
        },
        if foreground {
            "in front"
        } else {
            "running, even in the background"
        }
    )
}

fn rule_action(change: &OledChange) -> Action {
    use OledChange::*;
    match change {
        App { action, .. } | AppMode { action, .. } => *action,
        Rule { pause, .. } | UpdateRule { pause, .. } => {
            if *pause {
                Action::Off
            } else {
                Action::Only
            }
        }
        _ => unreachable!(),
    }
}
fn rule_playback(change: &OledChange) -> Option<PlaybackPolicy> {
    use OledChange::*;
    match change {
        Rule { playback, .. } | UpdateRule { playback, .. } | App { playback, .. } | AppMode { playback, .. } => *playback,
        _ => None,
    }
}

fn describe_app(name: &str, foreground: bool, action: Action, playback: Option<PlaybackPolicy>) -> String {
    let mut description = match action {
        Action::Off | Action::Only => describe_rule(name, foreground, action == Action::Off),
        _ => format!(
            "{} when {name} is {}?",
            if action == Action::On {
                "Turn protection on"
            } else {
                "Use the protection default"
            },
            if foreground { "in front" } else { "running" }
        ),
    };
    if let Some(choice) = playback {
        description.push_str(&format!(
            " Software Blackout playback: {}. Playback may come from any supported app.", choice.label()));
    }
    description
}
fn describe_overrides(o: &Overrides) -> String {
    let mut parts = vec![];
    if let Some(e) = o.enabled {
        parts.push(if e { "Selected" } else { "Deselected" }.to_owned());
    }
    if let Some(t) = o.seconds {
        parts.push(format!("after {t} s"));
    }
    if let Some(a) = o.activity {
        let mut flags = vec![];
        if a.focus {
            flags.push("focused window")
        }
        if a.pointer {
            flags.push("pointer")
        }
        if a.input {
            flags.push("any input")
        }
        parts.push(format!("active for {}", flags.join(", ")));
    }
    if let Some(m) = o.method {
        parts.push(match m {
            crate::oled::Method::Blackout => "software blackout".into(),
            crate::oled::Method::Minimum => "blackout plus minimum monitor brightness".into(),
            crate::oled::Method::Dim(v) => format!("monitor brightness {v}%"),
        });
    }
    parts.join(", ")
}
