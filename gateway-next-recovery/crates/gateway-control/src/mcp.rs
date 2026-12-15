//! An MCP server so a local agent can use the installed tools packages.
//!
//! Transport is MCP **Streamable HTTP** (JSON-RPC 2.0 over `POST /mcp`), the
//! stateless variant: no session id is issued, every request carries everything
//! it needs, and the server has no server-initiated messages, so a `GET` stream
//! is not offered. The console's REST endpoint (`/api/v1/mcp/tools`) answers the
//! same tool list from the same host call.
//!
//! What this server does *not* do is the whole point of the boundary: it never
//! calls a tool on the model's behalf. `tools/call` runs the **caller's** request
//! through the isolated package host and returns the result; whether a model's
//! tool call is executed is the client agent's decision, as with any other MCP
//! server (REQUIREMENTS §4.12).
use crate::GatewayContext;
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

/// Protocol revisions this build answers. A client's requested revision is
/// echoed when it is one of these; otherwise the latest is offered and the client
/// decides whether it can proceed.
const SUPPORTED_VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];
const LATEST_VERSION: &str = "2025-06-18";

/// POST only, which axum enforces for the other methods (`GET /mcp` is a 405
/// with `Allow: POST`).
///
/// The protocol's `GET` exists for server-initiated messages; this server never
/// sends one, so opening an empty stream would promise notifications that never
/// arrive. It keeps no sessions either, so there is nothing for `DELETE` to end.
pub async fn endpoint(
    State(state): State<GatewayContext>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // A revision this build does not speak is refused instead of being parsed
    // with assumptions that belong to another revision. The header is optional on
    // the first request and required afterwards by the protocol; a stateless
    // server has no "afterwards", so it is validated when present.
    if let Some(version) = headers
        .get("mcp-protocol-version")
        .and_then(|value| value.to_str().ok())
    {
        if !SUPPORTED_VERSIONS.contains(&version) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32600, "message": "unsupported MCP protocol version" },
                })),
            )
                .into_response();
        }
    }
    let parsed: Result<Value, _> = serde_json::from_slice(&body);
    let request = match parsed {
        Ok(Value::Array(_)) => {
            return rpc_error(Value::Null, -32600, "batch requests are not supported");
        }
        Ok(value @ Value::Object(_)) => value,
        _ => return rpc_error(Value::Null, -32700, "parse error"),
    };
    let id = request.get("id").cloned();
    if request.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return rpc_error(id.unwrap_or(Value::Null), -32600, "invalid request");
    }
    let method = request
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let params = request.get("params").cloned().unwrap_or(Value::Null);

    // A request without an id is a notification: this server keeps no per-client
    // state, so there is nothing to update and the transport's 202 is the whole
    // answer.
    let Some(id) = id else {
        return StatusCode::ACCEPTED.into_response();
    };

    let result = match method.as_str() {
        "initialize" => Ok(initialize(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_descriptors(&state).await })),
        "tools/call" => call_tool(&state, &params).await,
        // Declared capabilities are tools only. Answering these with an empty
        // list would claim the server has them and simply has none configured.
        "resources/list" | "resources/templates/list" | "prompts/list" => {
            Err((-32601, "method not found"))
        }
        _ => Err((-32601, "method not found")),
    };
    match result {
        Ok(value) => rpc_result(id, value),
        Err((code, message)) => rpc_error(id, code, message),
    }
}

fn initialize(params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(LATEST_VERSION);
    let version = if SUPPORTED_VERSIONS.contains(&requested) {
        requested
    } else {
        LATEST_VERSION
    };
    json!({
        "protocolVersion": version,
        // Nothing is ever pushed to the client, so listChanged is false rather
        // than a promise this server cannot keep.
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "gateway-next", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "Tools installed as community packages. The gateway runs a tool only when you call tools/call; it never executes a model's tool call on its own.",
    })
}

/// The MCP view of the same list the REST endpoint returns.
///
/// A tools package declares `args` (example arguments), not a JSON Schema, so the
/// input schema is an open object: claiming a narrower one would reject calls the
/// package's own `execute` would have understood.
async fn tool_descriptors(state: &GatewayContext) -> Vec<Value> {
    crate::plugin_tools::tool_entries(state)
        .await
        .into_iter()
        .map(|entry| {
            json!({
                "name": entry.get("name").cloned().unwrap_or(Value::Null),
                "description": entry.get("description").cloned().unwrap_or(Value::String(String::new())),
                "inputSchema": { "type": "object", "additionalProperties": true },
            })
        })
        .collect()
}

async fn call_tool(state: &GatewayContext, params: &Value) -> Result<Value, (i64, &'static str)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((-32602, "invalid params"))?;
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    match crate::plugin_tools::call_tool(state, name, &arguments).await {
        Ok(value) => Ok(json!({
            "content": [{ "type": "text", "text": render(&value) }],
            "isError": false,
        })),
        // A tool failure is reported *in the result*, not as a protocol error:
        // the caller's agent must see why its tool call failed and decide what to
        // do, which a JSON-RPC error does not let it do.
        Err(error) => Ok(json!({
            "content": [{ "type": "text", "text": error.body.error.code }],
            "isError": true,
        })),
    }
}

fn render(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string(other).unwrap_or_else(|_| "null".to_owned()),
    }
}

fn rpc_result(id: Value, result: Value) -> Response {
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

fn rpc_error(id: Value, code: i64, message: &'static str) -> Response {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    }))
    .into_response()
}
