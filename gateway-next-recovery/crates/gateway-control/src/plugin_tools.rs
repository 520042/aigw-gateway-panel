//! Community plugin tools exposed to agents (magpie /mcp/magpie/tools shape).
//! A tools package's `tool` hook is enumerated and callable through the isolated
//! host; the gateway never executes plugin code in-process.
use crate::{ApiError, GatewayContext};
use axum::{extract::State, Json};
use serde_json::{json, Value};

fn enabled_packages_of_kind(state: &GatewayContext, kind: &str) -> Vec<(String, String, Vec<u8>)> {
    let Ok(all) = state.store.installed_packages() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in all {
        if !p.active {
            continue;
        }
        let manifest: Value = serde_json::from_str(&p.manifest).unwrap_or(Value::Null);
        let declared = manifest
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("provider");
        if declared != kind {
            continue;
        }
        if let Ok(Some(tb)) = state.store.installed_package_tarball(&p.id) {
            out.push((p.id.clone(), p.package.clone(), tb));
        }
    }
    out
}

fn enabled_tool_packages(state: &GatewayContext) -> Vec<(String, String, Vec<u8>)> {
    enabled_packages_of_kind(state, "tools")
}

/// The short name magpie uses for a package: the registry's own alias.
///
/// `@magpie-community/tools-calc` is `calc`, `@magpie-community/middleware-model-map`
/// is `model-map` — the scope and the kind prefix are not part of the name. Tool
/// names are `<short>_<tool>` so a configuration copied from magpie works here
/// verbatim, and the full package name is still accepted on a call.
pub(crate) fn short_name(package: &str) -> String {
    let base = package.rsplit('/').next().unwrap_or(package);
    for prefix in [
        "agent-",
        "tools-",
        "middleware-",
        "page-",
        "search-",
        "routing-",
    ] {
        if let Some(rest) = base.strip_prefix(prefix) {
            if !rest.is_empty() {
                return rest.to_owned();
            }
        }
    }
    base.to_owned()
}

/// Every enabled tools package's tools, named `<package>_<tool>`.
///
/// Shared with the MCP endpoint so the REST listing and the MCP `tools/list`
/// answer cannot disagree about what is callable.
pub(crate) async fn tool_entries(state: &GatewayContext) -> Vec<Value> {
    let packs = enabled_tool_packages(state);
    let mut tools: Vec<Value> = Vec::new();
    for (_id, package, tb) in packs {
        let res = tokio::task::spawn_blocking(move || {
            crate::provider_host::package_hook(&tb, "", &json!({}), "tools", &json!({}))
        })
        .await
        .ok()
        .flatten();
        if let Some(res) = res {
            if let Some(list) = res.get("tools").and_then(Value::as_array) {
                for t in list {
                    let name = t.get("name").and_then(Value::as_str).unwrap_or("");
                    tools.push(json!({
                        // The short name, as magpie names it. `package` keeps the
                        // full npm name so a caller can still be exact.
                        "name": format!("{}_{}", short_name(&package), name),
                        "package": package,
                        "tool": name,
                        "description": t.get("description").and_then(Value::as_str).unwrap_or(""),
                    }));
                }
            }
        }
    }
    tools
}

/// List every enabled tools package's tools (REST view).
pub async fn list(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "tools": tool_entries(&state).await })))
}

#[derive(Debug, serde::Deserialize)]
pub struct ToolCall {
    pub name: String,
    #[serde(default)]
    pub args: Value,
}

/// Call one tool by its `<package>_<tool>` name through the isolated host.
///
/// The tool's own code runs in the host process, never here: this function only
/// forwards the call and returns what the host produced.
pub(crate) async fn call_tool(
    state: &GatewayContext,
    name: &str,
    args: &Value,
) -> Result<Value, ApiError> {
    let (prefix, tool) = name
        .split_once('_')
        .ok_or_else(|| ApiError::new(400, "TOOL_NAME_INVALID"))?;
    // Two spellings name the same package: the short name the list shows, and
    // the full npm name an older configuration may carry. An exact package match
    // wins; two different packages behind one short name is an error, never an
    // arbitrary pick (the tool would run in the wrong plugin).
    let candidates: Vec<(String, String, Vec<u8>)> = enabled_tool_packages(state)
        .into_iter()
        .filter(|(_, pkg, _)| pkg == prefix || short_name(pkg) == prefix)
        .collect();
    let exact = candidates
        .iter()
        .filter(|(_, pkg, _)| pkg == prefix)
        .count();
    let chosen = match (exact, candidates.len()) {
        (1, _) => candidates
            .iter()
            .find(|(_, pkg, _)| pkg == prefix)
            .cloned()
            .expect("counted one"),
        (0, 1) => candidates[0].clone(),
        (0, 0) => return Err(ApiError::new(404, "TOOL_NOT_FOUND")),
        _ => return Err(ApiError::new(409, "TOOL_NAME_AMBIGUOUS").detail(
            "more than one enabled package answers to this short name; use its full package name",
        )),
    };
    let (_id, _pkg, tb) = chosen;
    let tool = tool.to_owned();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        crate::provider_host::package_hook(
            &tb,
            "",
            &json!({}),
            "toolcall",
            &json!({ "name": tool, "args": args }),
        )
    })
    .await
    .ok()
    .flatten();
    match res {
        Some(res) => Ok(res.get("result").cloned().unwrap_or(Value::Null)),
        None => Err(ApiError::new(404, "TOOL_NOT_FOUND")),
    }
}

/// REST call entry, kept for the console's own tool workbench.
pub async fn call(
    State(state): State<GatewayContext>,
    Json(input): Json<ToolCall>,
) -> Result<Json<Value>, ApiError> {
    let result = call_tool(&state, &input.name, &input.args).await?;
    Ok(Json(json!({ "result": result })))
}

/// The web-search APIs enabled search packages provide (magpie plugin `search`
/// hook). Each vendor id is `<package>:<id>` so it cannot shadow a built-in's.
pub async fn search_vendors(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let mut vendors: Vec<Value> = Vec::new();
    for (_id, package, tb) in enabled_packages_of_kind(&state, "search") {
        let pkg = package.clone();
        let res = tokio::task::spawn_blocking(move || {
            crate::provider_host::package_hook(&tb, "", &json!({}), "searchlist", &json!({}))
        })
        .await
        .ok()
        .flatten();
        if let Some(res) = res {
            if let Some(list) = res.get("searches").and_then(Value::as_array) {
                for s in list {
                    let id = s.get("id").and_then(Value::as_str).unwrap_or("");
                    vendors.push(json!({
                        "id": format!("{}:{}", pkg, id),
                        "package": pkg,
                        "name": s.get("name").and_then(Value::as_str).unwrap_or(id),
                    }));
                }
            }
        }
    }
    Ok(Json(json!({ "vendors": vendors })))
}

#[derive(Debug, serde::Deserialize)]
pub struct SearchInput {
    pub vendor: String,
    pub query: String,
    #[serde(default)]
    pub count: Option<u32>,
}

/// Ask one plugin search vendor. The query reaches the plugin as the built-in
/// vendors' does; the plugin runs in the isolated host.
pub async fn search_ask(
    State(state): State<GatewayContext>,
    Json(input): Json<SearchInput>,
) -> Result<Json<Value>, ApiError> {
    let (package, _id) = input
        .vendor
        .split_once(':')
        .ok_or_else(|| ApiError::new(400, "SEARCH_VENDOR_INVALID"))?;
    for (_pid, pkg, tb) in enabled_packages_of_kind(&state, "search") {
        if pkg != package {
            continue;
        }
        let query = input.query.clone();
        let count = input.count.unwrap_or(6);
        let res = tokio::task::spawn_blocking(move || {
            crate::provider_host::package_hook(
                &tb,
                "",
                &json!({}),
                "search",
                &json!({ "query": query, "count": count }),
            )
        })
        .await
        .ok()
        .flatten()
        .ok_or_else(|| ApiError::new(503, "PROVIDER_HOST_UNAVAILABLE"))?;
        return Ok(Json(
            json!({ "results": res.get("results").cloned().unwrap_or(Value::Null) }),
        ));
    }
    Err(ApiError::new(404, "SEARCH_VENDOR_NOT_FOUND"))
}
