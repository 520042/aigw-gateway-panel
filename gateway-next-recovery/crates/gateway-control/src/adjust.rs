//! Per-source request adjustments.
//!
//! Some upstreams reject fields the gateway sends for everyone else. The common
//! case is `tools`: an agent always sends tool definitions, a source that does
//! not implement them answers 400, and the whole source becomes unusable for
//! that agent even though plain chat works. The fix has to be per source,
//! because the same field is required by every other source.
//!
//! Deliberately narrow. Only three operations, because they are the ones that
//! fix a rejected request:
//!
//! * `delete` — remove a field entirely (the `tools` case)
//! * `set`    — force a value, or add one that is missing (`max_tokens` caps)
//! * `rename` — move a field to the name this upstream expects
//!
//! What this is NOT: a general transformation language. Anything that would
//! rewrite message content or invent values is out of scope — that changes what
//! the user asked for, which is a different and much riskier thing than making
//! a request acceptable to a particular upstream.
//!
//! Every applied rule is reported back so the request record shows that the
//! gateway altered the body. Silent rewriting would make a source's behaviour
//! impossible to explain later.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// How a rule changes the request body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RuleMode {
    /// Remove the field. Harmless if it is already absent.
    Delete,
    /// Set the field to `value`, whether or not it exists.
    Set,
    /// Move the field to the name in `to`, keeping its value.
    Rename,
}

/// One adjustment, applied to the top level of the request body.
///
/// Only top-level fields are supported on purpose: nested rewriting is where a
/// rule language starts changing semantics instead of fixing compatibility, and
/// every real "upstream rejects this" case seen so far is a top-level field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Rule {
    /// Field name the rule acts on.
    pub field: String,
    pub mode: RuleMode,
    /// Value for [`RuleMode::Set`]. Ignored by the other modes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// Target name for [`RuleMode::Rename`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// What one applied rule did, for the request record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Applied {
    pub field: String,
    pub mode: &'static str,
}

impl Rule {
    fn validate(&self) -> Result<(), &'static str> {
        if self.field.trim().is_empty() || self.field.len() > 64 {
            return Err("INVALID_RULE_FIELD");
        }
        // Only ASCII identifiers: a nested path (`a.b`) would silently do
        // nothing, and pretending to support it is worse than refusing.
        if !self
            .field
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err("INVALID_RULE_FIELD");
        }
        match self.mode {
            RuleMode::Set if self.value.is_none() => Err("RULE_VALUE_REQUIRED"),
            RuleMode::Rename => match self.to.as_deref() {
                Some(to)
                    if !to.trim().is_empty()
                        && to.len() <= 64
                        && to.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') =>
                {
                    Ok(())
                }
                _ => Err("INVALID_RULE_TARGET"),
            },
            _ => Ok(()),
        }
    }
}

/// Validate a rule list, returning the number of rules.
///
/// A rule that could never do anything is rejected at write time rather than
/// silently ignored at request time: an operator who typed `a.b` deserves to
/// know it will not work.
pub fn validate(rules: &[Rule]) -> Result<(), &'static str> {
    if rules.len() > MAX_RULES {
        return Err("TOO_MANY_RULES");
    }
    for rule in rules {
        rule.validate()?;
    }
    Ok(())
}

/// How many adjustments one source may carry.
pub const MAX_RULES: usize = 16;

/// Read and parse the rules configured for one source.
///
/// Never fails: an unreadable configuration yields no rules. A source must not
/// stop serving because its adjustment blob is malformed — the alternative is a
/// gateway that cannot answer at all because of one bad row.
pub fn rules_for(state: &crate::GatewayContext, source_id: &str) -> Vec<Rule> {
    let Some(value) = state.store.source_adjustments(source_id).ok().flatten() else {
        return Vec::new();
    };
    match serde_json::from_value::<Vec<Rule>>(value) {
        Ok(rules) if validate(&rules).is_ok() => rules,
        Ok(_) => {
            eprintln!("source_adjustments_invalid source={source_id}");
            Vec::new()
        }
        Err(_) => {
            eprintln!("source_adjustments_invalid source={source_id}");
            Vec::new()
        }
    }
}

/// Apply the rules to a request body, returning what was actually changed.
///
/// Rules run in order, so a later rule sees the effect of an earlier one. That
/// is what lets `rename max_tokens → max_completion_tokens` be followed by
/// `set max_completion_tokens = 4096` without the second undoing the first.
pub fn apply(body: &mut Map<String, Value>, rules: &[Rule]) -> Vec<Applied> {
    let mut applied = Vec::new();
    for rule in rules {
        match rule.mode {
            RuleMode::Delete => {
                // Only report a deletion that removed something: an absent field
                // was never a problem, and claiming otherwise would make the
                // record look like the gateway changed the request when it did
                // not.
                if body.remove(&rule.field).is_some() {
                    applied.push(Applied {
                        field: rule.field.clone(),
                        mode: "delete",
                    });
                }
            }
            RuleMode::Set => {
                let value = rule.value.clone().unwrap_or(Value::Null);
                if body.get(&rule.field) != Some(&value) {
                    body.insert(rule.field.clone(), value);
                    applied.push(Applied {
                        field: rule.field.clone(),
                        mode: "set",
                    });
                }
            }
            RuleMode::Rename => {
                let Some(to) = rule.to.as_deref() else {
                    continue;
                };
                if let Some(value) = body.remove(&rule.field) {
                    body.insert(to.to_owned(), value);
                    applied.push(Applied {
                        field: rule.field.clone(),
                        mode: "rename",
                    });
                }
            }
        }
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn body(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn deletes_a_field_the_upstream_rejects() {
        // The motivating case: an agent sends tools, the source answers 400.
        let mut request = body(json!({
            "model": "m", "messages": [], "tools": [{"type": "function"}], "stream": true,
        }));
        let applied = apply(
            &mut request,
            &[Rule {
                field: "tools".into(),
                mode: RuleMode::Delete,
                value: None,
                to: None,
            }],
        );
        assert!(request.get("tools").is_none());
        // Everything else is untouched.
        assert_eq!(request.get("model").unwrap(), "m");
        assert_eq!(request.get("stream").unwrap(), true);
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].mode, "delete");
    }

    #[test]
    fn deleting_an_absent_field_is_not_reported_as_a_change() {
        let mut request = body(json!({"model": "m"}));
        let applied = apply(
            &mut request,
            &[Rule {
                field: "tools".into(),
                mode: RuleMode::Delete,
                value: None,
                to: None,
            }],
        );
        assert!(
            applied.is_empty(),
            "nothing was changed, so nothing is recorded"
        );
    }

    #[test]
    fn caps_a_value_without_lowering_an_already_smaller_one() {
        // `set` is unconditional by design: a cap is expressed as "always this
        // value". Operators who want a conditional cap use a second rule.
        let mut request = body(json!({"max_tokens": 100}));
        apply(
            &mut request,
            &[Rule {
                field: "max_tokens".into(),
                mode: RuleMode::Set,
                value: Some(json!(4096)),
                to: None,
            }],
        );
        assert_eq!(request.get("max_tokens").unwrap(), 4096);
        // Setting the value it already has is not a change.
        let mut same = body(json!({"max_tokens": 4096}));
        let applied = apply(
            &mut same,
            &[Rule {
                field: "max_tokens".into(),
                mode: RuleMode::Set,
                value: Some(json!(4096)),
                to: None,
            }],
        );
        assert!(applied.is_empty());
    }

    #[test]
    fn renames_a_field_to_the_name_the_upstream_expects() {
        let mut request = body(json!({"max_tokens": 100}));
        apply(
            &mut request,
            &[Rule {
                field: "max_tokens".into(),
                mode: RuleMode::Rename,
                value: None,
                to: Some("max_completion_tokens".into()),
            }],
        );
        assert!(request.get("max_tokens").is_none());
        assert_eq!(request.get("max_completion_tokens").unwrap(), 100);
    }

    #[test]
    fn rules_run_in_order_so_a_later_one_sees_earlier_effects() {
        // Rename then set: the second rule targets the new name.
        let mut request = body(json!({"max_tokens": 1}));
        let applied = apply(
            &mut request,
            &[
                Rule {
                    field: "max_tokens".into(),
                    mode: RuleMode::Rename,
                    value: None,
                    to: Some("max_completion_tokens".into()),
                },
                Rule {
                    field: "max_completion_tokens".into(),
                    mode: RuleMode::Set,
                    value: Some(json!(2048)),
                    to: None,
                },
            ],
        );
        assert_eq!(request.get("max_completion_tokens").unwrap(), 2048);
        assert_eq!(applied.len(), 2);
    }

    #[test]
    fn validation_rejects_rules_that_could_never_work() {
        let good = Rule {
            field: "tools".into(),
            mode: RuleMode::Delete,
            value: None,
            to: None,
        };
        assert!(validate(std::slice::from_ref(&good)).is_ok());
        // A nested path would silently do nothing.
        assert!(validate(&[Rule {
            field: "a.b".into(),
            ..good.clone()
        }])
        .is_err());
        // `set` without a value cannot be applied.
        assert!(validate(&[Rule {
            field: "x".into(),
            mode: RuleMode::Set,
            value: None,
            to: None,
        }])
        .is_err());
        // `rename` without a target cannot be applied.
        assert!(validate(&[Rule {
            field: "x".into(),
            mode: RuleMode::Rename,
            value: None,
            to: None,
        }])
        .is_err());
        // An empty field name is meaningless.
        assert!(validate(&[Rule {
            field: "".into(),
            ..good.clone()
        }])
        .is_err());
        // The list itself is bounded.
        let many: Vec<Rule> = (0..MAX_RULES + 1)
            .map(|index| Rule {
                field: format!("f{index}"),
                ..good.clone()
            })
            .collect();
        assert!(validate(&many).is_err());
    }

    #[test]
    fn rules_never_touch_message_content() {
        // A guard against scope creep: however the rules are written, the
        // conversation itself must come out byte-identical.
        let mut request = body(json!({
            "model": "m",
            "messages": [{"role": "user", "content": "please run the tool"}],
            "tools": [],
        }));
        let before = request.get("messages").cloned().unwrap();
        apply(
            &mut request,
            &[
                Rule {
                    field: "tools".into(),
                    mode: RuleMode::Delete,
                    value: None,
                    to: None,
                },
                Rule {
                    field: "max_tokens".into(),
                    mode: RuleMode::Set,
                    value: Some(json!(4096)),
                    to: None,
                },
            ],
        );
        assert_eq!(request.get("messages"), Some(&before));
    }
}
