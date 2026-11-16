//! Request signing for upstreams that authenticate with a computed signature.
//!
//! Several platforms do not accept a plain bearer token: they expect a signature
//! derived from the request itself, placed in a header or a query parameter. The
//! algorithm differs per platform, but the *shape* does not:
//!
//! ```text
//! build a canonical string from selected parts (method, path, timestamp, body…)
//!   → HMAC or plain SHA-256 it with a key
//!   → hex or base64 encode
//!   → place it in a header or query parameter
//! ```
//!
//! So the framework is: a small recipe describing *what goes into the canonical
//! string* and *where the result goes*, plus the encodings. A platform becomes a
//! declaration instead of a bespoke forwarding path.
//!
//! Deliberately not a scripting language. Only the parts seen in real platforms
//! are expressible; anything else must be rejected at load time rather than
//! silently producing a wrong signature — a wrong signature shows up as a 401
//! that looks exactly like an expired credential, which is the worst possible
//! failure mode to debug.
//!
//! ## Why the canonical string is ordered and explicit
//!
//! A signature is only correct if every byte matches what the platform expects.
//! Any implicit ordering, trimming or encoding choice that differs by a byte
//! produces a mismatch. So every component is named explicitly, in the order the
//! recipe lists it, and nothing is normalised unless the recipe says so.

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Which digest produces the signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Algorithm {
    /// HMAC-SHA256. The common case.
    HmacSha256,
    /// Plain SHA-256 of the canonical string. Used when the secret is already
    /// part of the string rather than the key.
    Sha256,
}

/// How the digest bytes become text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Encoding {
    HexLower,
    Base64,
}

impl Encoding {
    fn apply(self, bytes: &[u8]) -> String {
        match self {
            Self::HexLower => bytes.iter().map(|b| format!("{b:02x}")).collect(),
            Self::Base64 => {
                use base64::{engine::general_purpose::STANDARD, Engine};
                STANDARD.encode(bytes)
            }
        }
    }
}

/// One component of the canonical string.
///
/// Uses an *internal* tag (`{ "kind": "method" }`) rather than an external one.
/// An external tag cannot represent `sorted_vars`, whose payload is a list: a
/// top-level list has no key to name the variant with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Part {
    /// Literal text, e.g. a separator or a fixed prefix.
    Literal { value: String },
    /// HTTP method, upper-cased.
    Method,
    /// Request path only, without query.
    Path,
    /// The query string exactly as it will be sent, without a leading `?`.
    Query,
    /// Unix epoch milliseconds as decimal.
    TimestampMs,
    /// Unix epoch milliseconds formatted as `YYYYMMDDTHHMMSSZ` (UTC).
    TimestampCompact,
    /// A named value the caller supplies (the account's own identifiers).
    Var { name: String },
    /// The request body, verbatim.
    Body,
    /// SHA-256 of the body, hex lower case. Used where the body is large and
    /// only its digest is signed.
    BodySha256Hex,
    /// Named variables **sorted by name**, empty values dropped, joined by the
    /// scheme's separator.
    ///
    /// Several platforms build the material from key/value pairs and require
    /// them in dictionary order with blanks omitted. The order is part of the
    /// contract, and getting it wrong yields a signature that fails exactly like
    /// an expired token — which is the worst thing to debug. Expressing the rule
    /// as one part keeps it here instead of in prose.
    SortedVars { names: Vec<String> },
}

/// Where the signature is attached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields, tag = "in")]
pub enum Placement {
    /// A request header.
    Header { name: String },
    /// A query parameter.
    Query { name: String },
}

/// A complete signing recipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SigningScheme {
    pub algorithm: Algorithm,
    pub encoding: Encoding,
    /// Parts joined in this exact order to form the canonical string.
    pub parts: Vec<Part>,
    /// Text inserted between parts. Empty string means "concatenate directly".
    #[serde(default)]
    pub separator: String,
    pub placement: Placement,
    /// Header or query name carrying the key, when the platform wants it there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_placement: Option<Placement>,
    /// Header or query name carrying the timestamp, when the platform wants it
    /// repeated outside the canonical string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_placement: Option<Placement>,
    /// Where the signing key comes from.
    ///
    /// `secret` means the source's own stored credential — the normal case for a
    /// real account. `fixed:<value>` means a published protocol constant: several
    /// platforms sign with a key that ships inside their own client and merely
    /// identifies the client, so it authorises nothing on its own. Naming that
    /// distinction explicitly stops a protocol constant from being mistaken for a
    /// credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_from: Option<String>,
    /// Constant values a scheme's `Var` / `SortedVars` parts can reference.
    ///
    /// These are protocol identifiers (an app id, a function name), not secrets:
    /// they travel inside the platform's own client. Keeping them in the manifest
    /// means a scheme is complete without the operator typing them.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub vars: std::collections::BTreeMap<String, String>,
}

/// Everything the scheme needs to sign one request.
#[derive(Debug, Clone)]
pub struct SignInput<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub body: &'a str,
    /// Values referenced by [`Part::Var`].
    pub vars: Vec<(&'a str, &'a str)>,
    /// Epoch milliseconds. Passed in rather than read from the clock so a test
    /// can pin it — a signature test with a moving timestamp proves nothing.
    pub timestamp_ms: u64,
}

/// What signing produced, ready to attach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Signed {
    /// The canonical string, kept for diagnostics and for asserting against a
    /// known-good implementation.
    pub canonical: String,
    pub signature: String,
    pub placement: Placement,
    pub key: Option<String>,
    pub timestamp: Option<String>,
    /// Where the timestamp goes, when the platform wants it outside the
    /// canonical string. Carried with the result so the caller does not have to
    /// re-read the scheme.
    pub timestamp_placement: Option<Placement>,
    /// Where the key goes, when the platform wants it repeated.
    pub key_placement: Option<Placement>,
    /// The resolved key, for a scheme that places it in the request.
    pub resolved_key: Option<String>,
}

impl SigningScheme {
    /// Validate a scheme before it is ever used.
    ///
    /// Rejecting an unsupported recipe at load time is much cheaper than
    /// discovering it as a 401: a wrong signature and an expired credential look
    /// identical from the outside.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.parts.is_empty() {
            return Err("scheme needs at least one part");
        }
        if self.parts.len() > 16 {
            return Err("scheme has too many parts");
        }
        for part in &self.parts {
            match part {
                Part::Var { name } => {
                    if name.trim().is_empty() || name.len() > 64 {
                        return Err("variable names must be short and non-empty");
                    }
                }
                Part::SortedVars { names } => {
                    if names.is_empty() || names.len() > 16 {
                        return Err("sorted variables need 1..=16 names");
                    }
                    if names
                        .iter()
                        .any(|name| name.trim().is_empty() || name.len() > 64)
                    {
                        return Err("variable names must be short and non-empty");
                    }
                    // A duplicate would make the ordering ambiguous.
                    let mut seen = std::collections::HashSet::new();
                    if !names.iter().all(|name| seen.insert(name)) {
                        return Err("sorted variables must not repeat a name");
                    }
                }
                _ => {}
            }
        }
        placement_name(&self.placement)?;
        if let Some(placement) = &self.key_placement {
            placement_name(placement)?;
        }
        if let Some(placement) = &self.timestamp_placement {
            placement_name(placement)?;
        }
        // Note: a literal-only scheme is accepted. It signs every request
        // identically, so no platform would use one in practice, but it is a
        // legitimate known-answer test — and refusing it here would only push
        // that case into unvalidated code. The check that matters is "not
        // empty", above.

        // A timestamp in the canonical string must also be sent, or the server
        // cannot reconstruct it and the signature cannot be checked.
        let signs_time = self
            .parts
            .iter()
            .any(|part| matches!(part, Part::TimestampMs | Part::TimestampCompact));
        if signs_time && self.timestamp_placement.is_none() {
            return Err("a signed timestamp must also be transmitted");
        }
        Ok(())
    }

    /// Sign one request.
    pub fn sign(&self, input: &SignInput<'_>, key: &str) -> Result<Signed, &'static str> {
        let timestamp = input.timestamp_ms;
        let mut canonical = String::new();
        for (index, part) in self.parts.iter().enumerate() {
            if index > 0 {
                canonical.push_str(&self.separator);
            }
            match part {
                Part::Literal { value } => canonical.push_str(value),
                Part::Method => canonical.push_str(&input.method.to_ascii_uppercase()),
                Part::Path => canonical.push_str(input.path),
                Part::Query => canonical.push_str(input.query),
                Part::TimestampMs => canonical.push_str(&timestamp.to_string()),
                Part::TimestampCompact => canonical.push_str(&compact_timestamp(timestamp)),
                Part::Var { name } => {
                    let value = input
                        .vars
                        .iter()
                        .find(|(candidate, _)| candidate == name)
                        .map(|(_, value)| *value)
                        .ok_or("missing signing variable")?;
                    canonical.push_str(value);
                }
                Part::Body => canonical.push_str(input.body),
                Part::SortedVars { names } => {
                    let timestamp_ms = timestamp.to_string();
                    let mut pairs: Vec<(&str, String)> = Vec::new();
                    for name in names {
                        // `t` is the timestamp under the name several platforms
                        // use for it. Treating it as a variable would force every
                        // manifest to declare a value the framework already
                        // knows, and a manifest cannot compute a timestamp.
                        let value = if name == "t" {
                            timestamp_ms.clone()
                        } else {
                            input
                                .vars
                                .iter()
                                .find(|(candidate, _)| candidate == name)
                                .map(|(_, value)| (*value).to_owned())
                                .ok_or("missing signing variable")?
                        };
                        // Empty values are omitted, not signed as empty: the
                        // reference implementations filter them out, so
                        // including one changes the material.
                        if !value.is_empty() {
                            pairs.push((name.as_str(), value));
                        }
                    }
                    pairs.sort_by(|a, b| a.0.cmp(b.0));
                    canonical.push_str(
                        &pairs
                            .iter()
                            .map(|(_, value)| value.as_str())
                            .collect::<Vec<_>>()
                            .join(&self.separator),
                    );
                }
                Part::BodySha256Hex => {
                    let digest = Sha256::digest(input.body.as_bytes());
                    canonical.push_str(
                        &digest
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<String>(),
                    );
                }
            }
        }
        let signature = match self.algorithm {
            Algorithm::HmacSha256 => {
                let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes())
                    .map_err(|_| "invalid signing key")?;
                mac.update(canonical.as_bytes());
                self.encoding.apply(&mac.finalize().into_bytes())
            }
            Algorithm::Sha256 => {
                // The key is part of the material, so it is appended rather than
                // used as an HMAC key. This mirrors how such platforms sign.
                let mut hasher = Sha256::new();
                hasher.update(canonical.as_bytes());
                hasher.update(key.as_bytes());
                self.encoding.apply(&hasher.finalize())
            }
        };
        Ok(Signed {
            canonical,
            signature,
            placement: self.placement.clone(),
            key: self.key_placement.as_ref().map(|_| key.to_owned()),
            timestamp: self
                .timestamp_placement
                .as_ref()
                .map(|_| timestamp.to_string()),
            timestamp_placement: self.timestamp_placement.clone(),
            key_placement: self.key_placement.clone(),
            resolved_key: self.key_placement.as_ref().map(|_| key.to_owned()),
        })
    }
}

/// A placement's name must be usable as a header or query name.
fn placement_name(placement: &Placement) -> Result<(), &'static str> {
    let name = match placement {
        Placement::Header { name } | Placement::Query { name } => name,
    };
    if name.trim().is_empty() || name.len() > 128 {
        return Err("placement name must be non-empty and short");
    }
    Ok(())
}

/// `YYYYMMDDTHHMMSSZ` in UTC, without pulling in a date library.
fn compact_timestamp(epoch_ms: u64) -> String {
    let seconds = epoch_ms / 1000;
    let (year, month, day) = civil_from_days((seconds / 86_400) as i64);
    let rem = seconds % 86_400;
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Days since the Unix epoch to a civil date (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(ts: u64) -> SignInput<'static> {
        SignInput {
            method: "post",
            path: "/api",
            query: "a=1",
            body: "{\"x\":1}",
            vars: vec![("appid", "abc")],
            timestamp_ms: ts,
        }
    }

    #[test]
    fn hmac_matches_a_published_test_vector() {
        // RFC-style known-answer test: HMAC-SHA256("key", "The quick brown fox…").
        // If this changes, every signature this gateway produces is wrong.
        let scheme = SigningScheme {
            algorithm: Algorithm::HmacSha256,
            encoding: Encoding::HexLower,
            parts: vec![Part::Literal {
                value: "The quick brown fox jumps over the lazy dog".into(),
            }],
            separator: String::new(),
            placement: Placement::Header {
                name: "X-Sig".into(),
            },
            key_placement: None,
            timestamp_placement: None,
            key_from: None,
            vars: std::collections::BTreeMap::new(),
        };
        assert!(scheme.validate().is_ok());
        let signed = scheme.sign(&input(0), "key").unwrap();
        assert_eq!(
            signed.signature,
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
    }

    #[test]
    fn parts_are_joined_in_the_declared_order_with_the_declared_separator() {
        // The canonical string is the signature's input, so its exact bytes are
        // the contract. A separator or an order change must be visible here.
        let scheme = SigningScheme {
            algorithm: Algorithm::HmacSha256,
            encoding: Encoding::HexLower,
            parts: vec![
                Part::Method,
                Part::Path,
                Part::Var {
                    name: "appid".into(),
                },
                Part::TimestampMs,
            ],
            separator: "&".into(),
            placement: Placement::Query {
                name: "sign".into(),
            },
            key_placement: None,
            timestamp_placement: Some(Placement::Query { name: "t".into() }),
            key_from: None,
            vars: std::collections::BTreeMap::new(),
        };
        scheme.validate().unwrap();
        let signed = scheme.sign(&input(1_700_000_000_000), "k").unwrap();
        assert_eq!(signed.canonical, "POST&/api&abc&1700000000000");
        assert_eq!(signed.timestamp.as_deref(), Some("1700000000000"));
    }

    #[test]
    fn a_body_digest_is_signed_instead_of_the_body() {
        let scheme = SigningScheme {
            algorithm: Algorithm::HmacSha256,
            encoding: Encoding::HexLower,
            parts: vec![Part::BodySha256Hex],
            separator: String::new(),
            placement: Placement::Header {
                name: "X-Sig".into(),
            },
            key_placement: None,
            timestamp_placement: None,
            key_from: None,
            vars: std::collections::BTreeMap::new(),
        };
        scheme.validate().unwrap();
        let signed = scheme.sign(&input(0), "k").unwrap();
        // The canonical string is the hex digest of the body, not the body.
        // Asserting the real value is the point: this is the material the
        // signature is computed over, so a change here is a change of protocol.
        let expected: String = Sha256::digest(b"{\"x\":1}")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(signed.canonical, expected);
        assert_eq!(signed.canonical.len(), 64, "a hex SHA-256 is 64 chars");
        assert_ne!(
            signed.canonical, "{\"x\":1}",
            "the body itself is not signed"
        );
    }

    #[test]
    fn compact_timestamp_is_utc_and_round_trips_known_dates() {
        // 2023-11-14T22:13:20Z
        assert_eq!(compact_timestamp(1_700_000_000_000), "20231114T221320Z");
        // The epoch itself.
        assert_eq!(compact_timestamp(0), "19700101T000000Z");
        // A leap day, which naive date maths gets wrong.
        assert_eq!(compact_timestamp(1_709_164_800_000), "20240229T000000Z");
    }

    #[test]
    fn an_unusable_scheme_is_refused_instead_of_producing_a_wrong_signature() {
        let base = SigningScheme {
            algorithm: Algorithm::HmacSha256,
            encoding: Encoding::HexLower,
            parts: vec![Part::Path],
            separator: String::new(),
            placement: Placement::Header {
                name: "X-Sig".into(),
            },
            key_placement: None,
            timestamp_placement: None,
            key_from: None,
            vars: std::collections::BTreeMap::new(),
        };
        assert!(base.validate().is_ok());
        // No parts at all.
        assert!(SigningScheme {
            parts: vec![],
            ..base.clone()
        }
        .validate()
        .is_err());
        // A literal-only scheme is permitted (it is how a known-answer test is
        // written); what must be refused is a scheme with no parts at all.
        assert!(SigningScheme {
            parts: vec![Part::Literal { value: "x".into() }],
            ..base.clone()
        }
        .validate()
        .is_ok());
        // A signed timestamp that is never transmitted cannot be checked.
        assert!(SigningScheme {
            parts: vec![Part::TimestampMs],
            ..base.clone()
        }
        .validate()
        .is_err());
        // An unnamed placement.
        assert!(SigningScheme {
            placement: Placement::Header { name: "".into() },
            ..base.clone()
        }
        .validate()
        .is_err());
        // A missing variable at signing time is an error, not an empty string:
        // an empty component would produce a plausible-looking wrong signature.
        let scheme = SigningScheme {
            parts: vec![Part::Var {
                name: "absent".into(),
            }],
            ..base.clone()
        };
        scheme.validate().unwrap();
        assert!(scheme.sign(&input(0), "k").is_err());
    }

    #[test]
    fn the_joycode_recipe_reproduces_the_reference_signature() {
        // Cross-checked against the main project's implementation
        // (`aigw2/crates/aigw-relay/src/joycode.rs`): the material is the
        // appid / functionId / t values sorted by key, empty ones dropped, joined
        // by `&`, HMAC-SHA256 with the published SIGN_KEY, hex.
        //
        // If this test fails, the JoyCode source would answer 401 — which looks
        // exactly like an expired credential, so it must be caught here instead.
        let scheme = SigningScheme {
            algorithm: Algorithm::HmacSha256,
            encoding: Encoding::HexLower,
            parts: vec![Part::SortedVars {
                names: vec!["appid".into(), "functionId".into(), "t".into()],
            }],
            separator: "&".into(),
            placement: Placement::Query {
                name: "sign".into(),
            },
            key_placement: None,
            timestamp_placement: Some(Placement::Query { name: "t".into() }),
            key_from: None,
            vars: std::collections::BTreeMap::new(),
        };
        scheme.validate().unwrap();
        let timestamp = 1_700_000_000_000u64;
        let signed = scheme
            .sign(
                &SignInput {
                    method: "POST",
                    path: "/api",
                    query: "",
                    body: "{}",
                    // Deliberately out of order and with an empty value, to prove
                    // the sorting and filtering are applied by the framework
                    // rather than by the caller.
                    vars: vec![
                        ("t", "1700000000000"),
                        ("functionId", "chat_completions"),
                        ("appid", "joycode_ide"),
                        ("extra", ""),
                    ],
                    timestamp_ms: timestamp,
                },
                "0691a3f0b37b4a85aeb63ad0fc7db3ed",
            )
            .unwrap();
        // Sorted by key: appid, functionId, t.
        assert_eq!(
            signed.canonical,
            "joycode_ide&chat_completions&1700000000000"
        );
        // The reference implementation's own HMAC over that exact material.
        let mut mac = Hmac::<Sha256>::new_from_slice(b"0691a3f0b37b4a85aeb63ad0fc7db3ed").unwrap();
        mac.update(b"joycode_ide&chat_completions&1700000000000");
        let expected: String = mac
            .finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(signed.signature, expected);
        assert_eq!(signed.timestamp.as_deref(), Some("1700000000000"));
    }

    #[test]
    fn sorted_variables_reject_duplicates_because_order_would_be_ambiguous() {
        let scheme = SigningScheme {
            algorithm: Algorithm::HmacSha256,
            encoding: Encoding::HexLower,
            parts: vec![Part::SortedVars {
                names: vec!["a".into(), "a".into()],
            }],
            separator: "&".into(),
            placement: Placement::Header {
                name: "X-Sig".into(),
            },
            key_placement: None,
            timestamp_placement: None,
            key_from: None,
            vars: std::collections::BTreeMap::new(),
        };
        assert!(scheme.validate().is_err());
    }

    #[test]
    fn a_manifest_shaped_recipe_parses() {
        // The exact shape a manifest declares: flat `sorted_vars`, string unit
        // variants, `{ in = ..., name = ... }` placements.
        let value = serde_json::json!({
            "algorithm": "hmac_sha256",
            "encoding": "hex_lower",
            "separator": "&",
            "parts": [{ "kind": "sorted_vars", "names": ["appid", "functionId", "t"] }],
            "placement": { "in": "query", "name": "sign" },
            "timestamp_placement": { "in": "query", "name": "t" },
            "key_from": "secret"
        });
        let scheme: SigningScheme =
            serde_json::from_value(value).expect("manifest shape must parse");
        assert!(scheme.validate().is_ok());
    }
}
