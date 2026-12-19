//! An operator-bound local stdio adapter, not a network service.
use super::{Result, Workspace, guest_exec};
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read, Write};

const MAX_REQUEST: u64 = 64 * 1024;
const PREFERRED_PROTOCOL: &str = "2025-11-25";

fn failure(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn success(id: &Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn tools(allow_exec: bool) -> Value {
    let mut list = vec![json!({
        "name":"computer_status",
        "description":"Check whether the operator-assigned workspace is running.",
        "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
        "annotations":{"readOnlyHint":true,"openWorldHint":false}
    })];
    if allow_exec {
        list.push(json!({
            "name":"guest_run",
            "description":"Run one bounded command in the assigned offline workspace. Inspect existing files before retrying an interrupted command.",
            "inputSchema":{
                "type":"object",
                "properties":{"argv":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":64}},
                "required":["argv"],"additionalProperties":false
            },
            "annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":false}
        }));
    }
    json!({"tools":list})
}

fn tool_result(result: Result<Value>) -> Value {
    match result {
        Ok(data) => {
            let is_error = data
                .get("exit_code")
                .and_then(Value::as_u64)
                .is_some_and(|x| x != 0);
            json!({"content":[{"type":"text","text":data.to_string()}],"isError":is_error})
        }
        Err(err) => json!({"content":[{"type":"text","text":err}],"isError":true}),
    }
}

fn dispatch(
    workspace: &Workspace<'_>,
    allow_exec: bool,
    name: &str,
    args: &Value,
) -> Result<Value> {
    match name {
        "computer_status" if args.as_object().is_some_and(|obj| obj.is_empty()) => {
            Ok(json!({"workspace":workspace.id, "running":workspace.running()?}))
        }
        "computer_status" => Err("computer_status takes no arguments".into()),
        "guest_run" if allow_exec => {
            let args = args
                .as_object()
                .filter(|obj| obj.len() == 1)
                .and_then(|obj| obj.get("argv"))
                .and_then(Value::as_array)
                .ok_or("guest_run takes only an argv string array")?;
            let argv = args
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .ok_or("guest_run arguments must be strings")?;
            let result = guest_exec(workspace, &argv)?;
            Ok(json!({
                "exit_code":result.code,
                "stdout":String::from_utf8_lossy(&result.out),
                "stderr":String::from_utf8_lossy(&result.err),
                "truncated":result.truncated,
                "inspect_before_retry":matches!(result.code,124|125|137|143)
            }))
        }
        _ => Err("tool is not available for this connection".into()),
    }
}

#[derive(PartialEq)]
enum State {
    New,
    Negotiated,
    Ready,
}

fn handle(
    message: Value,
    state: &mut State,
    workspace: &Workspace<'_>,
    allow_exec: bool,
) -> Option<Value> {
    let null = Value::Null;
    let id = message.get("id").unwrap_or(&null);
    if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || !id.is_null() && !id.is_string() && !id.is_i64() && !id.is_u64()
        || message.get("method").and_then(Value::as_str).is_none()
    {
        return Some(failure(&null, -32600, "invalid request"));
    }
    let method = message["method"].as_str().expect("validated method");
    let params = &message["params"];
    if message.get("id").is_none() {
        if method == "notifications/initialized" && *state == State::Negotiated {
            *state = State::Ready;
        }
        return None;
    }
    if id.is_null() {
        return Some(failure(
            id,
            -32600,
            "request IDs must be strings or integers",
        ));
    }
    if method == "initialize" {
        let Some(version) = params["protocolVersion"].as_str() else {
            return Some(failure(id, -32602, "a protocolVersion is required"));
        };
        if *state != State::New {
            return Some(failure(id, -32600, "connection already initialized"));
        }
        let supported = match version {
            "2024-11-05" | "2025-03-26" | "2025-06-18" | PREFERRED_PROTOCOL => version,
            _ => PREFERRED_PROTOCOL,
        };
        *state = State::Negotiated;
        return Some(success(
            id,
            json!({
                "protocolVersion": supported, "capabilities": {"tools":{}},
                "serverInfo":{"name":"agent-computer","version":env!("CARGO_PKG_VERSION")}
            }),
        ));
    }
    if method == "ping" {
        return Some(success(id, json!({})));
    }
    if *state != State::Ready {
        return Some(failure(
            id,
            -32002,
            "initialize the connection before using tools",
        ));
    }
    Some(match method {
        "tools/list" => success(id, tools(allow_exec)),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return Some(failure(id, -32602, "a tool name is required"));
            };
            let empty = json!({});
            let args = params.get("arguments").unwrap_or(&empty);
            success(id, tool_result(dispatch(workspace, allow_exec, name, args)))
        }
        _ => failure(id, -32601, "method not found"),
    })
}

pub(super) fn serve(workspace: &Workspace<'_>, allow_exec: bool) -> Result<()> {
    workspace.both_owned()?;
    let mut input = BufReader::new(io::stdin().lock());
    let mut output = io::stdout().lock();
    let mut state = State::New;
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = input
            .by_ref()
            .take(MAX_REQUEST + 1)
            .read_until(b'\n', &mut line)
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        if (n as u64) > MAX_REQUEST {
            return Err("oversized MCP request; connection closed".into());
        }
        let response = match serde_json::from_slice::<Value>(&line) {
            Ok(message) => handle(message, &mut state, workspace, allow_exec),
            Err(_) => Some(failure(&Value::Null, -32700, "parse error")),
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut output, &response).map_err(|e| e.to_string())?;
            output
                .write_all(b"\n")
                .and_then(|()| output.flush())
                .map_err(|e| e.to_string())?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_operator_opt_in_exposes_execution() {
        assert_eq!(tools(false)["tools"].as_array().unwrap().len(), 1);
        assert_eq!(tools(true)["tools"][1]["name"], "guest_run");
        let ws = Workspace::new("alpha", super::super::Runtime::Podman).unwrap();
        assert!(dispatch(&ws, false, "guest_run", &json!({"argv":["ls"]})).is_err());
        assert!(
            dispatch(
                &ws,
                true,
                "guest_run",
                &json!({"argv":["ls"],"workspace":"beta"})
            )
            .is_err()
        );
        assert!(dispatch(&ws, false, "computer_status", &json!({"workspace":"beta"})).is_err());
    }

    #[test]
    fn notifications_never_run_tools_and_initialization_is_required() {
        let ws = Workspace::new("alpha", super::super::Runtime::Podman).unwrap();
        let mut state = State::New;
        assert!(
            handle(
                json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
                &mut state,
                &ws,
                false
            )
            .unwrap()["error"]
                .is_object()
        );
        let initialized = handle(json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}), &mut state, &ws,false).unwrap();
        assert_eq!(initialized["result"]["protocolVersion"], "2025-11-25");
        assert!(
            handle(
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                &mut state,
                &ws,
                false
            )
            .is_none()
        );
        assert!(
            handle(
                json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":"computer_status"}}),
                &mut state,
                &ws,
                false
            )
            .is_none()
        );
        let list = handle(
            json!({"jsonrpc":"2.0","id":"list","method":"tools/list"}),
            &mut state,
            &ws,
            false,
        )
        .unwrap();
        assert_eq!(list["result"]["tools"][0]["name"], "computer_status");
    }
}
