use super::{available, control::*, execute};
use serde_json::{json, Value};
use std::io::{self, BufRead, Read, Write};
const MAX: u64 = 65536;
const PROTOCOL: &str = "2025-06-18";

pub fn allowed(cmd: Command) -> bool {
    available(cmd)
        && matches!(cmd.kind(), Kind::Read | Kind::Local)
        && !matches!(cmd, Command::Validate | Command::Replay | Command::Verify)
}
fn name(cmd: Command) -> String {
    format!("pressense_{}", cmd.name().replace(' ', "_"))
}
fn tools() -> Vec<Value> {
    Command::ALL.iter().copied().filter(|cmd|allowed(*cmd)).map(|cmd|json!({
 "name":name(cmd),"description":cmd.description(),
 "annotations":{"readOnlyHint":true,"openWorldHint":false},
 "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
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
    fn dispatch(&mut self, input: Value) -> Option<Value> {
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
            "tools/list" => json!({"tools":tools()}),
            "tools/call" => {
                if params
                    .get("arguments")
                    .is_some_and(|args| !args.as_object().is_some_and(|a| a.is_empty()))
                    || params.as_object().is_some_and(|args| {
                        args.keys()
                            .any(|k| !matches!(k.as_str(), "name" | "arguments" | "_meta"))
                    })
                {
                    return invalid();
                }
                let Some(cmd) = Command::ALL
                    .iter()
                    .copied()
                    .find(|&c| allowed(c) && params["name"] == name(c))
                else {
                    return invalid();
                };
                let response = execute(Request::new(cmd));
                let failed = response.is_err();
                let body = envelope(cmd.name(), response);
                json!({"isError":failed,"structuredContent":body,"content":[{"type":"text","text":body.to_string()}]})
            }
            _ => return Some(error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}
pub fn serve(mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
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
            Ok(value) => state.dispatch(value),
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
    fn no_mutations_or_arbitrary_arguments() {
        let mut state = State::Ready;
        for &cmd in Command::ALL {
            let call = json!({"id":1,"jsonrpc":"2.0","method":"tools/call","params":{"name":name(cmd),"arguments":{"path":"x"}}});
            assert_eq!(state.dispatch(call).unwrap()["error"]["code"], -32602);
            if !matches!(cmd.kind(), Kind::Read | Kind::Local) {
                assert!(!allowed(cmd));
                assert_eq!(state.dispatch(json!({"id":1,"jsonrpc":"2.0","method":"tools/call","params":{"name":name(cmd)}})).unwrap()["error"]["code"],-32602);
            }
        }
    }
}
