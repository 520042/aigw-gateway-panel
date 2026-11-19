//! Process and traffic counters exposed in Prometheus text format.
//!
//! Deliberately in-process and dependency-free: the gateway is a single-node
//! product, and operators need a scrape target that cannot fail independently.
//! Persisted history stays in SQLite; these counters describe the running
//! process (uptime, traffic, availability failures) and are reset by restart.
//!
//! One counter here is *not* monotonic: the per-model in-flight gauge. It is the
//! only live signal the console has about what the gateway is doing right now,
//! because a request record is written only when the request finishes.

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, PoisonError,
    },
    time::Instant,
};

/// One model's live state.
#[derive(Debug, Default)]
struct ModelLoad {
    /// Requests currently running against this model.
    in_flight: AtomicU64,
    /// Highest `in_flight` seen since the process started.
    ///
    /// The console shows this next to the live number because the gateway does
    /// not impose a per-model concurrency limit, so there is no honest
    /// denominator. A measured peak still answers "is this model busy" without
    /// inventing a capacity.
    peak: AtomicU64,
}

/// Counters that only ever increase while the process runs.
#[derive(Debug)]
pub struct Metrics {
    started: Instant,
    pub requests_total: AtomicU64,
    pub requests_failed: AtomicU64,
    pub requests_cancelled: AtomicU64,
    pub plugin_unavailable: AtomicU64,
    /// Per-model live load, keyed by the model name the client asked for.
    ///
    /// A `Mutex<HashMap>` rather than a lock-free map: the map changes shape only
    /// when a new model appears, and the critical section is two instructions.
    /// Correctness here is worth more than shaving a lock, because a wrong
    /// in-flight count is invisible to the operator until it misleads them.
    models: Mutex<std::collections::HashMap<String, ModelLoad>>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}

/// Decrements a model's in-flight count when dropped.
///
/// The count must be released on *every* path, including a dropped response
/// future and a client disconnect mid-stream, or the gauge drifts upward until
/// it is meaningless. A guard makes that the compiler's problem instead of a
/// convention every early return has to remember.
pub struct InFlightGuard {
    metrics: std::sync::Arc<Metrics>,
    model: String,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.metrics.leave(&self.model);
    }
}

impl Metrics {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            requests_total: AtomicU64::new(0),
            requests_failed: AtomicU64::new(0),
            requests_cancelled: AtomicU64::new(0),
            plugin_unavailable: AtomicU64::new(0),
            models: Mutex::new(std::collections::HashMap::new()),
        }
    }

    fn bump(counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_request(&self, status: &str) {
        Self::bump(&self.requests_total);
        match status {
            "success" => {}
            "cancelled" => Self::bump(&self.requests_cancelled),
            _ => Self::bump(&self.requests_failed),
        }
    }

    pub fn record_rejection(&self, code: &str) {
        if matches!(
            code,
            "PLUGIN_NOT_AVAILABLE" | "PLUGIN_RUNTIME_UNSUPPORTED" | "PLUGIN_SCHEMA_UNSUPPORTED"
        ) {
            Self::bump(&self.plugin_unavailable);
        }
    }

    pub fn uptime_seconds(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    /// Record that one request started against `model`, returning the guard that
    /// releases it.
    pub fn enter(self: &std::sync::Arc<Self>, model: &str) -> InFlightGuard {
        let mut models = self.models.lock().unwrap_or_else(PoisonError::into_inner);
        let load = models.entry(model.to_owned()).or_default();
        // Plain load/store rather than `fetch_add`/`fetch_max`: both atomic
        // read-modify-writes are newer than this crate's MSRV, and the `models`
        // lock already serialises every update to one model's counters, so the
        // stronger primitives would buy nothing.
        let now = load.in_flight.load(Ordering::Relaxed) + 1;
        load.in_flight.store(now, Ordering::Relaxed);
        if now > load.peak.load(Ordering::Relaxed) {
            load.peak.store(now, Ordering::Relaxed);
        }
        drop(models);
        InFlightGuard {
            metrics: std::sync::Arc::clone(self),
            model: model.to_owned(),
        }
    }

    fn leave(&self, model: &str) {
        let mut models = self.models.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(load) = models.get_mut(model) {
            // Decrement only when there is something to decrement. Calling
            // `fetch_sub` unconditionally would wrap to `u64::MAX` on a double
            // release and turn the gauge into nonsense; the read-then-write
            // window is closed by `models` being locked for the whole call, so no
            // other thread can move the value in between.
            let current = load.in_flight.load(Ordering::Relaxed);
            if current > 0 {
                load.in_flight.store(current - 1, Ordering::Relaxed);
            }
        }
    }

    /// Live load for one model: (in flight, peak).
    pub fn model_load(&self, model: &str) -> (u64, u64) {
        let models = self.models.lock().unwrap_or_else(PoisonError::into_inner);
        models
            .get(model)
            .map(|load| {
                (
                    load.in_flight.load(Ordering::Relaxed),
                    load.peak.load(Ordering::Relaxed),
                )
            })
            .unwrap_or((0, 0))
    }

    /// Every model this process has seen, in name order so output is stable.
    pub fn model_loads(&self) -> Vec<(String, u64, u64)> {
        let models = self.models.lock().unwrap_or_else(PoisonError::into_inner);
        let mut rows: Vec<(String, u64, u64)> = models
            .iter()
            .map(|(model, load)| {
                (
                    model.clone(),
                    load.in_flight.load(Ordering::Relaxed),
                    load.peak.load(Ordering::Relaxed),
                )
            })
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    }
}

/// Make a label value safe for the exposition format.
///
/// `"` and `\` are escaped as the format requires. Control characters are
/// *replaced*, not escaped: `\n` inside a quoted label is decoded back into a
/// real newline by a Prometheus parser, so escaping alone still lets a label
/// value smuggle in a line break. Whitespace-collapsing keeps the label opaque,
/// and a model name has no legitimate use for a control character.
pub fn escape_label(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other if other.is_control() => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

/// Render the exposition format.
///
/// The only labels are model names, which the operator chose. No key, prompt,
/// upstream body or credential can reach this output.
pub fn render(metrics: &Metrics, sources: usize, enabled: usize) -> String {
    let mut out = String::with_capacity(1536);
    out.push_str("# HELP gateway_uptime_seconds Seconds since this process started.\n");
    out.push_str("# TYPE gateway_uptime_seconds gauge\n");
    out.push_str(&format!(
        "gateway_uptime_seconds {}\n",
        metrics.uptime_seconds()
    ));
    out.push_str("# HELP gateway_requests_total Chat requests handled by this process.\n");
    out.push_str("# TYPE gateway_requests_total counter\n");
    out.push_str(&format!(
        "gateway_requests_total {}\n",
        metrics.requests_total.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP gateway_requests_failed Chat requests that ended in error.\n");
    out.push_str("# TYPE gateway_requests_failed counter\n");
    out.push_str(&format!(
        "gateway_requests_failed {}\n",
        metrics.requests_failed.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP gateway_requests_cancelled Chat requests cancelled by the client.\n");
    out.push_str("# TYPE gateway_requests_cancelled counter\n");
    out.push_str(&format!(
        "gateway_requests_cancelled {}\n",
        metrics.requests_cancelled.load(Ordering::Relaxed)
    ));
    out.push_str(
        "# HELP gateway_plugin_unavailable Requests rejected because a plugin could not run.\n",
    );
    out.push_str("# TYPE gateway_plugin_unavailable counter\n");
    out.push_str(&format!(
        "gateway_plugin_unavailable {}\n",
        metrics.plugin_unavailable.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP gateway_sources Configured upstream sources.\n");
    out.push_str("# TYPE gateway_sources gauge\n");
    out.push_str(&format!("gateway_sources {sources}\n"));
    out.push_str("# HELP gateway_sources_enabled Enabled upstream sources.\n");
    out.push_str("# TYPE gateway_sources_enabled gauge\n");
    out.push_str(&format!("gateway_sources_enabled {enabled}\n"));
    out.push_str("# HELP gateway_model_in_flight Requests currently running per model.\n");
    out.push_str("# TYPE gateway_model_in_flight gauge\n");
    out.push_str(
        "# HELP gateway_model_peak_in_flight Highest concurrent requests seen per model.\n",
    );
    out.push_str("# TYPE gateway_model_peak_in_flight gauge\n");
    for (model, in_flight, peak) in metrics.model_loads() {
        let label = escape_label(&model);
        out.push_str(&format!(
            "gateway_model_in_flight{{model=\"{label}\"}} {in_flight}\n"
        ));
        out.push_str(&format!(
            "gateway_model_peak_in_flight{{model=\"{label}\"}} {peak}\n"
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn counters_and_exposition_have_no_user_data() {
        let metrics = Metrics::new();
        metrics.record_request("success");
        metrics.record_request("error");
        metrics.record_request("cancelled");
        metrics.record_rejection("PLUGIN_NOT_AVAILABLE");
        let text = render(&metrics, 2, 1);
        assert!(text.contains("gateway_requests_total 3"));
        assert!(text.contains("gateway_requests_failed 1"));
        assert!(text.contains("gateway_requests_cancelled 1"));
        assert!(text.contains("gateway_plugin_unavailable 1"));
        assert!(text.contains("gateway_sources 2"));
        assert!(text.contains("gateway_sources_enabled 1"));
        // With no model seen yet no labeled line is emitted at all, so the
        // original "no label carries user data" property still holds trivially.
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            assert!(!line.contains('{'), "unexpected label in {line}");
        }
    }

    #[test]
    fn in_flight_rises_and_falls_with_the_guard() {
        let metrics = Arc::new(Metrics::new());
        assert_eq!(metrics.model_load("m"), (0, 0));
        let first = metrics.enter("m");
        assert_eq!(metrics.model_load("m"), (1, 1));
        let second = metrics.enter("m");
        assert_eq!(metrics.model_load("m"), (2, 2));
        drop(first);
        assert_eq!(metrics.model_load("m"), (1, 2), "peak must not fall back");
        drop(second);
        // Back to zero but the peak is remembered: that is what the console shows
        // next to the live number.
        assert_eq!(metrics.model_load("m"), (0, 2));
    }

    #[test]
    fn dropping_a_guard_on_a_dead_future_still_releases_the_slot() {
        let metrics = Arc::new(Metrics::new());
        {
            let _guard = metrics.enter("m");
            assert_eq!(metrics.model_load("m").0, 1);
        }
        // A cancelled request releases through Drop, which is the path a client
        // disconnect takes. Without this the gauge would only ever climb.
        assert_eq!(metrics.model_load("m").0, 0);
    }

    #[test]
    fn models_are_tracked_independently() {
        let metrics = Arc::new(Metrics::new());
        let _a = metrics.enter("alpha");
        let _b = metrics.enter("beta");
        let _b2 = metrics.enter("beta");
        assert_eq!(metrics.model_load("alpha"), (1, 1));
        assert_eq!(metrics.model_load("beta"), (2, 2));
        assert_eq!(metrics.model_load("never-seen"), (0, 0));
        // Sorted, so a scrape and a page render do not shuffle between reads.
        assert_eq!(
            metrics
                .model_loads()
                .into_iter()
                .map(|(name, _, _)| name)
                .collect::<Vec<_>>(),
            vec!["alpha".to_owned(), "beta".to_owned()]
        );
    }

    #[test]
    fn label_values_cannot_inject_a_metric_line() {
        assert_eq!(escape_label("plain"), "plain");
        assert_eq!(escape_label("a\"b"), "a\\\"b");
        assert_eq!(escape_label("a\\b"), "a\\\\b");
        let metrics = Arc::new(Metrics::new());
        drop(metrics.enter("evil\"} 1\ngateway_requests_total"));
        let text = render(&metrics, 0, 0);
        // The quote is escaped and the newline is gone, so the whole attack stays
        // inside one label on one metric line. Nine lines: the seven unlabelled
        // gauges plus the two per-model ones this renderer wrote.
        let metric_lines: Vec<&str> = text
            .lines()
            .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
            .collect();
        assert_eq!(
            metric_lines.len(),
            9,
            "label injection created extra lines: {metric_lines:?}"
        );
        assert!(text.contains(r#"model="evil\"} 1 gateway_requests_total""#));
    }

    #[test]
    fn control_characters_are_replaced_not_escaped() {
        // Escaping a newline as `\n` inside a quoted label is not enough: a
        // Prometheus parser decodes the escape back into a real newline, which is
        // exactly how a label value can still break the format.
        assert_eq!(escape_label("a\nb"), "a b");
        assert_eq!(escape_label("a\tb"), "a b");
        // Non-ASCII names are ordinary characters and survive untouched, because
        // model names are frequently not ASCII.
        assert_eq!(escape_label("模型-甲"), "模型-甲");
    }
}
