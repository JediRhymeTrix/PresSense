use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Follow,
    ForceOn,
    ForceOff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Inherit,
    On,
    Off,
    Only,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sources {
    pub pointer: bool,
    pub focus: bool,
    pub input: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Blackout,
    Minimum,
    Dim(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Overrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<Sources>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<Method>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum OledChange {
    Screen {
        target: String,
        enabled: bool,
        seconds: u32,
        pointer: bool,
        focus: bool,
        input: bool,
        blackout: bool,
        brightness: Option<u8>,
    },
    RemoveScreen {
        target: String,
    },
    Rule {
        exe: String,
        foreground: bool,
        pause: bool,
    },
    UpdateRule {
        target: String,
        foreground: bool,
        pause: bool,
    },
    Policy {
        enabled: bool,
        mode: Mode,
    },
    App {
        exe: String,
        foreground: bool,
        action: Action,
    },
    AppMode {
        target: String,
        foreground: bool,
        action: Action,
    },
    Override {
        target: String,
        screen: String,
        settings: Overrides,
    },
    RemoveRule {
        target: String,
    },
    Shortcut {
        chord: String,
    },
}
impl OledChange {
    pub fn valid_shape(&self) -> bool {
        use OledChange::*;
        match self {
            Policy { .. } => true,
            Override { target, screen, .. } => [target, screen]
                .iter()
                .all(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())),
            AppMode { target, .. }
            | Screen { target, .. }
            | RemoveScreen { target }
            | UpdateRule { target, .. }
            | RemoveRule { target } => {
                target.len() == 32 && target.bytes().all(|b| b.is_ascii_hexdigit())
            }
            App { exe, .. } | Rule { exe, .. } => {
                exe.len() <= 255
                    && exe.len() > 4
                    && exe.trim() == exe
                    && exe.to_ascii_lowercase().ends_with(".exe")
                    && exe
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b" ._()-+".contains(&b))
            }
            Shortcut { chord } => {
                chord.len() <= 64
                    && chord.trim() == chord
                    && chord.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
            }
        }
    }

    pub fn schema() -> Value {
        let target = json!({"type":"string","pattern":"^[0-9a-fA-F]{32}$"});
        let flag = json!({"type":"boolean"});
        let rule = json!({"foreground":flag,"pause":flag});
        let action = json!({"type":"string","enum":["inherit","on","off","only"]});
        let exe = json!({"type":"string","minLength":5,"maxLength":255,"pattern":r"^[A-Za-z0-9 ._()+-]+\.[Ee][Xx][Ee]$"});
        let settings = json!({"type":"object","additionalProperties":false,"properties":{
            "enabled":flag,"seconds":{"type":"integer","minimum":1,"maximum":86400},
            "activity":{"type":"object","additionalProperties":false,"required":["pointer","focus","input"],"properties":{"pointer":flag,"focus":flag,"input":flag}},
            "method":{"oneOf":[{"enum":["blackout","minimum"]},{"type":"object","required":["dim"],"additionalProperties":false,"properties":{"dim":{"type":"integer","minimum":1,"maximum":99}}}]}
        }});
        let mut variants = vec![];
        for (op, mut fields) in [
            (
                "screen",
                json!({"target":target,"enabled":flag,"seconds":{"type":"integer","minimum":1,"maximum":86400},
                "pointer":flag,"focus":flag,"input":flag,"blackout":flag,
                "brightness":{"type":["integer","null"],"minimum":0,"maximum":99,"description":"Omit for plain blackout. Use 0 for blackout plus minimum brightness or 1–99 for dim."}}),
            ),
            ("remove_screen", json!({"target":target})),
            (
                "rule",
                json!({"exe":{"type":"string","minLength":5,"maxLength":255,"pattern":r"^[A-Za-z0-9 ._()+-]+\.[Ee][Xx][Ee]$"}}),
            ),
            ("update_rule", json!({"target":target})),
            (
                "policy",
                json!({"enabled":flag,"mode":{"type":"string","enum":["follow","force_on","force_off"]}}),
            ),
            ("app", json!({"exe":exe,"action":action,"foreground":flag})),
            (
                "app_mode",
                json!({"target":target,"action":action,"foreground":flag}),
            ),
            (
                "override",
                json!({"target":target,"screen":target,"settings":settings}),
            ),
            ("remove_rule", json!({"target":target})),
            (
                "shortcut",
                json!({"chord":{"type":"string","maxLength":64,"description":"Global toggle shortcut, or an empty string to clear."}}),
            ),
        ] {
            let props = fields.as_object_mut().unwrap();
            if matches!(op, "rule" | "update_rule") {
                props.extend(rule.as_object().unwrap().clone());
            }
            props.insert("op".into(), json!({"const":op,"type":"string"}));
            let required = props
                .keys()
                .filter(|k| *k != "brightness")
                .collect::<Vec<_>>();
            variants.push(json!({"type":"object","properties":props,"required":required,"additionalProperties":false}));
        }
        json!({"type":"object","oneOf":variants})
    }
}
