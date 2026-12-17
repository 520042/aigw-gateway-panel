//! `gateway-provider-host models`: run the package's `provider.models` hook with
//! a host-mediated `fetch`.
//!
//! This mode is separate from `describe` because it needs an async JS runtime
//! (the provider hooks await fetch). The package still runs in this process, not
//! gatewayd; the only network destination is the provider's declared origin.
use anyhow::{anyhow, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rquickjs::{
    function::Async, AsyncContext, AsyncRuntime, Ctx, Function, Module, Object, Promise,
};
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::{
    io::Read,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const MAX_TARBALL_BYTES: usize = 8 * 1024 * 1024;
const MAX_MODULE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_MODELS: usize = 500;

#[derive(Debug, Serialize)]
struct Model {
    id: String,
    name: String,
    context_window: Option<u64>,
    max_output_tokens: Option<u64>,
    modalities: Vec<String>,
    reasoning: bool,
    /// The vendor's own word that the plan serves this at no cost (magpie free).
    free: bool,
    /// The credits a request costs as a multiple (Qoder price_factor, WorkBuddy
    /// "x0.03"); 0 = none given. Never inferred from free.
    rate: f64,
    /// The catalogue's own price, passed through untouched (US$ per million
    /// tokens). The control plane parses both shapes the ecosystem uses.
    #[serde(skip_serializing_if = "Option::is_none")]
    cost: Option<Json>,
    /// The wire protocol this model's `fetch` is written for, when it is not the
    /// OpenAI-compatible default. Taken from the model's own `api.npm`, the same
    /// field the reference's AI SDK uses to pick the request shape.
    #[serde(skip_serializing_if = "Option::is_none")]
    wire: Option<String>,
}

pub(crate) fn models_main() -> Result<()> {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let request: Json = serde_json::from_str(&line)?;
    let id = request.get("id").cloned().unwrap_or(Json::Null);
    // The catalogue the reference seeds `provider.models` with: the provider's
    // own models.dev entries, keyed by id.
    let catalog = request
        .get("catalog")
        .cloned()
        .filter(Json::is_object)
        .unwrap_or_else(|| json!({}));
    let response = (|| -> Result<Vec<Model>> {
        let encoded = request
            .get("tarball")
            .and_then(Json::as_str)
            .ok_or_else(|| anyhow!("tarball is required"))?;
        let api_key = request
            .get("api_key")
            .and_then(Json::as_str)
            .filter(|key| !key.is_empty())
            .ok_or_else(|| anyhow!("api_key is required"))?;
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|_| anyhow!("tarball is not base64"))?;
        ensure!(
            bytes.len() <= MAX_TARBALL_BYTES,
            "package tarball exceeds the limit"
        );
        let source = module_source(&bytes)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(run_models(source, api_key, catalog.clone()))
    })();
    match response {
        Ok(models) => println!("{}", json!({"id": id, "ok": true, "models": models})),
        Err(error) => println!(
            "{}",
            json!({"id": id, "ok": false, "error": format!("{error:#}")})
        ),
    }
    Ok(())
}

fn module_source(bytes: &[u8]) -> Result<String> {
    ensure!(bytes.starts_with(&[0x1f, 0x8b]), "package is not gzip");
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    // The entry comes from the package's own `exports`/`main`, as in `describe`.
    let wanted = crate::entry::resolve_in_tarball(&mut archive)?;
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    for entry in archive.entries().context("tar entries")? {
        let mut entry = entry.context("tar entry")?;
        let path = entry.path().context("tar path")?;
        let text = path.to_string_lossy();
        ensure!(
            !text.contains('\\') && !text.split('/').any(|part| part == ".."),
            "unsafe tar path"
        );
        if text == wanted {
            let mut source = Vec::new();
            entry
                .by_ref()
                .take(MAX_MODULE_BYTES + 1)
                .read_to_end(&mut source)
                .context("read module")?;
            ensure!(
                source.len() as u64 <= MAX_MODULE_BYTES,
                "module exceeds the limit"
            );
            return String::from_utf8(source).context("module is not UTF-8");
        }
    }
    Err(anyhow!("package module {wanted} missing"))
}

async fn run_models(source: String, api_key: &str, catalog: Json) -> Result<Vec<Model>> {
    let runtime = AsyncRuntime::new().context("QuickJS runtime")?;
    runtime.set_memory_limit(64 * 1024 * 1024).await;
    let started = Instant::now();
    runtime
        .set_interrupt_handler(Some(Box::new(move || {
            started.elapsed() > Duration::from_secs(20)
        })))
        .await;
    let context = AsyncContext::full(&runtime)
        .await
        .context("QuickJS context")?;
    let allowed = Arc::new(Mutex::new(String::new()));
    context
        .async_with(async |ctx| {
            ctx.eval::<(), _>(
                r#"
                globalThis.__getAuth = () => ({ type: "api", key: globalThis.__apiKey });
                globalThis.fetch = async (url, init) => {
                    const r = JSON.parse(await hostFetch(String(url)));
                    return { ok: r.ok, status: r.status, text: async () => r.body, json: async () => JSON.parse(r.body) };
                };
                globalThis.AbortSignal = { timeout: (ms) => ({ aborted: false, reason: `timeout:${ms}` }) };
                globalThis.AbortController = class { constructor() { this.signal = { aborted: false }; } abort() { this.signal.aborted = true; } };
            "#,
            )
            .context("host stubs")?;
            ctx.globals().set("__apiKey", api_key.to_owned())?;
            let allow = allowed.clone();
            let fetch = Function::new(
                ctx.clone(),
                Async(move |_ctx: Ctx<'_>, url: String| {
                    let allow = allow.clone();
                    async move { host_get(&url, &allow).map_err(|_| rquickjs::Error::Unknown) }
                }),
            )?;
            ctx.globals().set("hostFetch", fetch)?;

            let module =
                Module::declare(ctx.clone(), "index.mjs", source).context("declare module")?;
            let (module, promise) = module.eval().context("evaluate module")?;
            promise.into_future::<()>().await.context("module promise")?;
            let namespace = module.namespace().context("module namespace")?;
            let mut factory: Option<Function> = None;
            for key in namespace
                .keys::<std::string::String>()
                .filter_map(Result::ok)
            {
                if key.starts_with('_') {
                    continue;
                }
                if let Ok(function) = namespace.get::<_, Function>(&key) {
                    factory = Some(function);
                    break;
                }
            }
            let factory = factory.ok_or_else(|| anyhow!("package exports no plugin function"))?;
            let plugin: Object = factory
                .call::<_, Promise>(())
                .context("call plugin factory")?
                .into_future()
                .await
                .context("plugin promise")?;
            let config: Function = plugin
                .get("config")
                .map_err(|_| anyhow!("plugin has no config hook"))?;
            let cfg: Object = ctx.eval("({})").context("config object")?;
            config
                .call::<_, Promise>((cfg.clone(),))
                .context("call config")?
                .into_future::<()>()
                .await
                .context("config promise")?;
            let providers: Object = cfg
                .get("provider")
                .map_err(|_| anyhow!("config produced no provider object"))?;
            let mut chosen: Option<Object> = None;
            for key in providers
                .keys::<std::string::String>()
                .filter_map(Result::ok)
            {
                if let Ok(value) = providers.get::<_, Object>(&key) {
                    if string_field(&value, &["api", "baseURL", "base_url"]).is_some() {
                        chosen = Some(value);
                        break;
                    }
                }
            }
            let provider = chosen.ok_or_else(|| anyhow!("config has no usable provider"))?;
            let base_url = string_field(&provider, &["api", "baseURL", "base_url"])
                .ok_or_else(|| anyhow!("provider has no base URL"))?;
            // A provider may declare the SDK once; a row that does not name its
            // own inherits it. Kiro's static fallback rows are of this kind.
            let provider_npm = string_field(&provider, &["npm"]);
            let parsed = url::Url::parse(&base_url).context("provider base URL")?;
            ensure!(
                matches!(parsed.scheme(), "http" | "https"),
                "provider base URL must be http(s)"
            );
            *allowed.lock().map_err(|_| anyhow!("allowlist lock"))? =
                format!("{}/", parsed.origin().ascii_serialization());

            if let Ok(auth) = plugin.get::<_, Object>("auth") {
                if let Ok(loader) = auth.get::<_, Function>("loader") {
                    let get_auth: Function = ctx.globals().get("__getAuth")?;
                    let _: Object = loader
                        .call::<_, Promise>((get_auth,))
                        .context("call auth.loader")?
                        .into_future()
                        .await
                        .context("auth.loader promise")?;
                }
            }
            let hook: Object = plugin
                .get("provider")
                .map_err(|_| anyhow!("plugin has no provider hook"))?;
            let models_fn: Function = hook
                .get("models")
                .map_err(|_| anyhow!("provider has no models hook"))?;
            let bootstrap: Object = ctx.eval("({})").context("bootstrap provider")?;
            let catalog: Object = ctx
                .json_parse(serde_json::to_string(&catalog)?)
                .context("catalog json")?
                .into_object()
                .ok_or_else(|| anyhow!("catalog is not an object"))?;
            bootstrap
                .set("models", catalog)
                .context("bootstrap models")?;
            let options: Object = ctx
                .eval("({auth:{type:'api',key:globalThis.__apiKey}})")
                .context("models options")?;
            let rows: Object = models_fn
                .call::<_, Promise>((bootstrap, options))
                .context("call provider.models")?
                .into_future()
                .await
                .context("provider.models promise")?;
            ctx.globals().set("__rows", rows)?;
            let json: String = ctx
                .eval("JSON.stringify(globalThis.__rows)")
                .context("serialize models")?;
            let rows: serde_json::Map<String, Json> = serde_json::from_str(&json)?;
            let mut models = Vec::new();
            for (id, row) in rows {
                if models.len() >= MAX_MODELS {
                    return Err(anyhow!("too many models"));
                }
                models.push(model_from_json(&id, &row, provider_npm.as_deref()));
            }
            ensure!(!models.is_empty(), "provider returned no models");
            Ok(models)
        })
        .await
}

fn string_field(object: &Object<'_>, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        object
            .get::<_, String>(*name)
            .ok()
            .filter(|value| !value.trim().is_empty())
    })
}

fn model_from_json(id: &str, row: &Json, provider_npm: Option<&str>) -> Model {
    let name = row
        .get("name")
        .and_then(Json::as_str)
        .unwrap_or(id)
        .to_owned();
    let limit = row.get("limit");
    let context_window = limit
        .and_then(|limit| limit.get("context"))
        .and_then(Json::as_u64)
        .or_else(|| row.get("context_window").and_then(Json::as_u64));
    let max_output_tokens = limit
        .and_then(|limit| limit.get("output"))
        .and_then(Json::as_u64)
        .or_else(|| row.get("max_output_tokens").and_then(Json::as_u64));
    let reasoning = row
        .get("reasoning")
        .and_then(Json::as_bool)
        .unwrap_or(false);
    let mut modalities: Vec<String> = row
        .get("modalities")
        .and_then(|modalities| modalities.get("input"))
        .and_then(Json::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Json::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    modalities.sort();
    modalities.dedup();
    if modalities.is_empty() {
        modalities.push("text".into());
    }
    let free = row.get("free").and_then(Json::as_bool).unwrap_or(false);
    let rate = row
        .get("rate")
        .and_then(Json::as_f64)
        .or_else(|| row.get("price_factor").and_then(Json::as_f64))
        .or_else(|| row.get("priceFactor").and_then(Json::as_f64))
        .unwrap_or(0.0);
    let wire = wire_for_npm(
        row.get("api")
            .and_then(|api| api.get("npm"))
            .and_then(Json::as_str)
            .or_else(|| row.get("npm").and_then(Json::as_str))
            .or(provider_npm),
    );
    Model {
        id: id.to_owned(),
        name,
        context_window,
        max_output_tokens,
        modalities,
        reasoning,
        free,
        rate,
        cost: row.get("cost").cloned(),
        wire,
    }
}

/// The wire protocol named by an AI SDK package. Only Anthropic differs from the
/// gateway's default today; an unknown or OpenAI-compatible package keeps `None`.
fn wire_for_npm(npm: Option<&str>) -> Option<String> {
    match npm {
        Some(name) if name.starts_with("@ai-sdk/anthropic") => Some("anthropic".to_owned()),
        _ => None,
    }
}

fn host_get(url: &str, allowed: &Arc<Mutex<String>>) -> Result<String> {
    let prefix = allowed
        .lock()
        .map_err(|_| anyhow!("allowlist lock"))?
        .clone();
    ensure!(!prefix.is_empty(), "fetch allowlist is empty");
    ensure!(url.starts_with(&prefix), "destination blocked");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .redirects(0)
        .build();
    let response = agent.get(url).call().map_err(|_| anyhow!("fetch failed"))?;
    let status = response.status();
    let mut body = String::new();
    response
        .into_reader()
        .take(2 * 1024 * 1024 + 1)
        .read_to_string(&mut body)
        .map_err(|_| anyhow!("fetch read failed"))?;
    ensure!(body.len() <= 2 * 1024 * 1024, "fetch response too large");
    Ok(json!({"ok": status < 400, "status": status, "body": body}).to_string())
}

#[cfg(test)]
mod tests {
    use super::{model_from_json, wire_for_npm};

    #[test]
    fn a_runtime_model_sdk_name_selects_the_wire() {
        assert_eq!(
            wire_for_npm(Some("@ai-sdk/anthropic")).as_deref(),
            Some("anthropic")
        );
        assert_eq!(wire_for_npm(Some("@ai-sdk/openai-compatible")), None);
    }

    /// Kiro's static `provider.models` rows carry no `api`; the provider-level
    /// `npm` is the only declaration left, so the row must inherit it.
    #[test]
    fn a_static_row_inherits_the_provider_npm() {
        let row = model_from_json("m", &serde_json::json!({}), Some("@ai-sdk/anthropic"));
        assert_eq!(row.wire.as_deref(), Some("anthropic"));
        let row = model_from_json("m", &serde_json::json!({}), None);
        assert_eq!(row.wire, None);
    }
}
