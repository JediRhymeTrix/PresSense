//! Typed public requests for the local HDR policy owner.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format { Hdr10, DolbyVision }

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Override { FollowAutomation, Hdr10, DolbyVision }

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction { Up, Down }

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum HdrChange {
    CheckDisplay { id: String },
    SetManaged { revision: String, id: String, enabled: bool },
    SetOverride { revision: String, id: String, mode: Override },
    ToggleOverride { revision: String, id: String },
    SetQuickDisplay { revision: String, #[serde(deserialize_with = "explicit_option")] id: Option<String> },
    SetPlaybackDisplay { revision: String, id: String, enabled: bool },
    SetPlaybackPlayer { revision: String, app_id: String, enabled: bool },
    AddRule { revision: String, app_id: String, display_id: String, mode: Format, enabled: bool },
    UpdateRule { revision: String, rule_id: String, app_id: String, display_id: String, mode: Format, enabled: bool },
    MoveRule { revision: String, rule_id: String, direction: Direction },
    RemoveRule { revision: String, rule_id: String },
}

fn explicit_option<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    Option::<String>::deserialize(value)
}

pub fn token(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl HdrChange {
    pub fn valid_shape(&self) -> bool {
        match self {
            Self::CheckDisplay { id } => token(id),
            Self::SetManaged { revision, id, .. } | Self::SetOverride { revision, id, .. } | Self::ToggleOverride { revision, id }
                | Self::SetPlaybackDisplay { revision, id, .. } =>
                token(revision) && token(id),
            Self::SetQuickDisplay { revision, id } => token(revision) && id.as_deref().is_none_or(token),
            Self::SetPlaybackPlayer { revision, app_id, .. } => token(revision) && token(app_id),
            Self::AddRule { revision, app_id, display_id, .. } =>
                token(revision) && token(app_id) && token(display_id),
            Self::UpdateRule { revision, rule_id, app_id, display_id, .. } =>
                token(revision) && token(rule_id) && token(app_id) && token(display_id),
            Self::MoveRule { revision, rule_id, .. } | Self::RemoveRule { revision, rule_id } =>
                token(revision) && token(rule_id),
        }
    }

    pub fn schema() -> Value {
        let id = json!({"type":"string","pattern":"^[0-9a-f]{32}$"});
        let enabled = json!({"type":"boolean"});
        let format = json!({"type":"string","enum":["hdr10","dolby_vision"]});
        let variant = |op: &str, required: &[&str], extra: Value| {
            let mut fields = extra.as_object().expect("closed schema").clone();
            fields.insert("op".into(), json!({"const":op}));
            let mut names = vec!["op"];
            names.extend_from_slice(required);
            json!({"type":"object","additionalProperties":false,"required":names,"properties":fields})
        };
        json!({"oneOf":[
            variant("check_display", &["id"], json!({"id":id})),
            variant("set_managed", &["revision","id","enabled"], json!({"revision":id,"id":id,"enabled":enabled})),
            variant("set_override", &["revision","id","mode"], json!({"revision":id,"id":id,"mode":{"enum":["follow_automation","hdr10","dolby_vision"]}})),
            variant("toggle_override", &["revision","id"], json!({"revision":id,"id":id})),
            variant("set_quick_display", &["revision","id"], json!({"revision":id,"id":{"anyOf":[id,{"type":"null"}]}})),
            variant("set_playback_display", &["revision","id","enabled"], json!({"revision":id,"id":id,"enabled":enabled})),
            variant("set_playback_player", &["revision","app_id","enabled"], json!({"revision":id,"app_id":id,"enabled":enabled})),
            variant("add_rule", &["revision","app_id","display_id","mode","enabled"], json!({"revision":id,"app_id":id,"display_id":id,"mode":format,"enabled":enabled})),
            variant("update_rule", &["revision","rule_id","app_id","display_id","mode","enabled"], json!({"revision":id,"rule_id":id,"app_id":id,"display_id":id,"mode":format,"enabled":enabled})),
            variant("move_rule", &["revision","rule_id","direction"], json!({"revision":id,"rule_id":id,"direction":{"enum":["up","down"]}})),
            variant("remove_rule", &["revision","rule_id"], json!({"revision":id,"rule_id":id})),
        ]})
    }
}
