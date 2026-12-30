//! Per-`(connection, model)` admission: an optional concurrency bound plus a
//! bounded, time-limited queue in front of it.
//!
//! The default is "no bound", and that default is what keeps this layer
//! behaviour-neutral: with `GATEWAY_MAX_IN_FLIGHT=0` nothing waits, nothing is
//! rejected, and the only effect is a number in the metrics document. An
//! operator who wants a ceiling sets a number and gets a queue with a finite
//! depth and a finite wait, so a burst degrades into *some* 429s instead of
//! unbounded upstream concurrency.
//!
//! Waiters park on a [`tokio::sync::Semaphore`] rather than a condvar or a bare
//! `Notify`: its permit future is `Send`, so `acquire` can be awaited straight
//! from the request path without blocking a runtime worker, and dropping a
//! permit wakes exactly one waiter with no extra bookkeeping.
//!
//! Configuration is read through a lookup so the rules can be tested without
//! touching the process environment: [`LaneSettings::from_lookup`] is a pure
//! function of a `name -> Option<String>` closure, and only the real gateway
//! passes `std::env::var` into it.
use crate::ApiError;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// How many upstream calls one lane may run at once. `0` means unbounded.
pub const DEFAULT_MAX_IN_FLIGHT: usize = 0;
/// How many callers may wait for one lane. Only meaningful when the lane is bounded.
pub const DEFAULT_QUEUE_LIMIT: usize = 32;
/// How long a waiting caller is prepared to wait before it is refused.
pub const DEFAULT_QUEUE_WAIT_MS: u64 = 10_000;

/// A sanity cap so a typo cannot make the gateway queue forever.
const MAX_IN_FLIGHT_CAP: usize = 1_000_000;
const QUEUE_LIMIT_CAP: usize = 100_000;
const QUEUE_WAIT_CAP_MS: u64 = 600_000;

/// The admission rules, as data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneSettings {
    /// `0` = unbounded.
    pub max_in_flight: usize,
    pub queue_limit: usize,
    pub queue_wait: Duration,
}

impl Default for LaneSettings {
    fn default() -> Self {
        Self {
            max_in_flight: DEFAULT_MAX_IN_FLIGHT,
            queue_limit: DEFAULT_QUEUE_LIMIT,
            queue_wait: Duration::from_millis(DEFAULT_QUEUE_WAIT_MS),
        }
    }
}

impl LaneSettings {
    /// Read the settings from any lookup: the process environment in production,
    /// a map in tests.
    ///
    /// A value that does not parse is not an error: the gateway keeps the
    /// documented default and says so on stderr, because refusing to start over a
    /// typo in a soft limit would be a worse trade than running unbounded.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let mut settings = Self::default();
        settings.max_in_flight = parse(&lookup, "GATEWAY_MAX_IN_FLIGHT", MAX_IN_FLIGHT_CAP)
            .unwrap_or(DEFAULT_MAX_IN_FLIGHT);
        settings.queue_limit = parse(&lookup, "GATEWAY_QUEUE_LIMIT", QUEUE_LIMIT_CAP)
            .unwrap_or(DEFAULT_QUEUE_LIMIT);
        settings.queue_wait = Duration::from_millis(
            parse(&lookup, "GATEWAY_QUEUE_WAIT_MS", QUEUE_WAIT_CAP_MS as usize)
                .unwrap_or(DEFAULT_QUEUE_WAIT_MS as usize) as u64,
        );
        settings
    }

    /// The settings the running gateway uses.
    pub fn from_env() -> Self {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Whether this configuration can ever make a caller wait.
    pub fn is_bounded(&self) -> bool {
        self.max_in_flight > 0
    }
}

fn parse<F>(lookup: F, name: &str, cap: usize) -> Option<usize>
where
    F: Fn(&str) -> Option<String>,
{
    let raw = lookup(name)?;
    match raw.trim().parse::<usize>() {
        Ok(value) => Some(value.min(cap)),
        Err(_) => {
            eprintln!("lane_setting_invalid name={name} value={raw} default_kept=true");
            None
        }
    }
}

/// The waiting side of one lane: slots live in the semaphore, and only the queue
/// depth is tracked here, only while callers are actually waiting.
#[derive(Debug, Default)]
struct LaneState {
    queued: usize,
}

struct Lane {
    /// `max_in_flight` permits in bounded mode; an unbounded lane never touches it.
    slots: Arc<Semaphore>,
    state: Mutex<LaneState>,
}

/// One admitted call. Dropping it gives the permit back to the lane, which wakes
/// a waiter — an early return, a cancelled future and a dropped response all take
/// this path, so nothing else has to remember to release.
pub struct LanePermit {
    lane: Arc<Lane>,
    /// `None` for an unbounded lane: the permit holds no slot.
    slot: Option<OwnedSemaphorePermit>,
}

impl std::fmt::Debug for LanePermit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanePermit")
            .field("counted", &self.slot.is_some())
            .finish()
    }
}

/// Keeps the queue depth honest on every exit, including cancellation: a caller
/// whose future is dropped while waiting must not leave a phantom queue place.
struct QueuedGuard {
    lane: Arc<Lane>,
}

impl Drop for QueuedGuard {
    fn drop(&mut self) {
        let mut state = self.lane.state.lock().unwrap_or_else(|e| e.into_inner());
        state.queued = state.queued.saturating_sub(1);
    }
}

/// Every lane the process has seen.
///
/// Lanes are created on first use and kept: a lane is a semaphore and a counter,
/// and recreating one per request would forget how many calls are running
/// against it.
pub struct LaneRegistry {
    settings: LaneSettings,
    lanes: Mutex<HashMap<(String, String), Arc<Lane>>>,
    rejected: AtomicU64,
}

impl Default for LaneRegistry {
    /// Defaults to unbounded **without reading the environment**, so a test or a
    /// library user that builds a context never depends on ambient variables.
    /// The running gateway asks for [`LaneRegistry::from_env`] explicitly.
    fn default() -> Self {
        Self::unbounded()
    }
}

impl std::fmt::Debug for LaneRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaneRegistry")
            .field("settings", &self.settings)
            .finish()
    }
}

impl LaneRegistry {
    /// A registry with explicit rules.
    pub fn new(settings: LaneSettings) -> Self {
        Self {
            settings,
            lanes: Mutex::new(HashMap::new()),
            rejected: AtomicU64::new(0),
        }
    }

    /// The registry the running gateway uses, read from the environment once.
    pub fn from_env() -> Self {
        Self::new(LaneSettings::from_env())
    }

    pub fn settings(&self) -> LaneSettings {
        self.settings
    }

    /// A registry that never bounds anything: the default, and what a test that
    /// does not care about admission should use.
    pub fn unbounded() -> Self {
        Self::new(LaneSettings::default())
    }

    fn lane(&self, connection: &str, model: &str) -> Arc<Lane> {
        let key = (connection.to_owned(), model.to_owned());
        let mut lanes = self.lanes.lock().unwrap_or_else(|e| e.into_inner());
        lanes
            .entry(key)
            .or_insert_with(|| {
                Arc::new(Lane {
                    slots: Arc::new(Semaphore::new(self.settings.max_in_flight)),
                    state: Mutex::new(LaneState::default()),
                })
            })
            .clone()
    }

    /// Admit one upstream call, waiting if the lane is saturated.
    ///
    /// `limit == 0` admits immediately and counts nothing, which is exactly the
    /// behaviour the gateway had before this layer existed.
    pub async fn acquire(&self, connection: &str, model: &str) -> Result<LanePermit, ApiError> {
        let lane = self.lane(connection, model);
        if self.settings.max_in_flight == 0 {
            return Ok(LanePermit { lane, slot: None });
        }
        // A free slot is the common path and never queues.
        if let Ok(slot) = lane.slots.clone().try_acquire_owned() {
            return Ok(LanePermit {
                lane,
                slot: Some(slot),
            });
        }
        // Saturated: take a place in the queue, but only if there is room.
        {
            let mut state = lane.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.queued >= self.settings.queue_limit {
                drop(state);
                self.rejected.fetch_add(1, Ordering::Relaxed);
                return Err(ApiError::new(429, "UPSTREAM_CONCURRENCY_EXHAUSTED"));
            }
            state.queued += 1;
        }
        let _queued = QueuedGuard {
            lane: lane.clone(),
        };
        match tokio::time::timeout(self.settings.queue_wait, lane.slots.clone().acquire_owned()).await
        {
            Ok(Ok(slot)) => Ok(LanePermit {
                lane,
                slot: Some(slot),
            }),
            // A closed semaphore cannot happen (lanes outlive every caller), but
            // treating it as an expired wait keeps the failure honest.
            Ok(Err(_)) | Err(_) => {
                self.rejected.fetch_add(1, Ordering::Relaxed);
                Err(ApiError::new(429, "UPSTREAM_QUEUE_TIMEOUT"))
            }
        }
    }

    /// Calls running in one lane right now.
    pub fn in_flight(&self, connection: &str, model: &str) -> usize {
        let limit = self.settings.max_in_flight;
        self.lanes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(connection.to_owned(), model.to_owned()))
            .map(|lane| limit.saturating_sub(lane.slots.available_permits()))
            .unwrap_or(0)
    }

    /// Callers waiting in one lane right now.
    pub fn queued(&self, connection: &str, model: &str) -> usize {
        self.lanes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(connection.to_owned(), model.to_owned()))
            .and_then(|lane| lane.state.lock().ok().map(|state| state.queued))
            .unwrap_or(0)
    }

    /// Calls running across every lane.
    pub fn total_in_flight(&self) -> usize {
        let limit = self.settings.max_in_flight;
        if limit == 0 {
            return 0;
        }
        self.lanes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|lane| limit.saturating_sub(lane.slots.available_permits()))
            .sum()
    }

    /// Callers waiting across every lane.
    pub fn total_queued(&self) -> usize {
        self.lanes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter_map(|lane| lane.state.lock().ok().map(|state| state.queued))
            .sum()
    }

    /// Refusals (queue full or wait expired) since start.
    pub fn rejected(&self) -> u64 {
        self.rejected.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(limit: usize, queue: usize, wait_ms: u64) -> LaneSettings {
        LaneSettings {
            max_in_flight: limit,
            queue_limit: queue,
            queue_wait: Duration::from_millis(wait_ms),
        }
    }

    async fn wait_until_queued(lanes: &LaneRegistry, connection: &str, model: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while lanes.queued(connection, model) == 0 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    #[tokio::test]
    async fn settings_fall_back_to_defaults_for_missing_or_invalid_values() {
        let missing = LaneSettings::from_lookup(|_| None);
        assert_eq!(missing, LaneSettings::default());
        assert_eq!(missing.max_in_flight, 0, "unbounded by default");
        assert!(!missing.is_bounded());

        let invalid = LaneSettings::from_lookup(|name| match name {
            "GATEWAY_MAX_IN_FLIGHT" => Some("four".into()),
            "GATEWAY_QUEUE_LIMIT" => Some("-1".into()),
            "GATEWAY_QUEUE_WAIT_MS" => Some(String::new()),
            _ => None,
        });
        assert_eq!(invalid, LaneSettings::default());

        let read = LaneSettings::from_lookup(|name| match name {
            "GATEWAY_MAX_IN_FLIGHT" => Some(" 2 ".into()),
            "GATEWAY_QUEUE_LIMIT" => Some("7".into()),
            "GATEWAY_QUEUE_WAIT_MS" => Some("250".into()),
            _ => None,
        });
        assert_eq!(read.max_in_flight, 2);
        assert_eq!(read.queue_limit, 7);
        assert_eq!(read.queue_wait, Duration::from_millis(250));
    }

    #[tokio::test]
    async fn settings_are_capped_rather_than_trusted() {
        let read = LaneSettings::from_lookup(|name| match name {
            "GATEWAY_MAX_IN_FLIGHT" => Some("999999999".into()),
            "GATEWAY_QUEUE_LIMIT" => Some("999999999".into()),
            "GATEWAY_QUEUE_WAIT_MS" => Some("999999999".into()),
            _ => None,
        });
        assert_eq!(read.max_in_flight, MAX_IN_FLIGHT_CAP);
        assert_eq!(read.queue_limit, QUEUE_LIMIT_CAP);
        assert_eq!(read.queue_wait, Duration::from_millis(QUEUE_WAIT_CAP_MS));
    }

    /// The default constructor must not depend on the ambient environment: a
    /// test process with `GATEWAY_MAX_IN_FLIGHT` set would otherwise change every
    /// other test's behaviour.
    #[tokio::test]
    async fn the_default_registry_is_unbounded() {
        let lanes = LaneRegistry::default();
        assert_eq!(lanes.settings().max_in_flight, 0);
        assert!(!lanes.settings().is_bounded());
    }

    #[tokio::test]
    async fn unbounded_admits_every_caller_without_counting() {
        let lanes = LaneRegistry::new(settings(0, 0, 0));
        let mut permits = Vec::new();
        for _ in 0..8 {
            permits.push(lanes.acquire("pc", "m").await.unwrap());
        }
        assert_eq!(lanes.in_flight("pc", "m"), 0, "unbounded counts nothing");
        assert_eq!(lanes.total_in_flight(), 0);
        drop(permits);
        assert_eq!(lanes.rejected(), 0);
    }

    #[tokio::test]
    async fn a_bounded_lane_admits_one_and_queues_the_next() {
        let lanes = Arc::new(LaneRegistry::new(settings(1, 1, 500)));
        let first = lanes.acquire("pc", "m").await.unwrap();
        assert_eq!(lanes.in_flight("pc", "m"), 1);

        let waiter = {
            let lanes = lanes.clone();
            tokio::spawn(async move { lanes.acquire("pc", "m").await })
        };
        wait_until_queued(&lanes, "pc", "m").await;
        assert_eq!(lanes.queued("pc", "m"), 1, "second caller should be queued");
        assert_eq!(lanes.in_flight("pc", "m"), 1);

        drop(first);
        let second = waiter.await.expect("waiter panicked").expect("admitted");
        assert_eq!(lanes.in_flight("pc", "m"), 1, "the waiter took the slot");
        drop(second);
        assert_eq!(lanes.in_flight("pc", "m"), 0);
        assert_eq!(lanes.queued("pc", "m"), 0);
    }

    #[tokio::test]
    async fn a_full_queue_is_refused_immediately() {
        let lanes = LaneRegistry::new(settings(1, 0, 10_000));
        let _first = lanes.acquire("pc", "m").await.unwrap();
        let error = lanes
            .acquire("pc", "m")
            .await
            .expect_err("queue has no room");
        assert_eq!(error.status.as_u16(), 429);
        assert_eq!(error.body.error.code, "UPSTREAM_CONCURRENCY_EXHAUSTED");
        assert_eq!(lanes.rejected(), 1);
        assert_eq!(lanes.queued("pc", "m"), 0, "a refusal is not a waiter");
    }

    #[tokio::test]
    async fn a_wait_that_expires_reports_the_queue_timeout() {
        let lanes = LaneRegistry::new(settings(1, 4, 20));
        let _first = lanes.acquire("pc", "m").await.unwrap();
        let started = tokio::time::Instant::now();
        let error = lanes
            .acquire("pc", "m")
            .await
            .expect_err("no slot is coming");
        assert_eq!(error.body.error.code, "UPSTREAM_QUEUE_TIMEOUT");
        assert!(started.elapsed() >= Duration::from_millis(15));
        assert_eq!(lanes.queued("pc", "m"), 0, "the waiter gave its place back");
    }

    #[tokio::test]
    async fn a_dropped_permit_returns_the_slot_to_the_next_caller() {
        let lanes = Arc::new(LaneRegistry::new(settings(1, 2, 2_000)));
        let first = lanes.acquire("pc", "m").await.unwrap();
        let waiter = {
            let lanes = lanes.clone();
            tokio::spawn(async move { lanes.acquire("pc", "m").await })
        };
        wait_until_queued(&lanes, "pc", "m").await;
        // Cancelling the first call is what a client disconnect looks like; the
        // slot must come back to the waiter rather than leak.
        drop(first);
        let second = waiter.await.expect("waiter panicked");
        assert!(second.is_ok(), "the freed slot reached the waiter");
        assert_eq!(lanes.in_flight("pc", "m"), 1);
        drop(second);
        assert_eq!(lanes.in_flight("pc", "m"), 0);
        assert_eq!(lanes.queued("pc", "m"), 0);
    }

    #[tokio::test]
    async fn lanes_are_independent_per_connection_and_model() {
        let lanes = LaneRegistry::new(settings(1, 0, 10));
        let a = lanes.acquire("pc_a", "m").await.unwrap();
        // A different member has its own slot, so it is admitted, not refused.
        let b = lanes
            .acquire("pc_b", "m")
            .await
            .expect("another lane is free");
        assert_eq!(lanes.in_flight("pc_a", "m"), 1);
        assert_eq!(lanes.in_flight("pc_b", "m"), 1);
        assert_eq!(lanes.total_in_flight(), 2);
        drop(b);
        drop(a);
        assert_eq!(lanes.total_in_flight(), 0);
    }

    /// The point of awaiting instead of blocking: a saturated lane parks its
    /// waiter without holding a runtime thread, so other lanes keep flowing. On a
    /// single worker this can only pass if the wait yields.
    #[tokio::test(flavor = "current_thread")]
    async fn a_waiting_lane_does_not_stall_other_lanes() {
        let lanes = Arc::new(LaneRegistry::new(settings(1, 4, 5_000)));
        let held = lanes.acquire("pc_busy", "m").await.unwrap();

        let parked = {
            let lanes = lanes.clone();
            tokio::spawn(async move { lanes.acquire("pc_busy", "m").await })
        };
        wait_until_queued(&lanes, "pc_busy", "m").await;
        assert_eq!(lanes.queued("pc_busy", "m"), 1);

        let other = tokio::time::timeout(
            Duration::from_millis(500),
            lanes.acquire("pc_other", "m"),
        )
        .await
        .expect("another lane must be admitted while one lane waits")
        .expect("another lane has its own slot");
        drop(other);

        parked.abort();
        let _ = parked.await;
        drop(held);
        assert_eq!(lanes.total_queued(), 0, "an aborted waiter leaves no place");
    }
}
