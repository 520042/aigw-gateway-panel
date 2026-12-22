//! Allowance readings: what the vendor says an account has left, and when it
//! goes away.
//!
//! The reading itself comes from the package's own `auth.usage` hook, which is
//! already executable through the isolated Node host. This module is the one
//! place that decides what a window *means*; the routing strategies consume the
//! normalised answer and never parse the vendor's JSON themselves.
//!
//! Three rules are copied from magpie, and they are not cosmetic:
//!
//! 1. **A window marked `aside` does not take part in routing.** Kiro reports a
//!    spent month and a live trial; the month is set aside so the account is not
//!    benched for a window the vendor already moves past.
//! 2. **A window marked `credits` does not count as spent when full.** The
//!    account goes on spending credits past it, so benching it would waste them.
//! 3. **A balance is only comparable within one unit.** Two wallets in different
//!    units are never weighed against each other; that comparison is meaningless
//!    and would order accounts by an exchange rate nobody gave us.
//!
//! And one rule is ours: **an account with no reading is unknown, not empty.**
//! A connection whose package cannot report usage is not "out of quota" and not
//! "full" — it is a fact we do not have, and the strategies place it in its own
//! band rather than pretending either way.

use gateway_domain::{now_ms, ProviderConnection};
use serde_json::Value;

/// One window as the package reported it, after normalisation.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub name: String,
    /// 0..=100. `None` when the vendor gave no share and no count to derive one.
    pub used_percent: Option<f64>,
    pub unit: Option<String>,
    /// When the window renews, in epoch milliseconds.
    pub resets_at: Option<u64>,
    /// When a prepaid batch lapses, in epoch milliseconds. Earlier than the
    /// reset when the vendor hands out dated credits.
    pub runs_out_at: Option<u64>,
    /// Wallet balance, for a window that is a balance rather than a share.
    pub balance: Option<f64>,
    /// Kept out of routing (the vendor's own "this window does not gate you").
    pub aside: bool,
    /// Full does not stop the account: it goes on spending credits.
    pub credits: bool,
    /// The vendor's own rendering, shown verbatim in the console.
    pub display: Option<String>,
}

impl Window {
    /// Share left in this window, 0..=1, when the vendor told us enough.
    fn left(&self) -> Option<f64> {
        self.used_percent
            .map(|used| (1.0 - used / 100.0).clamp(0.0, 1.0))
    }

    /// Whether this window gates routing at all.
    fn counts(&self) -> bool {
        !self.aside
    }

    /// The soonest moment this window's allowance disappears.
    fn expires_at(&self) -> Option<u64> {
        self.runs_out_at.or(self.resets_at)
    }
}

/// A normalised reading for one connection.
#[derive(Debug, Clone, PartialEq)]
pub struct Allowance {
    /// `package`, `borrowed:<package id>`, or `none`.
    pub provenance: String,
    pub plan: Option<String>,
    pub read_at: u64,
    pub windows: Vec<Window>,
    /// Least share left across the windows that count, 0..=1. `None` when the
    /// vendor gave no share for any of them.
    pub left_share: Option<f64>,
    /// Soonest expiry among the windows that still have room.
    pub expires_at: Option<u64>,
    /// Every counting window is used up (and none of them spends credits), or a
    /// wallet is empty.
    pub spent: bool,
    /// Wallet balance with its unit, when the vendor reports a balance.
    pub balance: Option<(f64, String)>,
    /// Buttons the account's usage card may show (`auth.usage`'s `actions`).
    /// They run only on a click, never on a reading.
    pub actions: Vec<Value>,
}

impl Allowance {
    /// A reading that says nothing usable: the connection is unknown to the
    /// strategies, which is different from having nothing left.
    pub fn unknown(provenance: &str, read_at: u64) -> Self {
        Self {
            provenance: provenance.to_owned(),
            plan: None,
            read_at,
            windows: Vec::new(),
            left_share: None,
            expires_at: None,
            spent: false,
            balance: None,
            actions: Vec::new(),
        }
    }

    /// Whether this reading can order the connection at all.
    ///
    /// A reading with no share and no balance tells us nothing about how much is
    /// left; only its `spent` flag would matter, and that flag cannot be set
    /// without a share. So it is treated as unknown rather than as empty.
    pub fn is_known(&self) -> bool {
        self.left_share.is_some() || self.balance.is_some()
    }

    /// Allowance left per hour until the soonest deadline among the windows that
    /// still have room: the share left in that window divided by the hours to
    /// its renewal (or to when its credits lapse, whichever is sooner). `None`
    /// when no window has a usable deadline or no share can be derived, which
    /// the `pace` strategy treats as unknown rather than zero.
    pub fn pace_per_hour(&self, now: u64) -> Option<f64> {
        let window = self
            .windows
            .iter()
            .filter(|window| window.counts() && !window.credits)
            .filter(|window| window.left().is_none_or(|left| left > 0.0))
            .filter_map(|window| window.expires_at().map(|at| (window, at)))
            .min_by_key(|(_, at)| *at)
            .map(|(window, _)| window)?;
        let left = window.left()?;
        let at = window.expires_at()?;
        if at <= now {
            return None;
        }
        let hours = ((at - now) as f64) / 3_600_000.0;
        Some(left / hours)
    }
}

/// Turn the package's `auth.usage` answer into a reading.
///
/// Accepts the shape the host returns — `{"result": {"windows": [...]}}` — and
/// the bare `{"windows": [...]}` for callers that already unwrapped it. Anything
/// else yields an unknown reading rather than an error: a package that answers
/// something unexpected has not told us the account is out of quota.
pub fn parse_usage(value: &Value, provenance: &str, read_at: u64) -> Allowance {
    let root = value
        .get("result")
        .filter(|result| result.is_object())
        .unwrap_or(value);
    let Some(list) = root.get("windows").and_then(Value::as_array) else {
        return Allowance::unknown(provenance, read_at);
    };
    let windows: Vec<Window> = list.iter().filter_map(parse_window).collect();
    if windows.is_empty() {
        return Allowance::unknown(provenance, read_at);
    }
    let plan = root
        .get("plan")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            root.get("until")
                .and_then(Value::as_str)
                .map(|_| String::new())
                .filter(|s| !s.is_empty())
        });
    let balance = windows
        .iter()
        .find(|window| window.balance.is_some() && window.unit.is_some())
        .and_then(|window| window.balance.zip(window.unit.clone()));
    // Only windows that gate routing take part. `aside` windows are displayed
    // but never ordered by.
    let counting: Vec<&Window> = windows.iter().filter(|window| window.counts()).collect();
    let left_share = counting
        .iter()
        .filter_map(|window| window.left())
        .reduce(f64::min);
    // The soonest expiry among windows that still have room. A window already
    // used up has nothing left to spend, so its expiry is not a reason to
    // prefer the account.
    let expires_at = counting
        .iter()
        .filter(|window| window.left().is_none_or(|left| left > 0.0))
        .filter_map(|window| window.expires_at())
        .min();
    // "Spent" means every counting window is used up and none of them is on
    // credits. A single window on credits keeps the account spendable.
    let shares: Vec<f64> = counting.iter().filter_map(|window| window.left()).collect();
    let spent = if shares.is_empty() {
        // A wallet with nothing in it is spent; a window we cannot read is not.
        balance.as_ref().is_some_and(|(amount, _)| *amount <= 0.0)
    } else {
        shares.iter().all(|left| *left <= 0.0) && !counting.iter().any(|window| window.credits)
    };
    Allowance {
        provenance: provenance.to_owned(),
        plan,
        read_at,
        windows,
        left_share,
        expires_at,
        spent,
        balance,
        actions: parse_actions(root),
    }
}

/// Usage-card buttons, bounded exactly as the reference bounds them: an id of
/// lower-case letters, digits, `_` and `-` up to 40, a label up to 40, and an
/// optional confirmation sentence.
fn parse_actions(root: &Value) -> Vec<Value> {
    let Some(list) = root.get("actions").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|raw| {
            let object = raw.as_object()?;
            let id = object.get("id").and_then(Value::as_str)?;
            if id.is_empty()
                || id.len() > 40
                || !id.chars().all(|ch| {
                    ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-'
                })
            {
                return None;
            }
            let label = object.get("label").and_then(Value::as_str)?;
            if label.is_empty() || label.chars().count() > 40 {
                return None;
            }
            let mut action = serde_json::json!({ "id": id, "label": label });
            if let Some(confirm) = object.get("confirm").and_then(Value::as_str) {
                if !confirm.is_empty() {
                    action["confirm"] = Value::String(confirm.chars().take(200).collect());
                }
            }
            Some(action)
        })
        .take(8)
        .collect()
}

fn parse_window(raw: &Value) -> Option<Window> {
    let object = raw.as_object()?;
    let number = |key: &str| object.get(key).and_then(Value::as_f64);
    let text = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let used_percent = number("used").or_else(|| {
        // A window may give a count instead of a share: `amount` of `limit`.
        // Both must be above zero, or the count says nothing (magpie's rule).
        let amount = number("amount")?;
        let limit = number("limit")?;
        (limit > 0.0).then(|| (100.0 * amount / limit).clamp(0.0, 100.0))
    });
    Some(Window {
        name: text("name").unwrap_or_else(|| "window".to_owned()),
        used_percent,
        unit: text("unit"),
        resets_at: epoch_ms(object.get("resetsAt").or_else(|| object.get("resets_at"))),
        runs_out_at: epoch_ms(
            object
                .get("runsOutAt")
                .or_else(|| object.get("runs_out_at")),
        ),
        balance: number("balance"),
        aside: object
            .get("aside")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        credits: object
            .get("credits")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        display: text("display"),
    })
}

/// Accept epoch milliseconds, epoch seconds, or an RFC 3339 instant.
///
/// The host passes the package's value through, and packages differ: qoder sends
/// `resetsAt` as epoch milliseconds, magpie's own JSON contract is documented in
/// milliseconds, and a plugin may hand over the date it read from the vendor.
/// Guessing wrong by 1000x would put an expiry in 1970 or in the year 50000, so
/// each spelling is recognised by magnitude and by shape rather than assumed.
fn epoch_ms(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    if let Some(number) = value.as_f64() {
        let number = number.max(0.0) as u64;
        // Below this, a number is seconds: 1e11 ms is 1973, so anything smaller
        // than the epoch in milliseconds is read as seconds.
        return Some(if number < 100_000_000_000 {
            number.saturating_mul(1000)
        } else {
            number
        });
    }
    let text = value.as_str()?.trim();
    if let Ok(number) = text.parse::<u64>() {
        return Some(if number < 100_000_000_000 {
            number.saturating_mul(1000)
        } else {
            number
        });
    }
    parse_rfc3339_ms(text)
}

/// Minimal RFC 3339 → epoch milliseconds, without pulling in a date crate for
/// one field. Handles `YYYY-MM-DDTHH:MM:SS(.fff)?(Z|±HH:MM)`.
fn parse_rfc3339_ms(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    let number = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let year = number(0, 4)?;
    let month = number(5, 7)?;
    let day = number(8, 10)?;
    let hour = number(11, 13)?;
    let minute = number(14, 16)?;
    let second = number(17, 19)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let tail = &text[19..];
    let tail = tail.strip_prefix('.').map_or(tail, |rest| {
        // Skip the fractional part; its digits do not change the second.
        let end = rest
            .find(|ch: char| !ch.is_ascii_digit())
            .unwrap_or(rest.len());
        &rest[end..]
    });
    let offset_minutes: i64 = if tail.starts_with('Z') || tail.starts_with('z') || tail.is_empty() {
        0
    } else {
        let sign = tail.strip_prefix('+').or_else(|| tail.strip_prefix('-'))?;
        let negative = tail.starts_with('-');
        let (hh, mm) = sign.split_once(':')?;
        let hh = hh.parse::<i64>().ok()?;
        let mm = mm.parse::<i64>().ok()?;
        let minutes = hh * 60 + mm;
        if negative {
            -minutes
        } else {
            minutes
        }
    };
    // Days since the Unix epoch, civil-calendar arithmetic (Howard Hinnant's
    // days_from_civil), so a leap year is handled without a dependency.
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second - offset_minutes * 60;
    u64::try_from(seconds.saturating_mul(1000)).ok()
}

/// Which package can read this connection's allowance, if any.
///
/// A package-backed connection reads through its own package. A first-party
/// connection borrows a package of the same provider when one is installed: the
/// vendor's quota API belongs to the platform, not to the lane the operator
/// happened to configure, and running the package's own hook is the only way to
/// speak it without inventing a protocol here.
fn allowance_package(
    state: &crate::GatewayContext,
    connection: &ProviderConnection,
) -> Option<(Vec<u8>, String, String)> {
    let installed = |name: &str, version: &str| -> Option<(Vec<u8>, String)> {
        let package = crate::packages::execution_package(state, name, version).ok()?;
        let tarball = state
            .store
            .installed_package_tarball(&package.id)
            .ok()
            .flatten()?;
        Some((tarball, package.package))
    };
    if connection.implementation_kind == "package" {
        let name = connection.package_name.clone()?;
        let version = connection.package_version.clone()?;
        let (tarball, _) = installed(&name, &version)?;
        return Some((
            tarball,
            connection.provider_id.clone(),
            "package".to_owned(),
        ));
    }
    // Borrow: any installed, enabled package serving the same provider. Sorted
    // by package name so the choice is stable across restarts instead of
    // following insertion order. Whether the package actually has a usage hook
    // is not guessed from its manifest — the hook is tried, and a package
    // without one answers nothing, which reads as unknown with its reason.
    let mut candidates: Vec<_> = state
        .store
        .installed_packages()
        .ok()?
        .into_iter()
        .filter(|package| package.active)
        .filter(|package| package_providers(package).contains(&connection.provider_id))
        .collect();
    candidates.sort_by(|left, right| left.package.cmp(&right.package));
    for package in candidates {
        let Some((tarball, name)) = installed(&package.package, &package.version) else {
            continue;
        };
        return Some((
            tarball,
            connection.provider_id.clone(),
            format!("borrowed:{name}"),
        ));
    }
    None
}

/// Provider ids a package's stored manifest names. The manifest is the same
/// summary the market list shows; a package that names none cannot be borrowed.
fn package_providers(package: &gateway_storage::packages::InstalledPackage) -> Vec<String> {
    serde_json::from_str::<Value>(&package.manifest)
        .ok()
        .and_then(|manifest| {
            manifest
                .get("provider_ids")
                .and_then(Value::as_array)
                .map(|ids| {
                    ids.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
        })
        .unwrap_or_default()
}

/// Read one connection's allowance through the package that can report it.
///
/// Runs the package's own `auth.usage` hook in the isolated host. `spawn_blocking`
/// because the host is a child process with its own timeout; blocking the async
/// worker for that would stall unrelated requests.
pub(crate) async fn read_connection_allowance(
    state: &crate::GatewayContext,
    connection: &ProviderConnection,
) -> (Allowance, Option<String>) {
    let read_at = now_ms();
    let Some((tarball, provider_id, provenance)) = allowance_package(state, connection) else {
        return (
            Allowance::unknown("none", read_at),
            Some("no package can read this connection's allowance".to_owned()),
        );
    };
    // The same credential shape every other package hook receives. Building it
    // here instead used to mean an `api_key` connection's usage hook was handed
    // an OAuth envelope, and a connection with no stored secret was refused
    // locally before the package ever got a chance to answer.
    let auth = match crate::provider_connections::connection_package_auth(state, connection).await {
        Ok(auth) => auth,
        Err(error) => {
            return (
                Allowance::unknown(&provenance, read_at),
                Some(error.body.error.code.clone()),
            )
        }
    };
    let answer = tokio::task::spawn_blocking(move || {
        crate::provider_host::package_hook(&tarball, &provider_id, &auth, "usage", &Value::Null)
    })
    .await
    .ok()
    .flatten();
    match answer {
        Some(value) => (parse_usage(&value, &provenance, read_at), None),
        None => (
            Allowance::unknown(&provenance, read_at),
            Some("the package's usage hook did not answer".to_owned()),
        ),
    }
}

/// Load the cached readings into the in-process view at startup.
///
/// Called once before the router is served, so the first request already sees
/// what the last run learned instead of treating every member as unknown until
/// the loop's first pass.
pub fn load_cached(state: &crate::GatewayContext) {
    // Also prune here: a machine that was off for a month would otherwise keep
    // a month of points until the loop's first pass, and the console would chart
    // them as if they were current.
    prune_history(state);
    let Ok(readings) = state.store.connection_allowances() else {
        return;
    };
    for reading in readings {
        if let Ok(parsed) = serde_json::from_str::<Value>(&reading.windows) {
            let mut allowance = parse_usage(&parsed, &reading.provenance, reading.read_at);
            allowance.plan = reading.plan.clone();
            state.allowances.put(&reading.connection_id, allowance);
        }
    }
}

/// How often an allowance is re-read.
///
/// Five minutes: a quota window turns in hours, and every read is a Node process
/// plus a vendor request. Anything faster would spend more on reading the quota
/// than the ordering saves.
const REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Refresh every connection that can report an allowance.
///
/// Runs in the background, sequentially, with a per-connection backoff on
/// failure. Sequential on purpose: the host spawns a Node child per read, and
/// firing a dozen at once on a small box would cost more than the reads are
/// worth. A failed read keeps the previous windows and records the reason, so
/// "we could not ask" never turns into "the account is empty".
pub async fn allowance_loop(state: crate::GatewayContext) {
    let mut backoff: std::collections::HashMap<String, (u64, u32)> =
        std::collections::HashMap::new();
    loop {
        tokio::time::sleep(REFRESH_INTERVAL).await;
        // Prune before reading, so the table never grows back to a size the next
        // read would have to walk. A failure here is not fatal: the trend is an
        // aid, and dropping it must not stop the current readings that routing
        // depends on.
        prune_history(&state);
        let Ok(connections) = state.store.provider_connections() else {
            continue;
        };
        for connection in connections {
            if !connection.enabled {
                continue;
            }
            if !can_report(&state, &connection) {
                continue;
            }
            let now = now_ms();
            if let Some((until, _)) = backoff.get(&connection.id) {
                if now < *until {
                    continue;
                }
            }
            let (reading, error) = read_connection_allowance(&state, &connection).await;
            if reading.is_known() || reading.spent {
                store_reading(&state, &connection.id, &reading, error.as_deref());
                backoff.remove(&connection.id);
            } else {
                // Keep the previous windows in the database; only the reason is
                // new. A reading that says nothing is not a reading that says zero.
                if let Some(reason) = &error {
                    let _ = state
                        .store
                        .note_connection_allowance_error(&connection.id, reason);
                }
                let strikes = backoff
                    .get(&connection.id)
                    .map(|(_, strikes)| strikes + 1)
                    .unwrap_or(1);
                let delay = 60_000u64.saturating_mul(1u64 << (strikes - 1).min(4));
                backoff.insert(connection.id.clone(), (now.saturating_add(delay), strikes));
            }
        }
    }
}

/// Whether a package can report this connection's allowance.
fn can_report(state: &crate::GatewayContext, connection: &ProviderConnection) -> bool {
    allowance_package(state, connection).is_some()
}

/// How many hourly points a connection's trend keeps.
///
/// Fourteen days: a full week cycle plus a week of history to compare it with,
/// which is the shortest span that shows "this account is idle at weekends".
/// 336 rows per connection — an hourly upsert, so the write cost is one row, not
/// one per sample.
pub const HISTORY_HOURS: u64 = 14 * 24;

/// The hour a reading belongs to. Kept here so storage never has to guess.
pub fn hour_of(read_at: u64) -> u64 {
    read_at / 3_600_000
}

/// Persist one reading: the in-process cache, the current-value row, and one
/// hourly trend point.
///
/// Shared by the background loop and the console's refresh button. They used to
/// write the cache and the current row in two separate copies, which is how a
/// field came to be present in one path and missing from the other; adding the
/// trend point to both by hand would have made it three copies.
///
/// Only a usable reading reaches here. A read that failed writes no trend point:
/// "we could not ask" drawn as 0% would be a flat line at empty, which is the
/// one claim this module has consistently refused to make.
fn store_reading(
    state: &crate::GatewayContext,
    connection_id: &str,
    reading: &Allowance,
    error: Option<&str>,
) {
    state.allowances.put(connection_id, reading.clone());
    let stored = gateway_storage::allowances::AllowanceReading {
        connection_id: connection_id.to_owned(),
        read_at: reading.read_at,
        provenance: reading.provenance.clone(),
        plan: reading.plan.clone(),
        windows: serde_json::to_string(&serde_json::json!({
            "windows": reading.windows.iter().map(window_json).collect::<Vec<_>>(),
            // Buttons travel with the reading: they are part of what the vendor
            // said about this account, and the console shows them next to it.
            "actions": reading.actions,
        }))
        .unwrap_or_else(|_| "{\"windows\":[],\"actions\":[]}".to_owned()),
        error: error.map(str::to_owned),
    };
    let _ = state.store.save_connection_allowance(&stored);
    let _ = state.store.save_allowance_hour(
        connection_id,
        hour_of(reading.read_at),
        reading.read_at,
        reading.left_share,
        reading.expires_at,
        reading.spent,
        reading.balance.clone(),
    );
}

/// Drop trend points past the retention window.
fn prune_history(state: &crate::GatewayContext) {
    let cutoff = hour_of(now_ms()).saturating_sub(HISTORY_HOURS);
    let _ = state.store.prune_allowance_history(cutoff);
}

/// How fast a connection is spending its allowance, and how long that leaves.
#[derive(Debug, Clone, PartialEq)]
pub struct Burn {
    /// Share consumed per hour, always positive.
    pub rate_per_hour: f64,
    /// Hours until the share reaches zero at that rate.
    pub hours_left: f64,
    /// Hourly points the estimate rests on.
    pub samples: usize,
    /// The hour the current stretch begins at — the last reset, or the oldest
    /// point if the window never turned.
    pub since: u64,
}

/// The fewest hourly points an estimate may rest on.
///
/// Six hours: fewer than that and two adjacent points can produce any slope at
/// all, including one that says a healthy account empties in an hour. An
/// operator acting on a bad number is worse off than one told "not enough
/// history yet".
const MIN_BURN_SAMPLES: usize = 6;

/// Estimate the burn rate from a connection's hourly trend.
///
/// Walking backwards and stopping at the first *drop* is the whole point. The
/// vector is oldest-first, so going back in time the share should only rise —
/// earlier means more left. A point where it falls instead is the one just
/// before a reset: the allowance was nearly exhausted and then jumped back up.
/// Averaging across that jump would report a *negative* burn for the first hours
/// after a reset, which is exactly when an operator looks at the panel. Inside
/// one stretch the share only falls, so a two-point slope is honest and does not
/// invent a curve.
///
/// Points with no share (`None`) are skipped rather than treated as zero. A
/// reset hidden inside an unread gap is therefore not detected; with a
/// five-minute refresh a gap means failed reads, and refusing to estimate for
/// six hours after one would blank the panel exactly when something is wrong.
pub fn burn_estimate(history: &[gateway_storage::allowances::AllowanceHour]) -> Option<Burn> {
    let mut stretch: Vec<&gateway_storage::allowances::AllowanceHour> = Vec::new();
    let mut previous: Option<f64> = None;
    for point in history.iter().rev() {
        let Some(share) = point.left_share else {
            continue;
        };
        if let Some(later) = previous {
            if share < later {
                // Going back in time the share fell: this is the point before a
                // reset, not part of the current window.
                break;
            }
        }
        previous = Some(share);
        stretch.push(point);
    }
    if stretch.len() < MIN_BURN_SAMPLES {
        return None;
    }
    // `stretch` is newest-first.
    let newest = stretch[0];
    let oldest = *stretch.last()?;
    let hours = (newest.hour.saturating_sub(oldest.hour)) as f64;
    if hours <= 0.0 {
        return None;
    }
    let current = newest.left_share?;
    let start = oldest.left_share?;
    let spent = start - current;
    if spent <= 0.0 {
        // A stretch of identical points: nothing is being spent, and dividing by
        // it would claim an infinite runway.
        return None;
    }
    let rate_per_hour = spent / hours;
    Some(Burn {
        rate_per_hour,
        hours_left: current / rate_per_hour,
        samples: stretch.len(),
        since: oldest.hour,
    })
}

/// Whether any installed package can read this connection's allowance at all.
///
/// The console needs this to tell "we have not asked yet" apart from "nothing
/// here can be asked". Without it both look like an empty list.
pub fn can_read(state: &crate::GatewayContext, connection: &ProviderConnection) -> bool {
    can_report(state, connection)
}

/// Round-trip a normalised window back to the shape `parse_usage` reads.
///
/// The cache stores the normalised form rather than the vendor's raw answer so a
/// restart reproduces exactly what the last read meant — including the `aside`
/// and `credits` decisions, which are the part that is easy to get wrong twice.
fn window_json(window: &Window) -> Value {
    serde_json::json!({
        "name": window.name,
        "used": window.used_percent,
        "unit": window.unit,
        "resetsAt": window.resets_at,
        "runsOutAt": window.runs_out_at,
        "balance": window.balance,
        "aside": window.aside,
        "credits": window.credits,
        "display": window.display,
    })
}

/// Read one connection now and store the answer, for the console's refresh
/// button and for the first read after a connection is created.
pub async fn refresh_now(
    state: &crate::GatewayContext,
    connection: &ProviderConnection,
) -> (Allowance, Option<String>) {
    let (reading, error) = read_connection_allowance(state, connection).await;
    if reading.is_known() || reading.spent {
        store_reading(state, &connection.id, &reading, error.as_deref());
    } else if let Some(reason) = &error {
        let _ = state
            .store
            .note_connection_allowance_error(&connection.id, reason);
    }
    (reading, error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// One hourly trend point, oldest first in the vector a test builds.
    fn point(hour: u64, share: f64) -> gateway_storage::allowances::AllowanceHour {
        gateway_storage::allowances::AllowanceHour {
            connection_id: "pc_a".into(),
            hour,
            read_at: hour * 3_600_000,
            left_share: Some(share),
            expires_at: None,
            spent: false,
            balance: None,
            balance_unit: None,
        }
    }

    #[test]
    fn a_steady_fall_yields_a_runway() {
        // 100% → 40% over ten hours is 6 points an hour; the runway from 40% is
        // 6.67 hours.
        let history: Vec<_> = (0..=10)
            .map(|hour| point(hour, 1.0 - hour as f64 * 0.06))
            .collect();
        let burn = burn_estimate(&history).expect("a falling stretch is measurable");
        assert!((burn.rate_per_hour - 0.06).abs() < 1e-9, "{burn:?}");
        assert!((burn.hours_left - (0.4 / 0.06)).abs() < 1e-9, "{burn:?}");
        assert_eq!(burn.samples, 11);
        assert_eq!(burn.since, 0);
    }

    #[test]
    fn a_reset_stops_the_estimate_at_the_rise() {
        // A week of spending, then a reset back to full. The stretch after the
        // reset is only two points long, so there is nothing to estimate — and
        // crucially the estimate must not be computed *across* the jump, which
        // would report the allowance growing.
        let mut history: Vec<_> = (0..=10)
            .map(|hour| point(hour, 1.0 - hour as f64 * 0.06))
            .collect();
        history.push(point(11, 1.0));
        history.push(point(12, 0.97));
        assert_eq!(burn_estimate(&history), None);
    }

    #[test]
    fn a_long_stretch_after_a_reset_is_measured_from_the_reset() {
        // The rise is at hour 10; the six points after it are the only ones that
        // describe the current window.
        let mut history: Vec<_> = (0..=10)
            .map(|hour| point(hour, 1.0 - hour as f64 * 0.05))
            .collect();
        for step in 0..=6 {
            history.push(point(11 + step, 1.0 - step as f64 * 0.02));
        }
        let burn = burn_estimate(&history).expect("six points after a reset are enough");
        assert!((burn.rate_per_hour - 0.02).abs() < 1e-9, "{burn:?}");
        assert_eq!(
            burn.since, 11,
            "the stretch starts at the reset, not before it"
        );
        assert_eq!(burn.samples, 7);
    }

    #[test]
    fn too_few_points_is_no_estimate_rather_than_a_guess() {
        let history: Vec<_> = (0..5)
            .map(|hour| point(hour, 1.0 - hour as f64 * 0.05))
            .collect();
        assert_eq!(burn_estimate(&history), None);
    }

    #[test]
    fn a_flat_stretch_has_no_runway() {
        // Nothing is being spent. Dividing by a zero rate would claim an
        // infinite runway, and claiming "never runs out" is a promise the data
        // does not support.
        let history: Vec<_> = (0..10).map(|hour| point(hour, 0.5)).collect();
        assert_eq!(burn_estimate(&history), None);
    }

    #[test]
    fn a_point_without_a_share_is_skipped_not_read_as_empty() {
        // The middle point could not be read. Treating it as 0% would invent a
        // cliff; skipping it leaves the real slope intact.
        let mut history: Vec<_> = (0..=10)
            .map(|hour| point(hour, 1.0 - hour as f64 * 0.06))
            .collect();
        history[5].left_share = None;
        let burn = burn_estimate(&history).expect("the remaining points still describe the fall");
        assert!((burn.rate_per_hour - 0.06).abs() < 1e-9, "{burn:?}");
    }

    #[test]
    fn a_single_hour_of_samples_cannot_produce_a_slope() {
        // Twelve samples inside one hour say nothing about the rate per hour.
        let history: Vec<_> = (0..12)
            .map(|index| gateway_storage::allowances::AllowanceHour {
                connection_id: "pc_a".into(),
                hour: 7,
                read_at: 7 * 3_600_000 + index * 300_000,
                left_share: Some(1.0 - index as f64 * 0.01),
                expires_at: None,
                spent: false,
                balance: None,
                balance_unit: None,
            })
            .collect();
        assert_eq!(burn_estimate(&history), None);
    }

    #[test]
    fn a_reading_belongs_to_the_hour_it_was_taken_in() {
        assert_eq!(hour_of(0), 0);
        assert_eq!(hour_of(3_599_999), 0);
        assert_eq!(hour_of(3_600_000), 1);
        assert_eq!(hour_of(1_700_000_000_000), 472_222);
    }

    fn allowance(windows: Value) -> Allowance {
        parse_usage(&json!({ "result": { "windows": windows } }), "package", 1)
    }

    #[test]
    fn a_share_is_read_as_the_room_left() {
        let reading = allowance(json!([{ "name": "week", "used": 40 }]));
        assert_eq!(reading.left_share, Some(0.6));
        assert!(!reading.spent);
        assert!(reading.is_known());
    }

    #[test]
    fn a_count_is_its_share_when_no_percentage_is_given() {
        // 370 of 1000 is 37% used, so 63% left.
        let reading = allowance(json!([{ "name": "month", "amount": 370, "limit": 1000 }]));
        assert_eq!(reading.left_share, Some(0.63));
    }

    #[test]
    fn a_limit_without_an_amount_says_nothing() {
        let reading = allowance(json!([{ "name": "month", "limit": 1000 }]));
        assert_eq!(reading.left_share, None);
        assert!(!reading.is_known(), "a bare limit is not a reading");
        assert!(!reading.spent, "and it is not an empty account either");
    }

    #[test]
    fn an_aside_window_is_displayed_but_not_ordered_by() {
        // Kiro's shape: the month is used up and set aside, the trial is live.
        let reading = allowance(json!([
            { "name": "month", "used": 100, "aside": true },
            { "name": "trial", "used": 0, "resetsAt": 1_800_000_000_000u64 },
        ]));
        assert_eq!(reading.windows.len(), 2);
        assert_eq!(reading.left_share, Some(1.0), "only the trial counts");
        assert!(!reading.spent);
        assert_eq!(reading.expires_at, Some(1_800_000_000_000));
    }

    #[test]
    fn a_full_window_on_credits_does_not_spend_the_account() {
        let reading = allowance(json!([{ "name": "month", "used": 100, "credits": true }]));
        assert!(!reading.spent, "the account goes on spending credits");
        assert_eq!(reading.left_share, Some(0.0));
    }

    #[test]
    fn every_window_full_is_spent() {
        let reading = allowance(json!([
            { "name": "week", "used": 100 },
            { "name": "month", "used": 100 },
        ]));
        assert!(reading.spent);
    }

    #[test]
    fn an_empty_wallet_is_spent_and_a_funded_one_is_not() {
        let empty = allowance(json!([{ "name": "积分", "balance": 0, "unit": "积分" }]));
        assert!(empty.spent);
        let funded = allowance(json!([{ "name": "积分", "balance": 6291, "unit": "积分" }]));
        assert!(!funded.spent);
        assert_eq!(funded.balance, Some((6291.0, "积分".to_owned())));
    }

    #[test]
    fn expiry_prefers_the_soonest_window_that_still_has_room() {
        let reading = allowance(json!([
            { "name": "spent", "used": 100, "resetsAt": 1_700_000_000_000u64 },
            { "name": "soon", "used": 10, "resetsAt": 1_700_300_000_000u64 },
            { "name": "later", "used": 10, "resetsAt": 1_700_900_000_000u64 },
        ]));
        assert_eq!(reading.expires_at, Some(1_700_300_000_000));
    }

    #[test]
    fn a_dated_batch_lapses_before_the_window_resets() {
        let reading = allowance(json!([{
            "name": "积分", "balance": 185, "unit": "积分",
            "resetsAt": 1_700_900_000_000u64, "runsOutAt": 1_700_300_000_000u64,
        }]));
        assert_eq!(reading.expires_at, Some(1_700_300_000_000));
    }

    #[test]
    fn epoch_seconds_are_not_mistaken_for_milliseconds() {
        let reading =
            allowance(json!([{ "name": "week", "used": 1, "resetsAt": 1_800_000_000u64 }]));
        assert_eq!(reading.expires_at, Some(1_800_000_000_000));
    }

    #[test]
    fn an_rfc_3339_instant_is_read_as_epoch_milliseconds() {
        // 2027-01-01T00:00:00Z
        let reading = allowance(json!([{
            "name": "week", "used": 1, "resetsAt": "2027-01-01T00:00:00Z",
        }]));
        assert_eq!(reading.expires_at, Some(1_798_761_600_000));
    }

    #[test]
    fn a_missing_windows_list_is_unknown_not_spent() {
        let reading = parse_usage(&json!({ "result": {} }), "package", 1);
        assert!(!reading.is_known());
        assert!(!reading.spent);
        assert_eq!(reading.provenance, "package");
    }

    #[test]
    fn a_bare_windows_array_is_accepted() {
        // Callers that already unwrapped `result` still work.
        let reading = parse_usage(&json!({ "windows": [{ "name": "w", "used": 50 }] }), "x", 1);
        assert_eq!(reading.left_share, Some(0.5));
    }

    #[test]
    fn pace_per_hour_is_the_left_share_over_the_hours_to_the_sooner_deadline() {
        let now = 1_700_000_000_000u64;
        let one_hour = 3_600_000u64;
        // 20% used of a 1-hour window = 0.8 left over one hour -> 0.8/h.
        let reading = allowance(json!([{
            "name": "w", "used": 20, "resetsAt": now + one_hour,
        }]));
        let pace = reading.pace_per_hour(now).unwrap();
        assert!((pace - 0.8).abs() < 1e-9, "pace {pace}");
    }

    #[test]
    fn pace_per_hour_uses_the_credit_lapse_when_it_is_sooner() {
        let now = 1_700_000_000_000u64;
        let two_hours = 2 * 3_600_000u64;
        let reading = allowance(json!([{
            "name": "w", "used": 50,
            "resetsAt": now + two_hours, "runsOutAt": now + 3_600_000u64,
        }]));
        // 0.5 left over the 1-hour lapse -> 0.5/h, not 0.25/h.
        let pace = reading.pace_per_hour(now).unwrap();
        assert!((pace - 0.5).abs() < 1e-9, "pace {pace}");
    }

    #[test]
    fn pace_per_hour_is_none_without_a_deadline_or_a_share() {
        let now = 1_700_000_000_000u64;
        let no_deadline = allowance(json!([{ "name": "w", "used": 20 }]));
        assert_eq!(no_deadline.pace_per_hour(now), None);
        let past = allowance(json!([{
            "name": "w", "used": 20, "resetsAt": now - 1_000u64,
        }]));
        assert_eq!(past.pace_per_hour(now), None);
        let no_share =
            allowance(json!([{ "name": "w", "credits": true, "resetsAt": now + 3_600_000u64 }]));
        assert_eq!(no_share.pace_per_hour(now), None);
    }
}
