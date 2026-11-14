//! Process and traffic counters exposed in Prometheus text format.
//!
//! Deliberately in-process and dependency-free: the gateway is a single-node
//! product, and operators need a scrape target that cannot fail independently.
//! Persisted history stays in SQLite; these counters describe the running
//! process (uptime, traffic, availability failures) and are reset by restart.

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

/// Counters that only ever increase while the process runs.
#[derive(Debug)]
pub struct Metrics {
    started: Instant,
    pub requests_total: AtomicU64,
    pub requests_failed: AtomicU64,
    pub requests_cancelled: AtomicU64,
    pub plugin_unavailable: AtomicU64,
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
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
}

/// Render the exposition format. Values are integers; no labels carry user data,
/// so a scrape can never leak a label, key, prompt or upstream body.
pub fn render(metrics: &Metrics, sources: usize, enabled: usize) -> String {
    let mut out = String::with_capacity(1024);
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
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // Every metric line is `name value` with no label block.
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            assert!(!line.contains('{'), "unexpected label in {line}");
        }
    }
}
