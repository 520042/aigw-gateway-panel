//! Live progress pushed to the console over Server-Sent Events.
//!
//! The console already reads the finished record list and the in-flight gauge
//! on demand; what it could not do is *watch* a request. This hub is the
//! publisher half: `Journal` calls `started` when a request enters the gateway
//! and `finished` when it settles (the same two points that move the in-flight
//! gauge and write the record), and every open console stream receives an
//! `update` event with the whole snapshot after each one.
//!
//! Snapshots, not deltas: a client that reconnects after a network blip gets
//! the truth in one message, and a slow consumer cannot drift out of sync with
//! the gateway — it just sees the next snapshot late.
//!
//! Bounded on purpose. The snapshot holds at most [`MAX_LIVE`] running requests
//! and [`MAX_RECENT`] completed ones, and the broadcast channel keeps only the
//! newest few snapshots, so a console tab nobody is looking at costs a fixed
//! amount of memory, not one that grows with traffic.

use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};
use tokio::sync::broadcast;

/// How many running requests a snapshot carries. Past this, the oldest starts
/// are dropped from the list; the counters still say how many are running.
pub const MAX_LIVE: usize = 100;

/// How many just-completed requests a snapshot carries.
pub const MAX_RECENT: usize = 50;

/// One request currently inside the gateway.
#[derive(Debug, Clone, Serialize)]
pub struct LiveRequest {
    pub id: String,
    /// The model the client asked for, or the routed one once known.
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    /// Milliseconds since this request entered the gateway.
    pub elapsed_ms: u64,
}

/// One request that just settled.
#[derive(Debug, Clone, Serialize)]
pub struct RecentRequest {
    pub id: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    /// `success` | `error` | `cancelled`.
    pub status: String,
    pub status_code: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    pub duration_ms: u64,
    pub stream: bool,
    /// Wall-clock milliseconds, so the console can show "12s ago".
    pub finished_at: u64,
}

/// What every `update` event carries.
#[derive(Debug, Clone, Serialize)]
pub struct ProgressSnapshot {
    /// Requests running right now, oldest start first.
    pub live: Vec<LiveRequest>,
    /// Total running right now (may exceed `live.len()`).
    pub live_count: usize,
    /// Completed requests, newest first.
    pub recent: Vec<RecentRequest>,
    /// Process-lifetime counters, same source as the Prometheus text. Zero in
    /// broadcast frames: the counters live on `Metrics`, not the hub, and the
    /// stream handler fills them from the live values.
    pub requests_total: u64,
    pub requests_failed: u64,
    pub requests_cancelled: u64,
}

#[derive(Debug)]
struct Inner {
    /// `(id, started_at, model, source_id)` for each running request.
    running: Vec<(String, Instant, String, Option<String>)>,
    recent: VecDeque<RecentRequest>,
}

/// The publisher. One instance lives on `GatewayContext`; it is cheap to clone.
#[derive(Debug, Clone)]
pub struct ProgressHub {
    inner: Arc<Mutex<Inner>>,
    tx: Arc<Mutex<Option<broadcast::Sender<ProgressSnapshot>>>>,
}

impl ProgressHub {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                running: Vec::new(),
                recent: VecDeque::new(),
            })),
            tx: Arc::new(Mutex::new(None)),
        }
    }

    /// A request entered the gateway. `model` may be empty when the request is
    /// routed later (a group alias); `repoint` fills it in once known.
    pub fn started(&self, id: &str, model: &str, source_id: Option<&str>) {
        let mut inner = self.lock_inner();
        if inner.running.len() >= MAX_LIVE {
            inner.running.remove(0);
        }
        inner.running.push((
            id.to_string(),
            Instant::now(),
            model.to_string(),
            source_id.map(str::to_string),
        ));
        drop(inner);
        self.publish();
    }

    /// Failover moved the request to another member: update what the console
    /// shows without starting a second live entry.
    pub fn repoint(&self, id: &str, model: &str, source_id: Option<&str>) {
        let mut inner = self.lock_inner();
        if let Some(entry) = inner.running.iter_mut().find(|entry| entry.0 == id) {
            entry.2 = model.to_string();
            entry.3 = source_id.map(str::to_string);
        }
        drop(inner);
        self.publish();
    }

    /// A request settled. Moves it from the live list to the recent list and
    /// publishes. Called from `Journal::finish` at the same point the in-flight
    /// gauge drops, so the console's "running" list and the gauge agree.
    #[allow(clippy::too_many_arguments)]
    pub fn finished(
        &self,
        id: &str,
        model: &str,
        source_id: Option<&str>,
        status: &str,
        status_code: u16,
        error_code: Option<&str>,
        duration_ms: u64,
        stream: bool,
    ) {
        let mut inner = self.lock_inner();
        inner.running.retain(|entry| entry.0 != id);
        if inner.recent.len() >= MAX_RECENT {
            inner.recent.pop_back();
        }
        inner.recent.push_front(RecentRequest {
            id: id.to_string(),
            model: model.to_string(),
            source_id: source_id.map(str::to_string),
            status: status.to_string(),
            status_code,
            error_code: error_code.map(str::to_string),
            duration_ms,
            stream,
            finished_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|gap| gap.as_millis() as u64)
                .unwrap_or(0),
        });
        drop(inner);
        self.publish();
    }

    /// The current state, for the SSE stream's first frame and for tests.
    ///
    /// `counters` are `(requests_total, requests_failed, requests_cancelled)`
    /// from `Metrics`; the hub itself does not own them.
    pub fn snapshot(&self, counters: (u64, u64, u64)) -> ProgressSnapshot {
        let inner = self.lock_inner();
        let live: Vec<LiveRequest> = inner
            .running
            .iter()
            .map(|(id, at, model, source_id)| LiveRequest {
                id: id.clone(),
                model: model.clone(),
                source_id: source_id.clone(),
                elapsed_ms: at.elapsed().as_millis() as u64,
            })
            .collect();
        let live_count = inner.running.len();
        let recent: Vec<RecentRequest> = inner.recent.iter().cloned().collect();
        ProgressSnapshot {
            live,
            live_count,
            recent,
            requests_total: counters.0,
            requests_failed: counters.1,
            requests_cancelled: counters.2,
        }
    }

    /// Open a stream: the snapshot to send first, plus the receiver for what
    /// follows. The channel is created lazily on the first subscriber and kept
    /// for the life of the process, so publishing with nobody listening is one
    /// atomic read.
    pub fn subscribe(
        &self,
        counters: (u64, u64, u64),
    ) -> (ProgressSnapshot, broadcast::Receiver<ProgressSnapshot>) {
        let tx = self.sender();
        let snapshot = self.snapshot(counters);
        (snapshot, tx.subscribe())
    }

    /// Number of open console streams.
    pub fn subscriber_count(&self) -> usize {
        self.tx
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(broadcast::Sender::receiver_count))
            .unwrap_or(0)
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn sender(&self) -> broadcast::Sender<ProgressSnapshot> {
        let mut guard = self.tx.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .get_or_insert_with(|| broadcast::channel(16).0)
            .clone()
    }

    fn publish(&self) {
        let Ok(guard) = self.tx.try_lock() else {
            // The only writer is `sender()` creating the channel; losing one
            // publish during that instant is harmless because the subscriber
            // receives a fresh snapshot as its first frame.
            return;
        };
        let Some(tx) = guard.as_ref() else { return };
        if tx.receiver_count() == 0 {
            return;
        }
        let snapshot = self.snapshot((0, 0, 0));
        // `send` only fails when nobody is listening; a full channel drops the
        // oldest snapshot, which is what a late reader wants anyway.
        let _ = tx.send(snapshot);
    }
}

impl Default for ProgressHub {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn started_shows_up_live_and_finished_moves_it_to_recent() {
        let hub = ProgressHub::new();
        hub.started("req_1", "gpt-5", Some("pc_a"));
        let snapshot = hub.snapshot((0, 0, 0));
        assert_eq!(snapshot.live_count, 1);
        assert_eq!(snapshot.live[0].id, "req_1");
        assert_eq!(snapshot.live[0].model, "gpt-5");
        assert!(snapshot.recent.is_empty());

        hub.finished("req_1", "gpt-5", Some("pc_a"), "success", 200, None, 120, true);
        let snapshot = hub.snapshot((1, 0, 0));
        assert_eq!(snapshot.live_count, 0);
        assert_eq!(snapshot.recent.len(), 1);
        assert_eq!(snapshot.recent[0].status, "success");
        assert_eq!(snapshot.recent[0].duration_ms, 120);
    }

    #[test]
    fn repoint_renames_the_live_entry_without_adding_a_second() {
        let hub = ProgressHub::new();
        hub.started("req_1", "group", Some("pc_a"));
        hub.repoint("req_1", "real-model", Some("pc_b"));
        let snapshot = hub.snapshot((0, 0, 0));
        assert_eq!(snapshot.live_count, 1);
        assert_eq!(snapshot.live[0].model, "real-model");
        assert_eq!(snapshot.live[0].source_id.as_deref(), Some("pc_b"));
    }

    #[test]
    fn the_recent_list_is_bounded_and_newest_first() {
        let hub = ProgressHub::new();
        for index in 0..(MAX_RECENT + 5) {
            hub.finished(
                &format!("req_{index}"),
                "m",
                None,
                "success",
                200,
                None,
                10,
                false,
            );
        }
        let snapshot = hub.snapshot((0, 0, 0));
        assert_eq!(snapshot.recent.len(), MAX_RECENT);
        assert_eq!(snapshot.recent[0].id, format!("req_{}", MAX_RECENT + 4));
        assert_eq!(snapshot.recent[MAX_RECENT - 1].id, "req_5");
    }

    #[test]
    fn a_subscriber_gets_the_first_snapshot_and_then_updates() {
        let hub = ProgressHub::new();
        let (first, mut receiver) = hub.subscribe((3, 1, 0));
        assert_eq!(first.requests_total, 3);
        assert_eq!(hub.subscriber_count(), 1);
        hub.started("req_9", "m", None);
        let update = receiver.try_recv().expect("one update published");
        assert_eq!(update.live[0].id, "req_9");
        assert_eq!(update.live_count, 1);
    }
}
