//! How one group's candidates are ordered for a call.
//!
//! One function serves both the request path and the console's preview. Two
//! implementations would drift, and the console would then show an order the
//! gateway does not use — which is worse than showing nothing, because it looks
//! authoritative.
//!
//! What a strategy may and may not do:
//!
//! * It reorders candidates the core already filtered. It never adds one, never
//!   overrides a destination the caller named explicitly, and never changes the
//!   model name.
//! * It runs *after* availability filtering and *before* the cooldown demotion.
//!   A cooling member is moved to the back whatever the strategy says, the way
//!   magpie's `restLast` works: resting is a fact about the account, not an
//!   opinion the strategy gets to overrule.
//! * A member whose vendor reports it busy goes behind every ready member and
//!   ahead of the resting ones — magpie's "busy models last". The report comes
//!   from the plugin (`input.magpie.load`); a gateway with no report keeps the
//!   strategy's order unchanged.
//! * When every candidate is cooling, the one recovering soonest goes first.
//!   Refusing the call would turn a temporary rate limit into an outage.
//!
//! Allowance-aware strategies follow magpie's three rules: an `aside` window
//! does not participate, a window on `credits` does not count as spent when
//! full, and balances are only compared within one unit. They add a fourth of
//! ours: **an account with no reading is unknown, not empty** — it gets its own
//! band instead of being treated as full or as spent.

use crate::allowance::Allowance;

/// The strategies a group may name. Stored as these strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    /// The listed order. What every group did before strategies existed.
    Order,
    /// The member that served least recently first, so turns spread evenly.
    Rotate,
    /// Smooth weighted round-robin by member weight.
    Weighted,
    /// Spend the allowance that disappears soonest first.
    Expiring,
    /// The member with the most of its allowance left first.
    MostLeft,
}

impl Strategy {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "order" => Some(Self::Order),
            "rotate" => Some(Self::Rotate),
            "weighted" => Some(Self::Weighted),
            "expiring" => Some(Self::Expiring),
            "most_left" => Some(Self::MostLeft),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Order => "order",
            Self::Rotate => "rotate",
            Self::Weighted => "weighted",
            Self::Expiring => "expiring",
            Self::MostLeft => "most_left",
        }
    }

    /// Whether the strategy reads allowance readings at all. The console uses
    /// this to decide whether a missing reading is worth explaining.
    pub fn uses_allowance(self) -> bool {
        matches!(self, Self::Expiring | Self::MostLeft)
    }
}

/// One candidate as the strategies see it.
#[derive(Debug, Clone)]
pub struct Seat {
    pub connection_id: String,
    pub model: String,
    /// 1..=1000. Only `weighted` reads it.
    pub weight: u32,
    /// The cached reading, when one exists. `None` means unknown.
    pub allowance: Option<Allowance>,
    /// When this connection last served a successful request.
    pub last_used_at: Option<u64>,
    /// While this is in the future the member is resting.
    pub cooling_until: Option<u64>,
    /// A vendor report says this model is busier than the configured threshold.
    /// Unknown (no report, or a stale one) is `false`: the gateway never invents
    /// a load.
    pub busy: bool,
    /// The subscription account behind this seat, `None` for an API key or the
    /// anonymous lane. A plugin strategy asks "is this a paid account or a
    /// key?", and an id would answer "account" for both.
    pub account: Option<String>,
    /// How much of the account's allowance is used, 0..=100. Magpie's seat field
    /// of the same meaning: a strategy compares it to a ceiling. `None` is
    /// unknown, never 0.
    pub used_percent: Option<f64>,
}

impl Seat {
    /// Where the member stands for the allowance-aware strategies.
    ///
    /// Cooldown is deliberately not part of this: it is applied after ordering
    /// so it holds under every strategy, not just the two that read allowances.
    fn band(&self) -> Band {
        match &self.allowance {
            Some(allowance) if allowance.spent => Band::Spent,
            Some(allowance) if allowance.is_known() => Band::Known,
            _ => Band::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Band {
    /// A reading says there is room left.
    Known,
    /// No reading. What that means depends on the strategy: `expiring` cannot
    /// claim it expires, `most_left` counts it as unused (magpie's rule, since
    /// the first call reads it).
    Unknown,
    /// A reading says nothing is left.
    Spent,
}

/// The band order one strategy wants.
///
/// `expiring` puts an unread account between the two: it has no deadline we can
/// compare, but it is certainly not empty. `most_left` puts it first, which is
/// magpie's "unknown counts as unused" — the first call reads it, and until then
/// preferring it is the only way to learn.
fn band_rank(strategy: Strategy, band: Band) -> u8 {
    match (strategy, band) {
        (_, Band::Spent) => 2,
        (Strategy::MostLeft, Band::Unknown) => 0,
        (Strategy::MostLeft, Band::Known) => 1,
        (_, Band::Known) => 0,
        (_, Band::Unknown) => 1,
    }
}

/// Ceiling on the steps one weighted round simulates. A 16-member group at
/// maximum weight would otherwise sum to 16,000 and cost that many steps on
/// every request; scaling keeps the ratio and bounds the work.
const MAX_ROUND: u64 = 256;

/// Order the seats.
///
/// `cursor` advances once per call for `weighted`; callers pass a per-group
/// counter so the round continues across requests. Every other strategy is
/// stateless, so a restart cannot change the answer.
pub fn arrange(strategy: Strategy, seats: &[Seat], cursor: u64, now: u64) -> Vec<usize> {
    demote(order_by(strategy, seats, cursor), seats, now)
}

/// The strategy's own order, before the two facts that outrank it.
///
/// Public so a plugin strategy can be followed by the same demotion instead of
/// getting its own, possibly different, rules.
pub fn demote(mut order: Vec<usize>, seats: &[Seat], now: u64) -> Vec<usize> {
    if seats.is_empty() {
        return order;
    }
    // Two facts are applied last and unconditionally, in this order of severity:
    //
    //   0. ready and not busy — the strategy's order;
    //   1. busy — behind every ready member, ahead of a resting one;
    //   2. resting — behind everything, soonest recovery first, so a forced pick
    //      is the one most likely to work.
    //
    // Both are facts about the member, not opinions the strategy may overrule.
    let now = now.max(1);
    order.sort_by_key(|index| {
        let seat = &seats[*index];
        match seat.cooling_until {
            Some(until) if until > now => (2u8, until),
            _ if seat.busy => (1u8, 0),
            _ => (0u8, 0),
        }
    });
    order
}

fn order_by(strategy: Strategy, seats: &[Seat], cursor: u64) -> Vec<usize> {
    if seats.is_empty() {
        return Vec::new();
    }
    match strategy {
        Strategy::Order => (0..seats.len()).collect(),
        Strategy::Rotate => {
            // Least recently used first. A member that never served sorts before
            // one that did, which is what makes a fresh group spread immediately.
            let mut order: Vec<usize> = (0..seats.len()).collect();
            order.sort_by_key(|index| {
                let used = seats[*index].last_used_at;
                (used.is_some(), used.unwrap_or(0), *index)
            });
            order
        }
        Strategy::Weighted => weighted_order(seats, cursor),
        Strategy::Expiring => {
            let mut order: Vec<usize> = (0..seats.len()).collect();
            order.sort_by(|left, right| {
                let a = &seats[*left];
                let b = &seats[*right];
                band_rank(Strategy::Expiring, a.band())
                    .cmp(&band_rank(Strategy::Expiring, b.band()))
                    // Within the band that has room: the allowance that goes
                    // away soonest first. A reading with no expiry sorts after
                    // one with a date, because we cannot claim it expires at all.
                    .then_with(|| expiry_key(a).cmp(&expiry_key(b)))
                    // Then the one with more room, so a nearly-empty account is
                    // not drained before a fuller one with the same deadline.
                    .then_with(|| left_share_desc(a).cmp(&left_share_desc(b)))
                    .then_with(|| left.cmp(right))
            });
            order
        }
        Strategy::MostLeft => {
            let mut order: Vec<usize> = (0..seats.len()).collect();
            order.sort_by(|left, right| {
                let a = &seats[*left];
                let b = &seats[*right];
                band_rank(Strategy::MostLeft, a.band())
                    .cmp(&band_rank(Strategy::MostLeft, b.band()))
                    // More room first. An unknown seat has no share, so it ties
                    // with its own band and keeps its listed place inside it.
                    .then_with(|| left_share_desc(a).cmp(&left_share_desc(b)))
                    .then_with(|| left.cmp(right))
            });
            order
        }
    }
}

/// `(band, expiry)` where a missing expiry sorts after a known one but before
/// the next band.
fn expiry_key(seat: &Seat) -> (u8, u64) {
    match seat
        .allowance
        .as_ref()
        .and_then(|allowance| allowance.expires_at)
    {
        Some(at) => (0, at),
        None => (1, 0),
    }
}

/// Sort key for "more room first": a smaller key wins. Unknown has no share, so
/// it sorts inside its own band without claiming a value.
fn left_share_desc(seat: &Seat) -> (u8, i64) {
    match seat
        .allowance
        .as_ref()
        .and_then(|allowance| allowance.left_share)
    {
        // Negated so a larger share sorts earlier under ascending order.
        Some(share) => (0, -((share * 10_000.0).round() as i64)),
        None => (1, 0),
    }
}

/// Smooth weighted round-robin.
///
/// Simulating the round and reading off the order is what makes the pattern
/// *spread* rather than clumped: a 3:1 pair comes out A, B, A, A, not A, A, A, B.
/// That is the behaviour magpie describes as "one weighing 3 three requests for
/// every one a model weighing 1 takes, spread out".
///
/// `cursor` is how far into the round this call starts, so consecutive calls
/// continue the pattern instead of repeating its first pick. The simulation is
/// bounded: weights are scaled down proportionally when their sum would exceed
/// [`MAX_ROUND`], which keeps the shape and keeps a 16-member group with maximum
/// weights from costing thousands of steps on every request.
fn weighted_order(seats: &[Seat], cursor: u64) -> Vec<usize> {
    let mut weights: Vec<u64> = seats
        .iter()
        .map(|seat| u64::from(seat.weight.clamp(1, 1000)))
        .collect();
    let mut total: u64 = weights.iter().sum();
    if total == 0 {
        return (0..seats.len()).collect();
    }
    if total > MAX_ROUND {
        // Integer scaling, floored at 1 so a light member never loses its turn.
        for weight in &mut weights {
            *weight = (*weight * MAX_ROUND / total).max(1);
        }
        total = weights.iter().sum();
    }
    let total = total.max(1);
    let steps = usize::try_from(total).unwrap_or(MAX_ROUND as usize);
    // Which seat each step of the round picks.
    let mut credits: Vec<i64> = vec![0; seats.len()];
    let mut picks: Vec<usize> = Vec::with_capacity(steps);
    for _ in 0..steps {
        for (index, weight) in weights.iter().enumerate() {
            credits[index] += *weight as i64;
        }
        let mut best = 0usize;
        for index in 1..seats.len() {
            if credits[index] > credits[best] {
                best = index;
            }
        }
        credits[best] -= total as i64;
        picks.push(best);
    }
    // Read the order off the round starting at the cursor: each seat appears at
    // its next turn, so the head is the seat this call would pick and the tail
    // keeps the weighted spread for fallbacks.
    let start = usize::try_from(cursor % total).unwrap_or(0);
    let mut next_turn: Vec<Option<usize>> = vec![None; seats.len()];
    for step in 0..steps {
        let index = picks[(start + step) % steps];
        if next_turn[index].is_none() {
            next_turn[index] = Some(step);
        }
    }
    let mut order: Vec<usize> = (0..seats.len()).collect();
    order.sort_by_key(|index| (next_turn[*index].unwrap_or(usize::MAX), *index));
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::allowance::{parse_usage, Allowance};
    use serde_json::json;

    fn seat(id: &str, weight: u32) -> Seat {
        Seat {
            connection_id: id.to_owned(),
            model: "m".to_owned(),
            weight,
            busy: false,
            account: None,
            used_percent: None,
            allowance: None,
            last_used_at: None,
            cooling_until: None,
        }
    }

    fn with_allowance(mut seat: Seat, windows: serde_json::Value) -> Seat {
        seat.allowance = Some(parse_usage(&json!({ "windows": windows }), "package", 1));
        seat
    }

    fn ids(seats: &[Seat], order: &[usize]) -> Vec<String> {
        order
            .iter()
            .map(|index| seats[*index].connection_id.clone())
            .collect()
    }

    #[test]
    fn order_is_the_listed_order() {
        let seats = vec![seat("a", 1), seat("b", 1), seat("c", 1)];
        assert_eq!(
            ids(&seats, &arrange(Strategy::Order, &seats, 0, 1)),
            ["a", "b", "c"]
        );
    }

    #[test]
    fn rotate_puts_the_least_recently_used_first() {
        let mut seats = vec![seat("a", 1), seat("b", 1), seat("c", 1)];
        seats[0].last_used_at = Some(300);
        seats[1].last_used_at = Some(100);
        // `c` never served, so it goes first; then `b`, then `a`.
        assert_eq!(
            ids(&seats, &arrange(Strategy::Rotate, &seats, 0, 1)),
            ["c", "b", "a"]
        );
    }

    #[test]
    fn rotate_is_stable_when_nobody_has_served() {
        let seats = vec![seat("a", 1), seat("b", 1), seat("c", 1)];
        assert_eq!(
            ids(&seats, &arrange(Strategy::Rotate, &seats, 0, 1)),
            ["a", "b", "c"]
        );
    }

    #[test]
    fn weighted_spreads_three_to_one_instead_of_clumping() {
        let seats = vec![seat("a", 3), seat("b", 1)];
        let mut served = Vec::new();
        for cursor in 0..8u64 {
            let order = arrange(Strategy::Weighted, &seats, cursor, 1);
            served.push(seats[order[0]].connection_id.clone());
        }
        let a = served.iter().filter(|id| *id == "a").count();
        let b = served.iter().filter(|id| *id == "b").count();
        assert_eq!((a, b), (6, 2), "3:1 over eight calls: {served:?}");
        // And it alternates rather than serving all of `a` first.
        assert_ne!(
            &served[..4],
            &["a", "a", "a", "a"],
            "a weight must be spread, not drained: {served:?}"
        );
    }

    #[test]
    fn weighted_with_equal_weights_round_robins() {
        let seats = vec![seat("a", 1), seat("b", 1)];
        let first: Vec<_> = (0..2u64)
            .map(|cursor| {
                seats[arrange(Strategy::Weighted, &seats, cursor, 1)[0]]
                    .connection_id
                    .clone()
            })
            .collect();
        assert_eq!(first, ["a", "b"]);
    }

    #[test]
    fn expiring_spends_the_soonest_deadline_first() {
        let seats = vec![
            with_allowance(
                seat("later", 1),
                json!([{ "name": "w", "used": 10, "resetsAt": 30 * 86_400_000u64 }]),
            ),
            with_allowance(
                seat("soon", 1),
                json!([{ "name": "w", "used": 10, "resetsAt": 3 * 86_400_000u64 }]),
            ),
            with_allowance(
                seat("middle", 1),
                json!([{ "name": "w", "used": 10, "resetsAt": 7 * 86_400_000u64 }]),
            ),
        ];
        assert_eq!(
            ids(&seats, &arrange(Strategy::Expiring, &seats, 0, 1)),
            ["soon", "middle", "later"]
        );
    }

    #[test]
    fn expiring_puts_unknown_between_room_and_spent() {
        let seats = vec![
            with_allowance(
                seat("spent", 1),
                json!([{ "name": "w", "used": 100, "resetsAt": 1u64 }]),
            ),
            seat("unknown", 1),
            with_allowance(
                seat("soon", 1),
                json!([{ "name": "w", "used": 10, "resetsAt": 3 * 86_400_000u64 }]),
            ),
        ];
        assert_eq!(
            ids(&seats, &arrange(Strategy::Expiring, &seats, 0, 1)),
            ["soon", "unknown", "spent"],
            "an account we cannot read is not an empty one"
        );
    }

    #[test]
    fn expiring_ignores_an_aside_window() {
        // The month is used up but set aside; the trial is live and expires soon.
        let seats = vec![with_allowance(
            seat("kiro", 1),
            json!([
                { "name": "month", "used": 100, "aside": true, "resetsAt": 1_700_000_000_000u64 },
                { "name": "trial", "used": 5, "resetsAt": 1_700_500_000_000u64 },
            ]),
        )];
        let order = arrange(Strategy::Expiring, &seats, 0, 1);
        assert_eq!(order, [0], "the account is usable, not spent");
        let allowance = seats[0].allowance.as_ref().unwrap();
        assert!(!allowance.spent);
        assert_eq!(allowance.expires_at, Some(1_700_500_000_000));
    }

    #[test]
    fn a_full_window_on_credits_is_not_spent() {
        let seats = vec![
            with_allowance(
                seat("credits", 1),
                json!([{ "name": "m", "used": 100, "credits": true }]),
            ),
            with_allowance(seat("full", 1), json!([{ "name": "m", "used": 100 }])),
        ];
        assert_eq!(
            ids(&seats, &arrange(Strategy::Expiring, &seats, 0, 1)),
            ["credits", "full"]
        );
    }

    #[test]
    fn most_left_puts_the_fullest_first_and_an_unread_account_first_of_all() {
        let seats = vec![
            with_allowance(seat("low", 1), json!([{ "name": "w", "used": 90 }])),
            seat("unknown", 1),
            with_allowance(seat("high", 1), json!([{ "name": "w", "used": 10 }])),
        ];
        // magpie's rule: an account with no reading counts as unused, because the
        // first call is what reads it. Spent still goes last.
        assert_eq!(
            ids(&seats, &arrange(Strategy::MostLeft, &seats, 0, 1)),
            ["unknown", "high", "low"]
        );
    }

    #[test]
    fn most_left_still_puts_a_spent_account_last() {
        let seats = vec![
            with_allowance(seat("spent", 1), json!([{ "name": "w", "used": 100 }])),
            seat("unknown", 1),
        ];
        assert_eq!(
            ids(&seats, &arrange(Strategy::MostLeft, &seats, 0, 1)),
            ["unknown", "spent"]
        );
    }

    #[test]
    fn a_cooling_member_goes_last_whatever_the_strategy_says() {
        let mut seats = vec![
            with_allowance(
                seat("soon", 1),
                json!([{ "name": "w", "used": 1, "resetsAt": 1_000u64 }]),
            ),
            seat("plain", 1),
        ];
        seats[0].cooling_until = Some(5_000);
        assert_eq!(
            ids(&seats, &arrange(Strategy::Expiring, &seats, 0, 1_000)),
            ["plain", "soon"]
        );
    }

    /// Magpie's "busy models last": a member the vendor reports as busy goes
    /// behind every ready one, and ahead of a member resting after a failure.
    #[test]
    fn a_busy_member_goes_after_ready_ones_and_before_resting_ones() {
        let mut seats = vec![seat("a", 1), seat("b", 1), seat("c", 1)];
        seats[0].busy = true;
        seats[2].cooling_until = Some(10_000);
        assert_eq!(
            ids(&seats, &arrange(Strategy::Order, &seats, 0, 1)),
            ["b", "a", "c"]
        );
    }

    #[test]
    fn busy_members_keep_the_strategys_order_within_their_band() {
        let mut seats = vec![seat("a", 1), seat("b", 1), seat("c", 1)];
        seats[0].busy = true;
        seats[1].busy = true;
        // `c` is ready and goes first; the two busy members keep the listed order.
        assert_eq!(
            ids(&seats, &arrange(Strategy::Order, &seats, 0, 1)),
            ["c", "a", "b"]
        );
        // A rotation still decides which busy member leads.
        seats[0].last_used_at = Some(500);
        seats[1].last_used_at = Some(100);
        assert_eq!(
            ids(&seats, &arrange(Strategy::Rotate, &seats, 0, 1)),
            ["c", "b", "a"]
        );
    }

    #[test]
    fn when_every_member_cools_the_soonest_recovery_goes_first() {
        let mut seats = vec![seat("a", 1), seat("b", 1), seat("c", 1)];
        seats[0].cooling_until = Some(600_000);
        seats[1].cooling_until = Some(30_000);
        seats[2].cooling_until = Some(300_000);
        assert_eq!(
            ids(&seats, &arrange(Strategy::Order, &seats, 0, 1_000)),
            ["b", "c", "a"],
            "a forced pick must be the one most likely to have recovered"
        );
    }

    #[test]
    fn an_expired_cooldown_does_not_hold_a_member_back() {
        let mut seats = vec![seat("a", 1), seat("b", 1)];
        seats[0].cooling_until = Some(1_000);
        assert_eq!(
            ids(&seats, &arrange(Strategy::Order, &seats, 0, 1_001)),
            ["a", "b"]
        );
    }

    #[test]
    fn strategy_names_round_trip_and_reject_typos() {
        for strategy in [
            Strategy::Order,
            Strategy::Rotate,
            Strategy::Weighted,
            Strategy::Expiring,
            Strategy::MostLeft,
        ] {
            assert_eq!(Strategy::parse(strategy.as_str()), Some(strategy));
        }
        assert_eq!(Strategy::parse("smart"), None, "a name we do not implement");
        assert_eq!(Strategy::parse(""), None);
    }

    #[test]
    fn only_the_allowance_strategies_read_a_reading() {
        assert!(!Strategy::Order.uses_allowance());
        assert!(!Strategy::Rotate.uses_allowance());
        assert!(!Strategy::Weighted.uses_allowance());
        assert!(Strategy::Expiring.uses_allowance());
        assert!(Strategy::MostLeft.uses_allowance());
    }

    #[test]
    fn an_unknown_allowance_is_not_known() {
        let reading = Allowance::unknown("none", 1);
        assert!(!reading.is_known());
        assert!(!reading.spent);
    }
}
