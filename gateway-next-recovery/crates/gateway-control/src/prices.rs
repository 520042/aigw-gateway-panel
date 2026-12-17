//! Money: the price a request cost, from the catalogue first and models.dev
//! second.
//!
//! Magpie's rule, as its plugin docs state it: a model may declare
//! `cost: { input, output, cache_read }` in US$ per million tokens; when it does
//! not, the models.dev entry for that provider and model is used. This module is
//! the second half — the snapshot — plus the arithmetic that turns a finished
//! request's usage into money.
//!
//! Two deliberate properties:
//!
//! * A cost is written **once**, when the request finishes, from the price known
//!   then. Re-importing prices never rewrites history, the same as a bill.
//! * Missing prices never read as zero. `None` means "no price known"; a model
//!   priced at 0 is a real free model and produces `Some(0.0)`.
use crate::{ApiError, GatewayContext};
use gateway_domain::{ModelCost, Usage};
use serde::Serialize;
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

/// The public catalogue. Overridable so a deployment can mirror it.
const DEFAULT_FEED: &str = "https://models.dev/api.json";
/// A snapshot larger than this is refused rather than parsed: the real feed is
/// ~7 MB, and an answer that large is a different document.
const MAX_FEED_BYTES: usize = 32 * 1024 * 1024;
/// The context length at which models.dev's second rate set starts to apply.
const OVER_CONTEXT_TOKENS: f64 = 200_000.0;
/// One catalogue entry larger than this is not a model description a hook can
/// use; it is dropped rather than stored.
const MAX_CATALOG_ENTRY_BYTES: usize = 8 * 1024;
/// Providers are data, not requests; a sanity bound on what one feed may add.
const MAX_PRICE_ROWS: usize = 100_000;
const FEED_SOURCE: &str = "models.dev";

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

fn feed_url() -> String {
    std::env::var("GATEWAY_PRICE_FEED")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_FEED.to_owned())
}

/// Read a price object, accepting both shapes in the wild:
///
/// * magpie / models.dev: `{ input, output, cache_read, cache_write }`
/// * OpenCode nested: `{ input, output, cache: { read, write } }`
///
/// `input` is required: without it the rest cannot be turned into money, so a
/// partial object reads as "no price" rather than a half-invented one.
pub(crate) fn cost_from_json(value: &Value) -> Option<ModelCost> {
    let number = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n >= 0.0)
    };
    let input = number("input")?;
    let cache = value.get("cache");
    Some(ModelCost {
        input,
        output: number("output"),
        cache_read: number("cache_read")
            .or_else(|| cache.and_then(|c| c.get("read")).and_then(Value::as_f64)),
        cache_write: number("cache_write")
            .or_else(|| cache.and_then(|c| c.get("write")).and_then(Value::as_f64)),
    })
}

/// What one refresh produced.
#[derive(Debug, Serialize)]
pub struct PriceRefresh {
    pub rows: u64,
    pub providers: u64,
    pub models: u64,
    pub fetched_at: u64,
    pub source: String,
}

/// Fetch the feed and replace the snapshot. Runs on demand: the gateway never
/// reaches the network for prices by itself.
pub async fn refresh(state: &GatewayContext) -> Result<PriceRefresh, ApiError> {
    let url = feed_url();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent("gateway-next")
        .build()
        .map_err(|_| ApiError::new(500, "PRICE_CLIENT_FAILED"))?;
    let response = client.get(&url).send().await.map_err(|_| {
        ApiError::new(502, "PRICE_FEED_UNREACHABLE").detail("the price feed did not answer")
    })?;
    if !response.status().is_success() {
        return Err(ApiError::new(502, "PRICE_FEED_STATUS")
            .detail(&format!("the price feed answered {}", response.status())));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| ApiError::new(502, "PRICE_FEED_UNREADABLE"))?;
    if bytes.len() > MAX_FEED_BYTES {
        return Err(ApiError::new(502, "PRICE_FEED_TOO_LARGE"));
    }
    let document: Value = serde_json::from_slice(&bytes).map_err(|_| {
        ApiError::new(502, "PRICE_FEED_INVALID").detail("the price feed is not JSON")
    })?;
    let now = now_ms();
    let (rows, providers, catalog) = compact(&document, now)?;
    let models = rows.iter().filter(|row| row.provider.is_empty()).count() as u64;
    state
        .store
        .replace_model_prices(&rows)
        .map_err(ApiError::storage)?;
    // The same fetch seeds `provider.models` for plugin model hooks.
    state
        .store
        .replace_catalog_models(&catalog, now)
        .map_err(ApiError::storage)?;
    Ok(PriceRefresh {
        rows: rows.len() as u64,
        providers,
        models,
        fetched_at: now,
        source: url,
    })
}

/// Reduce the feed to one row per `(provider, model)` plus the
/// provider-agnostic rows where every provider agrees.
fn compact(
    document: &Value,
    now: u64,
) -> Result<
    (
        Vec<gateway_storage::prices::PriceRow>,
        u64,
        Vec<gateway_storage::prices::CatalogRow>,
    ),
    ApiError,
> {
    let providers = document.as_object().ok_or_else(|| {
        ApiError::new(502, "PRICE_FEED_INVALID")
            .detail("the feed is not an object keyed by provider")
    })?;
    let mut rows: Vec<gateway_storage::prices::PriceRow> = Vec::new();
    // The model objects themselves, for `provider.models`; bounded so one huge
    // entry cannot bloat the database.
    let mut catalog: Vec<gateway_storage::prices::CatalogRow> = Vec::new();
    // model id -> the distinct (base, over-200k) price pairs seen for it.
    let mut seen: std::collections::HashMap<String, Vec<(ModelCost, Option<ModelCost>)>> =
        std::collections::HashMap::new();
    for (provider, entry) in providers {
        let Some(models) = entry.get("models").and_then(Value::as_object) else {
            continue;
        };
        for (model, row) in models {
            if let Ok(entry) = serde_json::to_string(row) {
                if entry.len() <= MAX_CATALOG_ENTRY_BYTES {
                    catalog.push(gateway_storage::prices::CatalogRow {
                        provider: provider.clone(),
                        model: model.clone(),
                        entry,
                    });
                }
            }
            let Some(cost) = row.get("cost").and_then(cost_from_json) else {
                continue;
            };
            let over_200k = row
                .get("cost")
                .and_then(|cost| cost.get("context_over_200k"))
                .and_then(cost_from_json);
            rows.push(gateway_storage::prices::PriceRow {
                provider: provider.clone(),
                model: model.clone(),
                cost,
                over_200k,
                currency: "USD".into(),
                source: FEED_SOURCE.into(),
                fetched_at: now,
            });
            let bucket = seen.entry(model.clone()).or_default();
            if !bucket.iter().any(|known: &(ModelCost, Option<ModelCost>)| {
                same_price(&known.0, &cost) && same_optional(known.1, over_200k)
            }) {
                bucket.push((cost, over_200k));
            }
            if rows.len() > MAX_PRICE_ROWS {
                return Err(ApiError::new(502, "PRICE_FEED_TOO_LARGE").detail(&format!(
                    "the feed prices more than {MAX_PRICE_ROWS} models"
                )));
            }
        }
    }
    // One price for an id across every provider: safe to use when the connection's
    // provider is not in the feed at all. Disagreement stores nothing, because
    // guessing which vendor's price applies would be an invention.
    for (model, prices) in seen {
        if prices.len() == 1 {
            let (cost, over_200k) = prices[0];
            rows.push(gateway_storage::prices::PriceRow {
                provider: String::new(),
                model,
                cost,
                over_200k,
                currency: "USD".into(),
                source: FEED_SOURCE.into(),
                fetched_at: now,
            });
        }
    }
    Ok((rows, providers.len() as u64, catalog))
}

fn same_optional(a: Option<ModelCost>, b: Option<ModelCost>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same_price(&a, &b),
        _ => false,
    }
}

fn same_price(a: &ModelCost, b: &ModelCost) -> bool {
    let close = |x: Option<f64>, y: Option<f64>| match (x, y) {
        (None, None) => true,
        (Some(x), Some(y)) => (x - y).abs() < 1e-9,
        _ => false,
    };
    (a.input - b.input).abs() < 1e-9
        && close(a.output, b.output)
        && close(a.cache_read, b.cache_read)
        && close(a.cache_write, b.cache_write)
}

/// Where a price came from, for the console to say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// The connection's own catalogue declared it (a plugin's `models` entry).
    Catalogue,
    /// The models.dev snapshot.
    Snapshot,
}

/// The price for this connection's model, catalogue first, snapshot second.
pub(crate) fn price_for(
    state: &GatewayContext,
    connection_id: &str,
    model: &str,
) -> Option<gateway_storage::prices::Price> {
    priced_for(state, connection_id, model).map(|(price, _)| price)
}

/// The price and where it came from.
pub(crate) fn priced_for(
    state: &GatewayContext,
    connection_id: &str,
    model: &str,
) -> Option<(gateway_storage::prices::Price, Source)> {
    if let Ok(Some(connection)) = state.store.provider_connection(connection_id) {
        // The catalogue's own word beats the public list: a plugin knows the
        // price it sells at. It declares one rate set; long-context pricing
        // comes from the public list.
        if let Ok(models) = state.store.provider_connection_models(connection_id) {
            if let Some(row) = models.iter().find(|row| row.model == model) {
                if let Some(cost) = row.cost {
                    return Some((
                        gateway_storage::prices::Price {
                            base: cost,
                            over_200k: None,
                        },
                        Source::Catalogue,
                    ));
                }
            }
        }
        if let Ok(Some(price)) = state.store.model_price(&connection.provider_id, model) {
            return Some((price, Source::Snapshot));
        }
    }
    None
}

/// What one finished request cost in US$, or `None` when no price is known.
///
/// Buckets are priced separately. A missing cache price falls back to the input
/// price (cache tokens are prompt tokens, and the input rate is their ceiling);
/// a missing *output* price makes the cost unknown, because inventing an output
/// rate would be off by the factor vendors actually charge.
pub(crate) fn cost_of(
    state: &GatewayContext,
    connection_id: &str,
    model: &str,
    usage: &Usage,
) -> Option<f64> {
    if usage.input_tokens.is_none() && usage.output_tokens.is_none() {
        return None;
    }
    let price = price_for(state, connection_id, model)?;
    let read = usage.cache_read_tokens.unwrap_or(0) as f64;
    let write = usage.cache_write_tokens.unwrap_or(0) as f64;
    let input = match usage.input_tokens {
        Some(input) if usage.prompt_includes_cache => input.saturating_sub(read as u64) as f64,
        Some(input) => input as f64,
        None => 0.0,
    };
    let output = usage.output_tokens.unwrap_or(0) as f64;
    // The long-context rate set replaces the base one for the whole request:
    // vendors charge the higher rate on the entire prompt, not just the excess.
    let price = if input + read + write > OVER_CONTEXT_TOKENS {
        price.over_200k.unwrap_or(price.base)
    } else {
        price.base
    };
    // Cache read/write are prompt tokens: charge them at their own rate when the
    // source priced it, and at the input rate otherwise (their ceiling).
    let read_price = price.cache_read.unwrap_or(price.input);
    let write_price = price.cache_write.unwrap_or(price.input);
    let mut cost = (input * price.input + read * read_price + write * write_price) / 1_000_000.0;
    if output > 0.0 {
        let output_price = price.output?;
        cost += output * output_price / 1_000_000.0;
    }
    Some(round_money(cost))
}

/// Six decimals is a micro-dollar: below that the number is louder than the
/// token counts it came from.
fn round_money(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

#[derive(Debug, Serialize)]
pub struct PriceSummary {
    pub rows: u64,
    /// When the snapshot was imported; `null` when none has been.
    pub fetched_at: Option<u64>,
    pub source: Option<String>,
}

/// `GET /api/v1/market/prices`: how much of the snapshot is loaded. No price
/// rows are returned — the console needs the coverage, not the catalogue.
pub async fn summary(
    axum::extract::State(state): axum::extract::State<GatewayContext>,
) -> Result<axum::Json<PriceSummary>, ApiError> {
    let summary = state.store.price_summary().map_err(ApiError::storage)?;
    Ok(axum::Json(PriceSummary {
        rows: summary.rows,
        fetched_at: summary.fetched_at,
        source: summary.source,
    }))
}

/// `POST /api/v1/market/prices/refresh`: fetch and replace the snapshot.
pub async fn refresh_handler(
    axum::extract::State(state): axum::extract::State<GatewayContext>,
) -> Result<axum::Json<PriceRefresh>, ApiError> {
    Ok(axum::Json(refresh(&state).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn both_price_shapes_are_read_and_a_missing_input_is_no_price() {
        // magpie / models.dev shape.
        let flat = cost_from_json(&json!({"input": 3, "output": 15, "cache_read": 0.3}))
            .expect("flat shape");
        assert_eq!(flat.input, 3.0);
        assert_eq!(flat.output, Some(15.0));
        assert_eq!(flat.cache_read, Some(0.3));
        assert_eq!(flat.cache_write, None);

        // OpenCode's nested cache shape.
        let nested =
            cost_from_json(&json!({"input": 1.5, "output": 4, "cache": {"read": 0.1, "write": 2}}))
                .expect("nested shape");
        assert_eq!(nested.cache_read, Some(0.1));
        assert_eq!(nested.cache_write, Some(2.0));

        // No input, negative or non-finite numbers: not a price. A zero input is
        // a real price (a free model), and must survive.
        assert!(cost_from_json(&json!({"output": 1})).is_none());
        assert!(cost_from_json(&json!({"input": -1, "output": 1})).is_none());
        assert!(cost_from_json(&json!({"input": "3"})).is_none());
        assert_eq!(
            cost_from_json(&json!({"input": 0})).map(|c| c.input),
            Some(0.0)
        );
    }

    #[test]
    fn a_disagreeing_feed_produces_no_provider_agnostic_row() {
        let feed = json!({
            "vendor-a": {"models": {"shared": {"cost": {"input": 1, "output": 2}}}},
            "vendor-b": {"models": {"shared": {"cost": {"input": 5, "output": 9}}}},
            "vendor-c": {"models": {"solo": {"cost": {"input": 3, "output": 4,
                "context_over_200k": {"input": 6, "output": 8}}}}}
        });
        let (rows, providers, catalog) = compact(&feed, 7).unwrap();
        assert_eq!(providers, 3);
        assert_eq!(catalog.len(), 3, "one entry per provider model");
        // Three exact rows plus one provider-agnostic row for the model every
        // provider agrees on ("solo" has a single entry).
        assert_eq!(rows.len(), 4, "{rows:?}");
        assert!(rows
            .iter()
            .any(|row| row.provider.is_empty() && row.model == "solo"));
        assert!(!rows
            .iter()
            .any(|row| row.provider.is_empty() && row.model == "shared"));
        // The long-context rate travels with the price, or a big request would be
        // priced at the base rate.
        let solo = rows
            .iter()
            .find(|row| row.provider.is_empty() && row.model == "solo")
            .unwrap();
        assert_eq!(solo.over_200k.map(|cost| cost.input), Some(6.0));
    }
}
