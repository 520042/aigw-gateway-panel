//! What each connection's allowance looks like over time, and which ones are
//! about to waste what they have left.
//!
//! The routing strategies answer "which member should go first right now". This
//! answers the question an operator asks next: "is any of this about to expire
//! unspent". The two are separate on purpose — a warning must never influence a
//! routing decision, or an account would be drained by the console rather than
//! by traffic.
//!
//! Everything here reads the hourly trend written by `allowance::store_reading`
//! plus the live cache. No vendor call happens in this module.
use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Query, State},
    Json,
};
use gateway_domain::now_ms;
use serde::Deserialize;
use serde_json::{json, Value};

/// How far ahead a connection counts as "expiring soon".
///
/// Seven days: the shortest horizon that covers the common weekly plan. A
/// three-day window would miss the weekly case, which is the one this exists for.
const SOON_HOURS: f64 = 7.0 * 24.0;

/// Below this much left, an expiring allowance is not worth warning about —
/// there is nothing meaningful to spend.
const WARN_MIN_LEFT: f64 = 0.25;

/// At or above this much left, expiring soon means real waste.
const WASTE_MIN_LEFT: f64 = 0.50;

/// Above this much left *at expiry*, even a readable burn rate says most of the
/// allowance will go unused.
const WASTE_AT_EXPIRY: f64 = 0.20;

#[derive(Debug, Deserialize)]
pub struct OutlookQuery {
    /// How many hours of trend to return. Defaults to a week.
    pub hours: Option<u64>,
}

/// One connection's outlook, as the console needs it.
struct Outlook {
    connection_id: String,
    display_name: String,
    provenance: String,
    read_at: Option<u64>,
    known: bool,
    spent: bool,
    left_share: Option<f64>,
    expires_at: Option<u64>,
    hours_to_expiry: Option<f64>,
    history: Vec<gateway_storage::allowances::AllowanceHour>,
    burn: Option<crate::allowance::Burn>,
    warning: Option<&'static str>,
}

pub async fn outlook(
    State(state): State<GatewayContext>,
    Query(query): Query<OutlookQuery>,
) -> Result<Json<Value>, ApiError> {
    let hours = query.hours.unwrap_or(7 * 24);
    if hours == 0 || hours > crate::allowance::HISTORY_HOURS {
        // Refused rather than clamped: a caller asking for a year would silently
        // get two weeks and read the result as a year of history.
        return Err(ApiError::new(400, "INVALID_HOURS"));
    }
    let now = now_ms();
    let since_hour = crate::allowance::hour_of(now).saturating_sub(hours);
    let mut history = state
        .store
        .allowance_history(since_hour)
        .map_err(ApiError::storage)?;

    let mut rows: Vec<Outlook> = Vec::new();
    for connection in state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?
    {
        // A disabled connection cannot serve, so its allowance will not be spent
        // by traffic — but it may still expire, which is precisely the waste
        // this panel exists to surface. It stays in the list and is labelled.
        let reading = state.allowances.get(&connection.id);
        let points = history.remove(&connection.id).unwrap_or_default();
        let known = reading.as_ref().is_some_and(|reading| reading.is_known());
        let spent = reading.as_ref().is_some_and(|reading| reading.spent);
        let left_share = reading.as_ref().and_then(|reading| reading.left_share);
        let expires_at = reading.as_ref().and_then(|reading| reading.expires_at);
        let hours_to_expiry = expires_at.map(|at| (at.saturating_sub(now)) as f64 / 3_600_000.0);
        let burn = crate::allowance::burn_estimate(&points);
        let warning = classify(known, spent, left_share, hours_to_expiry, burn.as_ref());
        rows.push(Outlook {
            connection_id: connection.id,
            display_name: connection.display_name,
            provenance: reading
                .as_ref()
                .map(|reading| reading.provenance.clone())
                .unwrap_or_else(|| "none".to_owned()),
            read_at: reading.as_ref().map(|reading| reading.read_at),
            known,
            spent,
            left_share,
            expires_at,
            hours_to_expiry,
            history: points,
            burn,
            warning,
        });
    }

    // Anything that needs attention first, soonest deadline first. Ties and the
    // healthy tail are name-ordered so the list does not shuffle between polls.
    rows.sort_by(|left, right| {
        right
            .warning
            .is_some()
            .cmp(&left.warning.is_some())
            .then_with(|| {
                left.hours_to_expiry
                    .unwrap_or(f64::MAX)
                    .total_cmp(&right.hours_to_expiry.unwrap_or(f64::MAX))
            })
            .then_with(|| left.display_name.cmp(&right.display_name))
    });

    let connections: Vec<Value> = rows
        .into_iter()
        .map(|row| {
            json!({
                "connection_id": row.connection_id,
                "display_name": row.display_name,
                "provenance": row.provenance,
                "read_at": row.read_at,
                "known": row.known,
                "spent": row.spent,
                "left_share": row.left_share,
                "expires_at": row.expires_at,
                "hours_to_expiry": row.hours_to_expiry,
                "warning": row.warning,
                "burn": row.burn.map(|burn| json!({
                    "rate_per_hour": burn.rate_per_hour,
                    "hours_left": burn.hours_left,
                    "samples": burn.samples,
                    "since": burn.since,
                })),
                // Only what the chart draws. `balance` is a wallet, which is not
                // comparable across units and is not a share of anything.
                "history": row.history.iter().map(|point| json!({
                    "hour": point.hour,
                    "left_share": point.left_share,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();

    Ok(Json(json!({
        "generated_at": now,
        "retention_hours": crate::allowance::HISTORY_HOURS,
        "window_hours": hours,
        "connections": connections,
    })))
}

/// Which warning, if any, a connection earns.
///
/// Three separate conditions, deliberately not collapsed into a score:
///
/// * `expiring_soon` — a deadline the operator should know about, whether or not
///   anything can be done.
/// * `unused_before_expiry` — the waste case: plenty left, expiring within the
///   week, and either no readable burn rate (so nothing suggests it will be
///   spent) or an estimate that still leaves most of it at the deadline.
/// * no warning — everything else, including a connection whose vendor gives no
///   expiry at all. Absence of a deadline is not "expires never"; it is "we do
///   not know", and the console says so rather than implying safety.
fn classify(
    known: bool,
    spent: bool,
    left_share: Option<f64>,
    hours_to_expiry: Option<f64>,
    burn: Option<&crate::allowance::Burn>,
) -> Option<&'static str> {
    if !known || spent {
        // An account with nothing left cannot waste anything, and one we cannot
        // read is not evidence of a problem either.
        return None;
    }
    let left = left_share?;
    let hours = hours_to_expiry?;
    if hours < 0.0 || hours > SOON_HOURS {
        return None;
    }
    if left < WARN_MIN_LEFT {
        return None;
    }
    // How much would still be there at the deadline at the current rate.
    let left_at_expiry = match burn {
        Some(burn) => {
            let spent_by_then = burn.rate_per_hour * hours;
            (left - spent_by_then).max(0.0)
        }
        // No estimate is not a reason to stay silent: it means nothing suggests
        // the allowance will be spent either.
        None => left,
    };
    if left >= WASTE_MIN_LEFT && left_at_expiry > WASTE_AT_EXPIRY {
        return Some("unused_before_expiry");
    }
    Some("expiring_soon")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::allowance::Burn;

    fn burn(rate: f64) -> Burn {
        Burn {
            rate_per_hour: rate,
            hours_left: 1.0,
            samples: 6,
            since: 0,
        }
    }

    #[test]
    fn a_healthy_account_far_from_expiry_earns_no_warning() {
        assert_eq!(
            classify(true, false, Some(0.8), Some(30.0 * 24.0), None),
            None
        );
    }

    #[test]
    fn plenty_left_and_expiring_within_a_week_is_waste() {
        assert_eq!(
            classify(true, false, Some(0.9), Some(72.0), None),
            Some("unused_before_expiry")
        );
    }

    #[test]
    fn the_waste_threshold_is_inclusive_at_fifty_percent() {
        assert_eq!(
            classify(true, false, Some(0.50), Some(24.0), None),
            Some("unused_before_expiry")
        );
        // 49% is still a warning, just not the waste one.
        assert_eq!(
            classify(true, false, Some(0.49), Some(24.0), None),
            Some("expiring_soon")
        );
    }

    #[test]
    fn the_attention_floor_is_inclusive_at_twenty_five_percent() {
        assert_eq!(
            classify(true, false, Some(0.25), Some(24.0), None),
            Some("expiring_soon")
        );
        // 24% is not worth a warning: there is nothing meaningful left to spend.
        assert_eq!(classify(true, false, Some(0.24), Some(24.0), None), None);
    }

    #[test]
    fn a_fast_burn_turns_waste_into_a_plain_deadline_warning() {
        // 90% left, 72 hours to expiry, 1% an hour: it will be nearly gone by
        // then, so the deadline is news but the waste is not.
        assert_eq!(
            classify(true, false, Some(0.9), Some(72.0), Some(&burn(0.01))),
            Some("expiring_soon")
        );
    }

    #[test]
    fn a_slow_burn_keeps_the_waste_warning() {
        // 90% left, 72 hours, 0.1% an hour: 83% still there at the deadline.
        assert_eq!(
            classify(true, false, Some(0.9), Some(72.0), Some(&burn(0.001))),
            Some("unused_before_expiry")
        );
    }

    #[test]
    fn a_spent_account_is_never_a_warning() {
        assert_eq!(classify(true, true, Some(0.0), Some(24.0), None), None);
    }

    #[test]
    fn an_unreadable_account_is_not_evidence_of_a_problem() {
        assert_eq!(classify(false, false, None, Some(24.0), None), None);
    }

    #[test]
    fn a_connection_without_an_expiry_is_not_treated_as_never_expiring() {
        // No `expires_at`: nothing to warn about, and nothing that claims it is
        // safe either — the console says the vendor gave no deadline.
        assert_eq!(classify(true, false, Some(0.9), None, None), None);
    }

    #[test]
    fn an_already_passed_deadline_is_not_a_future_warning() {
        assert_eq!(classify(true, false, Some(0.9), Some(-1.0), None), None);
    }
}
