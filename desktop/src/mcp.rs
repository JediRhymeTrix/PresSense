use super::{available, control::*, execute};
use serde_json::{json, Value};
use std::io::{self, BufRead, Read, Write};
const MAX: u64 = 65536;
const PROTOCOL: &str = "2025-06-18";

pub fn allowed(cmd: Command) -> bool {
    available(cmd) && cmd.mcp_policy() == McpPolicy::ReadOnly
}
pub fn requestable(cmd: Command) -> bool {
    available(cmd) && cmd.mcp_policy() == McpPolicy::OwnerReview
}
fn exposed(cmd: Command, review: bool) -> bool {
    allowed(cmd) || (review && requestable(cmd))
}

fn field(cmd: Command) -> Option<(&'static str, Value)> {
    use Command::*;
    match cmd {
        AlertPlan | AlertApply => Some((
            "lead_seconds",
            json!({"type":"integer","minimum":1,"maximum":3600}),
        )),
        OledEdit => Some(("change",OledChange::schema())),
        HdrEdit => Some(("change",HdrChange::schema())),
        InputPlan => Some(("slot", json!({"type":"integer","minimum":1,"maximum":6}))),
        Decision => Some((
            "request",
            json!({"type":"string","pattern":"^[0-9A-Fa-f]{32}$"}),
        )),
        _ => None,
    }
}
fn args_schema(cmd: Command) -> Value {
    let mut input = json!({"type":"object","properties":{},"additionalProperties":false});
    if matches!(cmd, Command::ConfigPlan | Command::ConfigDiff | Command::ConfigApply) {
        return json!({"type":"object","minProperties":1,"maxProperties":1,
            "additionalProperties":false,"properties":{
                "absence_ms":{"type":"integer","minimum":1000,"maximum":3600000},
                "pause_media_on_idle":{"type":"boolean"},
                "media_pause_toggle":{"type":"boolean","description":"Toggle one player instead. This can start paused media."},
                "media_resume_on_return":{"type":"boolean","description":"Windows only. Resume an unchanged session after verified explicit Pause and confirmed Return."}
            }});
    }
    if cmd == Command::DeveloperMcp {
        input["properties"]["cursor"] = json!({"type":"string","pattern":"^[0-9a-f]{32}$","description":"Omit to open at the current point or use the latest cursor token."});
    }
    if let Some((key, schema)) = field(cmd) {
        input["properties"][key] = schema;
        input["required"] = json!([key]);
    }
    input
}
fn request(cmd: Command, args: Option<&Value>) -> Option<Request> {
    let mut req = Request::new(cmd);
    let empty = json!({});
    let values = args.unwrap_or(&empty).as_object()?;
    if matches!(cmd, Command::ConfigPlan | Command::ConfigDiff | Command::ConfigApply) {
        if values.len() != 1 { return None; }
        let (key, value) = values.iter().next()?;
        req.edit = Some(match key.as_str() {
            "absence_ms" => Edit::AbsenceMs(value.as_u64()?.try_into().ok()?),
            "pause_media_on_idle" => Edit::PauseMediaOnIdle(value.as_bool()?),
            "media_pause_toggle" => Edit::MediaPauseToggle(value.as_bool()?),
            "media_resume_on_return" => Edit::MediaResumeOnReturn(value.as_bool()?),
            _ => return None,
        });
    } else if cmd == Command::DeveloperMcp {
        if !values.is_empty() {
            if values.len() != 1 { return None; }
            req.edit = Some(Edit::DeveloperCursor(values.get("cursor")?.as_str()?.to_owned()));
        }
    } else if let Some((key, _)) = field(cmd) {
        if values.len() != 1 {
            return None;
        }
        let value = values.get(key)?;
        req.edit = Some(match key {
            "lead_seconds" => Edit::LeadSeconds(value.as_u64()?.try_into().ok()?),
            "change" if cmd == Command::HdrEdit => Edit::Hdr(serde_json::from_value(value.clone()).ok()?),
            "change" => Edit::Oled(serde_json::from_value(value.clone()).ok()?),
            "slot" => Edit::Slot(value.as_u64()?.try_into().ok()?),
            "request" => Edit::ReviewId(value.as_str()?.to_owned()),
            _ => return None,
        });
    } else if !values.is_empty() {
        return None;
    }
    req.validate().ok()?;
    Some(req)
}
fn name(cmd: Command) -> String {
    if cmd == Command::DeveloperMcp { return "pressense_developer_events".into(); }
    format!("pressense_{}", cmd.name().replace(' ', "_"))
}
fn tools(review: bool) -> Vec<Value> {
    Command::ALL.iter().copied().filter(|cmd|exposed(*cmd,review)).map(|cmd|json!({
 "name":name(cmd),"description":cmd.description(),
 "annotations":{"readOnlyHint":allowed(cmd),"openWorldHint":false},
 "inputSchema":args_schema(cmd),
 "outputSchema":{"type":"object","required":["schema_version","command","warnings"],"properties":{
 "schema_version":{"const":1},"command":{"const":cmd.name()},"warnings":{"type":"array","items":{"type":"string"}},
 "result":{"type":"object"},"error":{"type":"object","required":["message","code","retryable"]}
 },"oneOf":[{"required":["result"]},{"required":["error"]}],"additionalProperties":false}
 })).collect()
}
fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
#[derive(Default, PartialEq)]
enum State {
    #[default]
    New,
    Initialized,
    Ready,
}
impl State {
    fn dispatch(&mut self, input: Value, review: bool) -> Option<Value> {
        let id = &input["id"];
        let method = input["method"].as_str().unwrap_or("");
        if input["jsonrpc"] != "2.0"
            || method.is_empty()
            || (input.get("id").is_some() && !(id.is_string() || id.is_i64() || id.is_u64()))
        {
            return Some(error(&Value::Null, -32600, "Invalid request"));
        }
        if input.get("id").is_none() {
            if method == "notifications/initialized" && *self == Self::Initialized {
                *self = Self::Ready
            }
            return None;
        }
        let params = &input["params"];
        let invalid = || Some(error(id, -32602, "Invalid parameters"));
        if input.get("params").is_some() && !params.is_object() {
            return invalid();
        }
        let result = match method {
            "initialize" if *self == Self::New => {
                if !params["protocolVersion"].is_string()
                    || !params["capabilities"].is_object()
                    || !params["clientInfo"]["name"].is_string()
                    || !params["clientInfo"]["version"].is_string()
                {
                    return invalid();
                }
                *self = Self::Initialized;
                json!({"protocolVersion":PROTOCOL,"capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"pressense","version":VERSION}})
            }
            "ping" => json!({}),
            _ if *self != Self::Ready => return Some(error(id, -32002, "Initialize first")),
            "tools/list" => json!({"tools":tools(review)}),
            "tools/call" => {
                if params.as_object().is_some_and(|args| {
                    args.keys()
                        .any(|k| !matches!(k.as_str(), "name" | "arguments" | "_meta"))
                }) {
                    return invalid();
                }
                let Some(cmd) = Command::ALL
                    .iter()
                    .copied()
                    .find(|&c| exposed(c, review) && params["name"] == name(c))
                else {
                    return invalid();
                };
                let Some(req) = request(cmd, params.get("arguments")) else {
                    return invalid();
                };
                let response = execute(req);
                let failed = response.is_err();
                let body = envelope(cmd.name(), response);
                json!({"isError":failed,"structuredContent":body,"content":[{"type":"text","text":body.to_string()}]})
            }
            _ => return Some(error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}
pub fn serve(mut input: impl BufRead, mut output: impl Write, review: bool) -> io::Result<()> {
    let mut state = State::default();
    loop {
        let mut buf = Vec::new();
        if input.by_ref().take(MAX + 1).read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        if buf.len() > MAX as usize {
            writeln!(
                output,
                "{}",
                error(&Value::Null, -32600, "Request too large")
            )?;
            output.flush()?;
            break;
        }
        let response = match serde_json::from_slice(&buf) {
            Ok(value) => state.dispatch(value, review),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(reply) = response {
            writeln!(output, "{reply}")?;
            output.flush()?
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_inventory_preserves_existing_read_and_review_sets() {
        for &cmd in Command::ALL {
            let original_read = available(cmd)
                && matches!(cmd.kind(), Kind::Read | Kind::Local | Kind::PlanOnly)
                && !matches!(cmd, Command::Validate | Command::Replay | Command::Verify
                    | Command::DeveloperEvents | Command::DeveloperStream);
            let original_review = available(cmd)
                && matches!(cmd, Command::ConfigApply | Command::AlertApply | Command::OledOn
                    | Command::OledOff | Command::OledSetup | Command::OledEdit | Command::Displays | Command::HdrEdit | Command::HdrSetup);
            assert_eq!(allowed(cmd), original_read, "legacy MCP read visibility: {}", cmd.name());
            assert_eq!(requestable(cmd), original_review, "legacy MCP review visibility: {}", cmd.name());
            assert!(!(allowed(cmd) && requestable(cmd)));
        }
    }

    #[test]
    fn no_mutations_or_arbitrary_arguments() {
        let mut state = State::Ready;
        for &cmd in Command::ALL {
            let call = json!({"id":1,"jsonrpc":"2.0","method":"tools/call","params":{"name":name(cmd),"arguments":{"path":"x"}}});
            assert_eq!(
                state.dispatch(call, false).unwrap()["error"]["code"],
                -32602
            );
            if !matches!(cmd.kind(), Kind::Read | Kind::Local | Kind::PlanOnly) {
                assert!(!allowed(cmd));
                assert_eq!(state.dispatch(json!({"id":1,"jsonrpc":"2.0","method":"tools/call","params":{"name":name(cmd)}}),false).unwrap()["error"]["code"],-32602);
            }
        }
    }

    #[test]
    fn oled_edits_use_the_cli_shape_and_deny_extra_fields() {
        let rule=json!({"op":"rule","exe":"player.exe","foreground":true,"pause":true});
        let request_args=json!({"change":rule});
        let edit=request(Command::OledEdit,Some(&request_args)).unwrap();
        assert!(matches!(edit.edit,Some(Edit::Oled(OledChange::Rule{..}))));
        assert!(!allowed(Command::OledEdit) && !allowed(Command::Displays));
        for args in [
            json!({"change":rule,"approve":true}),
            json!({"change":{"op":"rule","exe":"app.exe","foreground":true,"pause":true,"run":true}}),
            json!({"change":{"op":"rule","exe":"../private.exe","foreground":true,"pause":true}}),
            json!({"change":{"op":"shortcut","chord":"Alt+K\nAllow once"}}),
            json!({"change":{"op":"remove_screen","target":"1"}}),
        ]{assert!(request(Command::OledEdit,Some(&args)).is_none());}
    }

    #[test]
    fn media_config_takes_one_boolean_and_never_auto_approves() {
        for key in ["pause_media_on_idle", "media_pause_toggle", "media_resume_on_return"] {
            for cmd in [Command::ConfigPlan, Command::ConfigDiff, Command::ConfigApply] {
                assert!(request(cmd, Some(&json!({(key):true}))).is_some());
                assert!(request(cmd, Some(&json!({(key):false}))).is_some());
                assert!(request(cmd, Some(&json!({(key):"true"}))).is_none());
                assert!(request(cmd, Some(&json!({(key):true,"absence_ms":6000}))).is_none());
                assert!(request(cmd, Some(&json!({(key):true,"approve":true}))).is_none());
                assert_eq!(args_schema(cmd)["properties"][key]["type"],"boolean");
            }
        }
        assert!(!allowed(Command::ConfigApply));
    }

    #[test]
    fn review_policy_uses_an_explicit_allowlist() {
        for &cmd in Command::ALL {
            if exposed(cmd, true) && !exposed(cmd, false) {
                assert!(matches!(cmd, Command::ConfigApply | Command::AlertApply | Command::OledOn | Command::OledOff | Command::OledSetup | Command::OledEdit | Command::Displays | Command::HdrEdit | Command::HdrSetup));
            }
        }
        for args in [
            json!({}),
            json!({"absence_ms":1}),
            json!({"absence_ms":1000,"approve":true}),
            json!({"absence_ms":"1000"}),
        ] {
            assert!(request(Command::ConfigApply, Some(&args)).is_none());
        }
        assert!(request(Command::ConfigApply, Some(&json!({"absence_ms":1000}))).is_some());
    }
}

#[test]
fn developer_mcp_tool_has_only_an_optional_opaque_cursor() {
    let open = request(Command::DeveloperMcp, None).unwrap();
    assert!(open.edit.is_none());
    let valid = json!({"cursor":"0123456789abcdef0123456789abcdef"});
    assert!(matches!(request(Command::DeveloperMcp, Some(&valid)).unwrap().edit, Some(Edit::DeveloperCursor(_))));
    assert!(request(Command::DeveloperMcp, Some(&json!({"cursor":1}))).is_none());
    assert!(request(Command::DeveloperMcp, Some(&json!({"cursor":"0123456789abcdef0123456789abcdef","url":"x"}))).is_none());
    assert_eq!(name(Command::DeveloperMcp), "pressense_developer_events");
    assert!(!allowed(Command::DeveloperEvents) && !allowed(Command::DeveloperStream));
    assert!(!requestable(Command::DeveloperMcp));
    let supported = cfg!(all(windows, feature = "developer-webhooks-transport"));
    assert_eq!(allowed(Command::DeveloperMcp), supported);
    for review in [false, true] {
        let listed = tools(review);
        let developer = listed.iter().filter(|tool| tool["name"] == "pressense_developer_events")
            .collect::<Vec<_>>();
        assert_eq!(developer.len(), usize::from(supported));
        assert!(!listed.iter().any(|tool| tool["name"] == "pressense_developer_stream"));
        if let Some(tool) = developer.first() {
            assert_eq!(tool["outputSchema"]["properties"]["command"]["const"], Command::DeveloperMcp.name());
            assert_eq!(tool["annotations"]["readOnlyHint"], true);
        }
    }
}

#[test]
fn hdr_mcp_keeps_mutations_behind_owner_review() {
    assert_eq!(allowed(Command::HdrStatus), cfg!(windows));
    assert_eq!(allowed(Command::HdrOptions), cfg!(windows));
    assert!(!allowed(Command::HdrEdit) && !allowed(Command::HdrSetup));
    assert_eq!(requestable(Command::HdrEdit), cfg!(windows));
    assert_eq!(requestable(Command::HdrSetup), cfg!(windows));
    let id = "44444444444444444444444444444444";
    assert!(request(Command::HdrEdit, Some(&json!({"change":{"op":"set_managed","revision":id,"id":id,"enabled":true}}))).is_some());
    assert!(request(Command::HdrEdit, Some(&json!({"change":{"op":"check_display","id":id,"path":"C:/bad.exe"}}))).is_none());
}
