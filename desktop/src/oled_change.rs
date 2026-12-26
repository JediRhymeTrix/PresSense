use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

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
            Screen { target, .. }
            | RemoveScreen { target }
            | UpdateRule { target, .. }
            | RemoveRule { target } => {
                target.len() == 32 && target.bytes().all(|b| b.is_ascii_hexdigit())
            }
            Rule { exe, .. } => {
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
