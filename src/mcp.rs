//! The official MCP Rust SDK owns protocol negotiation and stdio framing.
use super::{GuestResult, Result, Workspace, browser, guest_exec};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::transport::{async_rw::AsyncRwTransport, stdio};
use rmcp::{ErrorData as McpError, ServerHandler, ServiceExt};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::Semaphore;

const MAX_REQUEST: usize = 64 * 1024;

#[derive(Clone)]
struct AgentComputer {
    workspace: Workspace,
    allow_exec: bool,
    allow_browser: bool,
    job_slot: Arc<Semaphore>,
}

impl AgentComputer {
    fn new(workspace: Workspace, allow_exec: bool, allow_browser: bool) -> Self {
        Self {
            workspace,
            allow_exec,
            allow_browser,
            job_slot: Arc::new(Semaphore::new(1)),
        }
    }
}

fn tools(allow_exec: bool, allow_browser: bool) -> Vec<Tool> {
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
    if allow_browser {
        list.push(json!({
            "name":"browser_status",
            "description":"Check the Chromium version inside the assigned workspace.",
            "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
            "annotations":{"readOnlyHint":true,"openWorldHint":false}
        }));
        list.push(json!({
            "name":"browser_render",
            "description":"Render one local workspace HTML file in offline headless Chromium and return its DOM. Run exits after rendering.",
            "inputSchema":{"type":"object","properties":{"profile":{"type":"string"},"file":{"type":"string"}},"required":["profile","file"],"additionalProperties":false},
            "annotations":{"readOnlyHint":false,"openWorldHint":false}
        }));
    }
    list.into_iter()
        .map(|tool| serde_json::from_value(tool).expect("static tool schema"))
        .collect()
}

fn tool_result(result: Result<Value>) -> CallToolResponse {
    let result = match result {
        Ok(data) => {
            let is_error = data
                .get("exit_code")
                .and_then(Value::as_u64)
                .is_some_and(|x| x != 0);
            let contents = vec![ContentBlock::text(data.to_string())];
            if is_error {
                CallToolResult::error(contents)
            } else {
                CallToolResult::success(contents)
            }
        }
        Err(err) => CallToolResult::error(vec![ContentBlock::text(err)]),
    };
    result.into()
}

fn dispatch(
    workspace: &Workspace,
    allow_exec: bool,
    allow_browser: bool,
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
            Ok(guest_json(guest_exec(workspace, &argv)?))
        }
        "browser_status" if allow_browser && args.as_object().is_some_and(|obj| obj.is_empty()) => {
            Ok(guest_json(browser::probe(workspace)?))
        }
        "browser_render" if allow_browser => {
            let object = args
                .as_object()
                .filter(|object| object.len() == 2)
                .ok_or("browser_render takes only profile and file strings")?;
            let profile = object
                .get("profile")
                .and_then(Value::as_str)
                .ok_or("a profile is required")?;
            let file = object
                .get("file")
                .and_then(Value::as_str)
                .ok_or("a filename is required")?;
            Ok(guest_json(browser::render(workspace, profile, file)?))
        }
        _ => Err("tool is not available for this connection".into()),
    }
}

fn guest_json(result: GuestResult) -> Value {
    json!({
        "exit_code":result.code,
        "stdout":String::from_utf8_lossy(&result.out),
        "stderr":String::from_utf8_lossy(&result.err),
        "truncated":result.truncated,
        "inspect_before_retry":matches!(result.code,124|125|137|143)
    })
}

impl ServerHandler for AgentComputer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new("agent-computer", env!("CARGO_PKG_VERSION")),
        )
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> std::result::Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(tools(
            self.allow_exec,
            self.allow_browser,
        )))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, McpError> {
        if request.request_state.is_some() || request.input_responses.is_some() {
            return Ok(tool_result(Err(
                "this tool does not accept continuation input".into(),
            )));
        }
        if context.ct.is_cancelled() {
            return Ok(tool_result(Err("request cancelled before dispatch".into())));
        }
        let permit = if (request.name == "guest_run" && self.allow_exec)
            || (matches!(request.name.as_ref(), "browser_render" | "browser_status")
                && self.allow_browser)
        {
            match self.job_slot.clone().try_acquire_owned() {
                Ok(permit) => Some(permit),
                Err(_) => {
                    return Ok(tool_result(Err(
                        "a workspace command is already running on this connection".into(),
                    )));
                }
            }
        } else {
            None
        };
        let workspace = self.workspace.clone();
        let allow_exec = self.allow_exec;
        let allow_browser = self.allow_browser;
        let name = request.name;
        let args = Value::Object(request.arguments.unwrap_or_default());
        let cancellation = context.ct.clone();
        let result = tokio::task::spawn_blocking(move || {
            // Keep admission closed until the worker exits, even if its response is cancelled.
            let _permit = permit;
            if cancellation.is_cancelled() {
                return Err("request cancelled before dispatch".into());
            }
            dispatch(&workspace, allow_exec, allow_browser, &name, &args)
        })
        .await
        .map_err(|_| McpError::internal_error("workspace tool worker failed", None))?;
        Ok(tool_result(result))
    }
}

pub(super) fn serve(workspace: &Workspace, allow_exec: bool, allow_browser: bool) -> Result<()> {
    workspace.both_owned()?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let server = AgentComputer::new(workspace.clone(), allow_exec, allow_browser);
    rt.block_on(async move {
        let (input, output) = stdio();
        let transport = AsyncRwTransport::<RoleServer, _, _>::new(input, output)
            .with_max_line_length(MAX_REQUEST);
        let service = server.serve(transport).await.map_err(|e| e.to_string())?;
        service.waiting().await.map_err(|e| e.to_string())?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::{ClientLifecycleMode, ClientServiceExt, model::ProtocolVersion};
    use serde_json::Map;

    #[test]
    fn only_operator_opt_in_exposes_execution() {
        assert_eq!(tools(false, false).len(), 1);
        assert_eq!(tools(true, false)[1].name, "guest_run");
        assert_eq!(tools(false, true)[1].name, "browser_status");
        assert_eq!(tools(false, true)[2].name, "browser_render");
        let ws = Workspace::new("alpha", super::super::Runtime::Podman).unwrap();
        assert!(dispatch(&ws, false, false, "guest_run", &json!({"argv":["ls"]})).is_err());
        assert!(
            dispatch(
                &ws,
                true,
                false,
                "guest_run",
                &json!({"argv":["ls"],"workspace":"beta"})
            )
            .is_err()
        );
        assert!(
            dispatch(
                &ws,
                false,
                false,
                "computer_status",
                &json!({"workspace":"beta"})
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn official_rust_client_discovers_current_protocol_and_cannot_select_another_workspace() {
        let (server_pipe, client_pipe) = tokio::io::duplex(32768);
        let ws = Workspace::new("alpha", super::super::Runtime::Podman).unwrap();
        let server = tokio::spawn(async move {
            AgentComputer::new(ws, true, false)
                .serve(server_pipe)
                .await
                .unwrap()
                .waiting()
                .await
                .unwrap();
        });
        let client = ()
            .serve_with_lifecycle(
                client_pipe,
                ClientLifecycleMode::Discover {
                    preferred_versions: vec![ProtocolVersion::V_2026_07_28],
                },
            )
            .await
            .unwrap();
        let tool_list = client.list_all_tools().await.unwrap();
        assert_eq!(
            tool_list
                .iter()
                .map(|t| t.name.as_ref())
                .collect::<Vec<_>>(),
            ["computer_status", "guest_run"]
        );
        let mut args = Map::new();
        args.insert("workspace".to_owned(), json!("beta"));
        let rejected = client
            .call_tool(CallToolRequestParams::new("computer_status").with_arguments(args))
            .await
            .unwrap();
        assert_eq!(rejected.is_error, Some(true));
        client.cancel().await.unwrap();
        server.await.unwrap();
    }
}
