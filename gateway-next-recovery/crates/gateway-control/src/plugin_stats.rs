//! What each installed package's hooks and strategies have done since this
//! process started.
//!
//! Magpie's Plugins page shows, per middleware, "how many calls it had, the
//! average time each took and how many failed, with the last error". This is the
//! same idea, kept in memory: it describes this process, not history, and a
//! restart clears it. Persisting it would make a slow package look healthy after
//! a restart that hid the evidence, so the contract says "since start" instead.
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Default, Clone)]
pub struct Activity {
    /// `onRequest` invocations.
    pub requests: u64,
    pub request_failures: u64,
    /// `onResponse` notifications.
    pub responses: u64,
    /// `onSignIn` notifications.
    pub signins: u64,
    /// Routing-strategy decisions.
    pub strategies: u64,
    pub strategy_failures: u64,
    /// Gateway middleware's `onRequest` (in-process, on QuickJS).
    pub middleware: u64,
    pub middleware_failures: u64,
    /// Middleware `onEvent` calls: one per streamed event, so they are counted
    /// apart from request-level hooks.
    pub middleware_events: u64,
    pub middleware_event_failures: u64,
    /// Sum over the calls that were timed (hooks and decisions).
    pub total_ms: u64,
    pub timed_calls: u64,
    pub last_error: Option<String>,
    pub last_at: u64,
}

impl Activity {
    pub fn average_ms(&self) -> u64 {
        self.total_ms.checked_div(self.timed_calls).unwrap_or(0)
    }

    /// True when nothing has run yet: the console then shows no line at all
    /// rather than a row of zeros.
    pub fn is_idle(&self) -> bool {
        self.requests == 0
            && self.responses == 0
            && self.signins == 0
            && self.strategies == 0
            && self.middleware == 0
            && self.middleware_events == 0
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Call {
    Request,
    Response,
    SignIn,
    Strategy,
    Middleware,
    Event,
}

fn registry() -> &'static Mutex<HashMap<String, Activity>> {
    static STATS: std::sync::OnceLock<Mutex<HashMap<String, Activity>>> =
        std::sync::OnceLock::new();
    STATS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// The registry key: gateway instance + installed package id.
///
/// The instance is part of the key because one process can host several
/// gateways (tests do), and one instance's counters must not appear in another's
/// Plugins page — or let its own assertions pass on someone else's traffic.
pub(crate) fn scoped(state: &crate::GatewayContext, package: &str) -> String {
    let instance = state
        .data_dir
        .as_deref()
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|| "default".into());
    format!("{instance}\u{0}{package}")
}

/// Record one invocation. `error` is a bounded message (the caller already
/// truncates); `None` means the call succeeded.
pub(crate) fn record(key: &str, call: Call, elapsed_ms: u64, error: Option<&str>) {
    let mut stats = registry().lock().unwrap_or_else(PoisonError::into_inner);
    let entry = stats.entry(key.to_owned()).or_default();
    match call {
        Call::Request => {
            entry.requests += 1;
            entry.total_ms += elapsed_ms;
            entry.timed_calls += 1;
            if error.is_some() {
                entry.request_failures += 1;
            }
        }
        Call::Response => entry.responses += 1,
        Call::SignIn => entry.signins += 1,
        Call::Strategy => {
            entry.strategies += 1;
            entry.total_ms += elapsed_ms;
            entry.timed_calls += 1;
            if error.is_some() {
                entry.strategy_failures += 1;
            }
        }
        Call::Middleware => {
            entry.middleware += 1;
            entry.total_ms += elapsed_ms;
            entry.timed_calls += 1;
            if error.is_some() {
                entry.middleware_failures += 1;
            }
        }
        Call::Event => {
            entry.middleware_events += 1;
            entry.total_ms += elapsed_ms;
            entry.timed_calls += 1;
            if error.is_some() {
                entry.middleware_event_failures += 1;
            }
        }
    }
    entry.last_at = now_ms();
    if let Some(error) = error {
        // Bounded like every other stored message; the last failure is what an
        // operator acts on, so it must fit in a list row.
        entry.last_error = Some(error.chars().take(200).collect());
    }
}

/// One package's counters, if it has run anything.
pub(crate) fn activity(state: &crate::GatewayContext, package: &str) -> Option<Activity> {
    registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&scoped(state, package))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_split_by_call_kind_and_average_only_over_timed_ones() {
        let key = format!("test-{}", std::process::id());
        record(&key, Call::Request, 4, None);
        record(&key, Call::Request, 6, Some("HOOK_TIMEOUT"));
        record(&key, Call::Response, 0, None);
        record(&key, Call::SignIn, 0, None);
        record(&key, Call::Strategy, 2, None);
        let snapshot = registry()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let entry = snapshot.get(&key).expect("recorded");
        assert_eq!(entry.requests, 2);
        assert_eq!(entry.request_failures, 1);
        assert_eq!(entry.responses, 1);
        assert_eq!(entry.signins, 1);
        assert_eq!(entry.strategies, 1);
        // Notifications are not timed, so they must not drag the average down.
        assert_eq!(entry.average_ms(), 4);
        assert_eq!(entry.last_error.as_deref(), Some("HOOK_TIMEOUT"));
        assert!(!entry.is_idle());
    }

    #[test]
    fn an_untouched_package_is_idle_and_has_no_average() {
        let idle = Activity::default();
        assert!(idle.is_idle());
        assert_eq!(idle.average_ms(), 0);
        assert!(idle.last_error.is_none());
    }
}
