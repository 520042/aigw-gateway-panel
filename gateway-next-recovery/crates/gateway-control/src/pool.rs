//! Picking which account of a source to send a request with.
//!
//! A source may be backed by several accounts of the same platform. The rules
//! here decide which one is tried, and they are deliberately small and explicit
//! because every one of them changes observable behaviour:
//!
//! 1. **Pool order is the operator's order.** Position 0 was configured first
//!    and is tried first; the selection never reorders on its own, so "which
//!    account gets used" is answerable by looking at the console.
//! 2. **A cooling account is skipped**, but only for the source that cooled it.
//!    A 429 for one endpoint does not mean the account is dead everywhere.
//! 3. **Never skip everything.** If every account is cooling, the one whose
//!    cooldown expires soonest is used anyway. Refusing the request instead
//!    would turn a temporary rate limit into a hard outage, and the operator
//!    asked for retry behaviour, not for a circuit breaker.
//! 4. **Cooldown is set by the caller**, not here: only the code that saw the
//!    upstream response knows whether it was a rate limit, a quota, or an auth
//!    failure, and those deserve different durations.

use gateway_domain::now_ms;

/// The account a request should use, plus why it was chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    pub account_id: String,
    /// False when every account was cooling and this one was forced through.
    pub eligible: bool,
}

/// Choose an account from an ordered pool.
///
/// `cooling` answers "is this account cooling for this source, and until when".
/// It is a closure rather than a slice so the caller keeps its own storage lookups
/// lazy: the first eligible account normally decides the whole call.
pub fn pick_account<F>(pool: &[String], mut cooling: F) -> Option<Picked>
where
    F: FnMut(&str) -> Option<u64>,
{
    if pool.is_empty() {
        return None;
    }
    // A pool is configured by an operator, but a corrupted or hand-edited row
    // must not silently send a request with an empty credential.
    let pool: Vec<&String> = pool.iter().filter(|id| !id.trim().is_empty()).collect();
    if pool.is_empty() {
        return None;
    }
    let now = now_ms();
    let mut soonest: Option<(&String, u64)> = None;
    for account_id in &pool {
        match cooling(account_id) {
            Some(until) if until > now => {
                // Remember the closest expiry so the forced pick is the one most
                // likely to have recovered.
                if soonest.is_none_or(|(_, best)| until < best) {
                    soonest = Some((account_id, until));
                }
            }
            // Not cooling, or its cooldown already lapsed.
            _ => {
                return Some(Picked {
                    account_id: (*account_id).clone(),
                    eligible: true,
                });
            }
        }
    }
    // Every account is cooling: use the one that recovers first. `eligible:
    // false` tells the caller this was forced, so it can record it and, if the
    // upstream rejects it too, shorten the next cooldown instead of extending a
    // blanket one.
    soonest.map(|(account_id, _)| Picked {
        account_id: account_id.clone(),
        eligible: false,
    })
}

/// How long an account should cool down for a given failure.
///
/// The durations differ by cause because the causes recover at different rates:
/// a rate limit clears in seconds, an exhausted quota in hours, and a rejected
/// credential not at all — that one is reported to the operator instead of being
/// retried in a loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CooldownCause {
    /// Upstream rate limit (429). Short: the window is usually per-minute.
    RateLimited,
    /// Upstream quota or credit exhausted. Long: it will not recover this hour.
    Quota,
    /// The credential itself was refused (401/403). Long, and it needs a human.
    Credential,
    /// The plan does not serve this model (a 401 about the model, not the token).
    /// The sign-in is fine; rest the account briefly and try the next one.
    ModelRefused,
    /// Transport or upstream fault. Very short: it is probably not the account.
    Transient,
}

impl CooldownCause {
    /// Classify from a stable gateway error code, never from upstream text.
    ///
    /// `None` means the code is not demonstrably about the account: a rejected
    /// body, a blocked redirect, a shape this build got wrong. Resting on one of
    /// those would take a working member out of rotation and hide the real
    /// problem behind a timer.
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "upstream_rate_limited" => Some(Self::RateLimited),
            "upstream_quota_exhausted" => Some(Self::Quota),
            "upstream_authentication_failed" | "upstream_forbidden" => Some(Self::Credential),
            "upstream_model_unserved" => Some(Self::ModelRefused),
            "upstream_unavailable" | "upstream_response_timeout" => Some(Self::Transient),
            _ => None,
        }
    }

    /// Cooldown length in milliseconds.
    ///
    /// `attempt` is 0 for the first failure of this account, 1 for the next, and
    /// so on, producing an exponential backoff that is capped so a long-lived
    /// account is not frozen out for the rest of the day.
    pub fn duration_ms(self, attempt: u32) -> u64 {
        let base: u64 = match self {
            Self::RateLimited => 30_000,
            Self::Quota => 1_800_000,
            Self::Credential => 1_800_000,
            Self::ModelRefused => 60_000,
            Self::Transient => 5_000,
        };
        let cap: u64 = match self {
            Self::RateLimited => 900_000,
            Self::Quota | Self::Credential => 3_600_000,
            Self::ModelRefused => 600_000,
            Self::Transient => 60_000,
        };
        let factor = 1u64 << attempt.min(6);
        base.saturating_mul(factor).min(cap)
    }

    /// Stable code stored beside the cooldown so the console can explain it.
    pub fn code(self) -> &'static str {
        match self {
            Self::RateLimited => "rate_limited",
            Self::Quota => "quota",
            Self::Credential => "credential",
            Self::ModelRefused => "model_refused",
            Self::Transient => "transient",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_string()).collect()
    }

    #[test]
    fn picks_the_first_account_in_operator_order() {
        let picked = pick_account(&pool(&["a", "b", "c"]), |_| None).unwrap();
        assert_eq!(picked.account_id, "a");
        assert!(picked.eligible);
        // And the order really is the pool's, not alphabetical.
        let picked = pick_account(&pool(&["zeta", "alpha"]), |_| None).unwrap();
        assert_eq!(picked.account_id, "zeta");
    }

    #[test]
    fn skips_a_cooling_account_and_uses_the_next() {
        let now = now_ms();
        let picked = pick_account(&pool(&["a", "b", "c"]), |id| {
            (id == "a").then_some(now + 60_000)
        })
        .unwrap();
        assert_eq!(picked.account_id, "b");
        assert!(picked.eligible);
    }

    #[test]
    fn an_expired_cooldown_makes_the_account_eligible_again() {
        let now = now_ms();
        let picked = pick_account(&pool(&["a"]), |_| {
            // One millisecond in the past: cooling has lapsed.
            Some(now.saturating_sub(1))
        })
        .unwrap();
        assert_eq!(picked.account_id, "a");
        assert!(picked.eligible);
    }

    #[test]
    fn uses_the_soonest_recovering_account_when_all_are_cooling() {
        let now = now_ms();
        // Every account is cooling; the request must still go out, and it must
        // go out on the account that recovers first rather than on a random one.
        let picked = pick_account(&pool(&["a", "b", "c"]), |id| match id {
            "a" => Some(now + 600_000),
            "b" => Some(now + 30_000),
            "c" => Some(now + 300_000),
            _ => None,
        })
        .unwrap();
        assert_eq!(picked.account_id, "b");
        assert!(!picked.eligible, "a forced pick must be reported as such");
    }

    #[test]
    fn an_empty_or_blank_pool_yields_nothing() {
        assert_eq!(pick_account(&[], |_| None), None);
        assert_eq!(pick_account(&pool(&["", "  "]), |_| None), None);
    }

    #[test]
    fn cooldown_grows_with_attempts_and_is_capped() {
        // Rate limits start short and back off, but never exceed the cap.
        assert_eq!(CooldownCause::RateLimited.duration_ms(0), 30_000);
        assert_eq!(CooldownCause::RateLimited.duration_ms(1), 60_000);
        assert_eq!(CooldownCause::RateLimited.duration_ms(2), 120_000);
        for attempt in 0..10 {
            assert!(CooldownCause::RateLimited.duration_ms(attempt) <= 900_000);
            assert!(CooldownCause::Quota.duration_ms(attempt) <= 3_600_000);
            assert!(CooldownCause::Transient.duration_ms(attempt) <= 60_000);
        }
        // A transient fault must not freeze an account as long as a quota one.
        assert!(
            CooldownCause::Transient.duration_ms(0) < CooldownCause::Quota.duration_ms(0),
            "a network blip must recover faster than an exhausted quota"
        );
    }

    #[test]
    fn causes_are_classified_from_stable_codes() {
        assert_eq!(
            CooldownCause::from_code("upstream_rate_limited"),
            Some(CooldownCause::RateLimited)
        );
        assert_eq!(
            CooldownCause::from_code("upstream_authentication_failed"),
            Some(CooldownCause::Credential)
        );
        // A 401 about the model is not a credential failure.
        assert_eq!(
            CooldownCause::from_code("upstream_model_unserved"),
            Some(CooldownCause::ModelRefused)
        );
        // An unrecognised code rests nothing. It might describe the request
        // (a shape this build got wrong) rather than the account, and cooling on
        // one of those hides our own bug behind a timer.
        assert_eq!(CooldownCause::from_code("something_new"), None);
        assert_eq!(CooldownCause::from_code("upstream_request_rejected"), None);
        assert_eq!(CooldownCause::from_code("upstream_redirect_blocked"), None);
    }

    #[test]
    fn model_refusal_rests_briefly_not_like_a_dead_credential() {
        assert!(
            CooldownCause::ModelRefused.duration_ms(0) < CooldownCause::Credential.duration_ms(0),
            "a model the plan doesn't serve must recover far sooner than a refused credential"
        );
    }
}
