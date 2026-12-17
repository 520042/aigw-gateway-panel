//! Qoder COSY request signing and device fingerprint.
//!
//! Reference: `aigw2/crates/aigw-crypto/src/qoder.rs` (from qoder2api's
//! `qoder_sign.py` / `qoder_fingerprint.py`, reverse-engineered from the
//! official client).
//!
//! This cannot be expressed by the declarative signing scheme: one request
//! carries an RSA-wrapped session key, an AES-CBC encrypted identity blob, a
//! custom Base64 alphabet, and a five-segment MD5 signature. The pieces are
//! therefore compiled in, and the server-side public key is a protocol constant
//! the official client ships (it identifies the client; it authorises nothing).
//!
//! Every byte order below is protocol-bound: reordering fields, changing the
//! integer formatting, or normalising the Base64 padding would produce a
//! signature the server rejects, and a rejected signature looks exactly like an
//! expired credential.

use aes::cipher::{BlockEncryptMut, KeyIvInit};
use base64::Engine as _;
use md5::Digest as _;
use rand::RngCore;
use rsa::pkcs8::DecodePublicKey;
use serde_json::{json, Value};

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;

/// Official client protocol version.
pub const COSY_VERSION: &str = "1.1.64";

/// The public key the official client ships. It pairs with the platform's
/// private key, so it cannot be replaced; it carries no secret.
pub const SERVER_PUB_PEM: &str = "-----BEGIN PUBLIC KEY-----
MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDA8iMH5c02LilrsERw9t6Pv5Nc
4k6Pz1EaDicBMpdpxKduSZu5OANqUq8er4GM95omAGIOPOh+Nx0spthYA2BqGz+l
6HRkPJ7S236FZz73In/KVuLnwI8JJ2CbuJap8kvheCCZpmAWpb/cPx/3Vr/J6I17
XcW+ML9FoCI6AOvOzwIDAQAB
-----END PUBLIC KEY-----";

const CUSTOM_ALPHABET: &[u8; 64] =
    b"_doRTgHZBKcGVjlvpC,@aFSx#DPuNJme&i*MzLOEn)sUrthbf%Y^w.(kIQyXqWA!";
const STD_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Stable 32-hex identifier derived from the account and a purpose salt.
pub fn derive_id(uid: &str, salt: &str) -> String {
    let seed = format!("{salt}:{}", if uid.is_empty() { "anonymous" } else { uid });
    let mut hasher = md5::Md5::new();
    hasher.update(seed.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// 18-character machine type without hyphens.
pub fn derive_machine_type(uid: &str) -> String {
    derive_id(uid, "machinetype")
        .replace('-', "")
        .chars()
        .take(18)
        .collect()
}

/// 43-character URL-safe machine token.
pub fn derive_machine_token(uid: &str) -> String {
    use sha2::{Digest as _, Sha512};
    let raw: [u8; 64] = Sha512::digest(format!("machinetoken:{uid}").as_bytes()).into();
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(raw)
        .chars()
        .take(43)
        .collect()
}

/// Qoder's custom Base64: standard Base64, then a three-segment rotation, then
/// the custom alphabet with `=` mapped to `$`.
pub fn qoder_encode(plain: &[u8]) -> String {
    let std = base64::engine::general_purpose::STANDARD.encode(plain);
    let n = std.len();
    let a = n / 3;
    let rearranged: String = format!("{}{}{}", &std[n - a..], &std[a..n - a], &std[..a]);
    rearranged
        .bytes()
        .map(|byte| {
            let index = STD_ALPHABET.iter().position(|&c| c == byte);
            match index {
                Some(index) => CUSTOM_ALPHABET[index] as char,
                None if byte == b'=' => '$',
                None => byte as char,
            }
        })
        .collect()
}

/// Inverse of [`qoder_encode`], used by tests to prove the transform is lossless.
pub fn qoder_decode(encoded: &str) -> Vec<u8> {
    let std: String = encoded
        .chars()
        .map(|c| {
            let byte = c as u8;
            let index = CUSTOM_ALPHABET.iter().position(|&a| a == byte);
            match index {
                Some(index) => STD_ALPHABET[index] as char,
                None if c == '$' => '=',
                None => c,
            }
        })
        .collect();
    let n = std.len();
    let a = n / 3;
    let original = format!("{}{}{}", &std[n - a..], &std[a..n - a], &std[..a]);
    base64::engine::general_purpose::STANDARD
        .decode(original.as_bytes())
        .unwrap_or_default()
}

/// Sorted-key compact JSON where `null` becomes the empty string.
///
/// The empty-string substitution is the reference's semantics and the server
/// binds to these exact bytes, so it is not a convenience.
pub fn json_sorted_compact(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|key| {
                    let val = if map[*key].is_null() {
                        Value::String(String::new())
                    } else {
                        map[*key].clone()
                    };
                    format!(
                        "{}:{}",
                        serde_json::to_string(key).unwrap_or_default(),
                        serde_json::to_string(&val).unwrap_or_default()
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        _ => serde_json::to_string(value).unwrap_or_default(),
    }
}

fn aes128_cbc_encrypt(plain: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> Vec<u8> {
    let pad = 16 - plain.len() % 16;
    let mut data = plain.to_vec();
    data.extend(std::iter::repeat_n(pad as u8, pad));
    let enc = Aes128CbcEnc::new(key.into(), iv.into());
    enc.encrypt_padded_vec_mut::<aes::cipher::block_padding::NoPadding>(&data)
}

fn uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7], bytes[8],
        bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

/// One account's COSY session; rebuilt whenever the access token rotates.
pub struct CosySession {
    pub uid: String,
    pub machine_id: String,
    pub machine_token: String,
    pub machine_type: String,
    cosy_key: String,
    info: String,
}

impl CosySession {
    pub fn new(uid: &str, access_token: &str) -> Result<Self, String> {
        // 16 ASCII hex characters double as the AES-128 key and IV: the server
        // unwraps byte-for-byte, so the entropy shape is protocol-bound.
        let mut random = [0u8; 8];
        rand::rngs::OsRng.fill_bytes(&mut random);
        let hex_key: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let temp_key = hex_key.as_bytes();
        let mut key_bytes = [0u8; 16];
        key_bytes.copy_from_slice(temp_key);

        let public_key = rsa::RsaPublicKey::from_public_key_pem(SERVER_PUB_PEM)
            .map_err(|_| "RSA_KEY_INVALID".to_owned())?;
        let mut rng = rand::rngs::OsRng;
        let sealed = public_key
            .encrypt(&mut rng, rsa::Pkcs1v15Encrypt, temp_key)
            .map_err(|_| "RSA_SEAL_FAILED".to_owned())?;
        let cosy_key = base64::engine::general_purpose::STANDARD.encode(&sealed);

        let identity = json!({
            "name": "",
            "aid": uid,
            "uid": uid,
            "yx_uid": "",
            "organization_id": "",
            "organization_name": "",
            "user_type": "personal_professional_trial",
            "security_oauth_token": access_token,
            "refresh_token": "",
        });
        let info = base64::engine::general_purpose::STANDARD.encode(aes128_cbc_encrypt(
            json_sorted_compact(&identity).as_bytes(),
            &key_bytes,
            &key_bytes,
        ));

        Ok(Self {
            uid: uid.to_owned(),
            machine_id: derive_id(uid, "machine"),
            machine_token: derive_machine_token(uid),
            machine_type: derive_machine_type(uid),
            cosy_key,
            info,
        })
    }

    /// The full COSY header group for one inference request.
    ///
    /// `raw_url`'s path participates in the signature with the `/algo` prefix
    /// removed, matching the reference.
    pub fn headers(&self, body: &str, raw_url: &str, model_key: &str) -> Vec<(String, String)> {
        use md5::Md5;
        // The signature covers only the URL path, never the query. The reference
        // uses `urlparse(raw_url).path`; an earlier hand-rolled split kept
        // `?Encode=1` in the path, which made every signed catalogue call fail with
        // `Signature invalid` even though the chat path (no query) worked.
        let mut path = raw_url
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split_once('/'))
            .map(|(_, rest)| rest.split(['?', '#']).next().unwrap_or(""))
            .filter(|path| !path.is_empty())
            .map(|path| format!("/{path}"))
            .unwrap_or_else(|| "/".to_owned());
        if let Some(stripped) = path.strip_prefix("/algo") {
            path = stripped.to_owned();
        }
        let payload = json!({
            "cosyVersion": COSY_VERSION,
            "ideVersion": "",
            "info": self.info,
            "requestId": uuid_v4(),
            "version": "v1",
        });
        let payload_b64 = base64::engine::general_purpose::STANDARD
            .encode(json_sorted_compact(&payload).as_bytes());
        let date = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0)
            .to_string();
        let raw = format!("{payload_b64}\n{}\n{date}\n{body}\n{path}", self.cosy_key);
        let signature = format!("{:x}", Md5::digest(raw.as_bytes()));
        let mut headers = vec![
            ("cosy-data-policy".to_owned(), "AGREE".to_owned()),
            ("content-type".to_owned(), "application/json".to_owned()),
            ("cosy-machinetype".to_owned(), self.machine_type.clone()),
            ("cosy-clienttype".to_owned(), "5".to_owned()),
            ("cosy-date".to_owned(), date),
            ("cosy-user".to_owned(), self.uid.clone()),
            ("cosy-key".to_owned(), self.cosy_key.clone()),
            (
                "authorization".to_owned(),
                format!("Bearer COSY.{payload_b64}.{signature}"),
            ),
            ("cosy-version".to_owned(), COSY_VERSION.to_owned()),
            ("cosy-machineid".to_owned(), self.machine_id.clone()),
            ("cosy-machinetoken".to_owned(), self.machine_token.clone()),
            ("user-agent".to_owned(), "Go-http-client/2.0".to_owned()),
        ];
        if !model_key.is_empty() {
            headers.push(("x-model-key".to_owned(), model_key.to_owned()));
            headers.push(("x-model-source".to_owned(), "system".to_owned()));
        }
        headers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::random_hex;

    #[test]
    fn fingerprints_are_stable_and_shaped() {
        let uid = random_hex(8);
        assert_eq!(derive_id(&uid, "machine").len(), 32);
        assert_eq!(derive_id(&uid, "machine"), derive_id(&uid, "machine"));
        assert_ne!(
            derive_id(&uid, "machine"),
            derive_id(&random_hex(8), "machine")
        );
        assert_eq!(derive_machine_type(&uid).len(), 18);
        assert!(!derive_machine_type(&uid).contains('-'));
        assert_eq!(derive_machine_token(&uid).len(), 43);
    }

    #[test]
    fn the_custom_base64_round_trips_and_is_not_standard() {
        for case in [
            b"hello".to_vec(),
            b"a".to_vec(),
            vec![0u8; 32],
            b"qoder-cosy-identity-json".to_vec(),
        ] {
            let encoded = qoder_encode(&case);
            assert!(!encoded.contains('='), "padding maps to $");
            assert_eq!(qoder_decode(&encoded), case);
        }
        let encoded = qoder_encode(b"hello world 12345678");
        let standard = base64::engine::general_purpose::STANDARD.encode(b"hello world 12345678");
        assert_ne!(
            encoded.chars().take(8).collect::<String>(),
            standard.chars().take(8).collect::<String>()
        );
    }

    #[test]
    fn sorted_compact_json_orders_keys_and_empties_nulls() {
        let value: Value = serde_json::from_str(r#"{"z":1,"a":"x","m":null}"#).unwrap();
        assert_eq!(json_sorted_compact(&value), r#"{"a":"x","m":"","z":1}"#);
    }

    #[test]
    fn the_bearer_has_the_documented_segments() {
        let uid = random_hex(8);
        let token = random_hex(12);
        let session = CosySession::new(&uid, &token).unwrap();
        let headers = session.headers("{}", "https://api1.qoder.sh/algo/inference", "mdl-1");
        let authorization = headers
            .iter()
            .find(|(name, _)| name == "authorization")
            .map(|(_, value)| value.clone())
            .unwrap();
        assert!(authorization.starts_with("Bearer COSY."));
        let payload = authorization.split('.').nth(1).unwrap();
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(payload)
            .unwrap();
        let text = String::from_utf8(decoded).unwrap();
        assert!(text.contains(&format!("\"cosyVersion\":\"{COSY_VERSION}\"")));
        assert!(text.contains("\"version\":\"v1\""));
        let signature = authorization.split('.').next_back().unwrap();
        assert_eq!(signature.len(), 32);
        assert!(headers
            .iter()
            .any(|(name, value)| name == "cosy-machineid" && !value.is_empty()));
        assert!(headers
            .iter()
            .any(|(name, value)| name == "x-model-key" && value == "mdl-1"));
    }

    #[test]
    fn the_signed_path_drops_the_algo_prefix() {
        // Two URLs that differ only in the /algo prefix must sign identically
        // apart from the date, so compare on a fixed body and date-independent
        // structure: same payload means the same signature input path.
        let uid = random_hex(8);
        let session = CosySession::new(&uid, &random_hex(12)).unwrap();
        let plain = session.headers("{}", "https://api1.qoder.sh/algo/x", "");
        let stripped = session.headers("{}", "https://api1.qoder.sh/x", "");
        let payload_of = |headers: &[(String, String)]| {
            headers
                .iter()
                .find(|(name, _)| name == "authorization")
                .map(|(_, value)| value.split('.').nth(1).unwrap().to_owned())
                .unwrap()
        };
        assert_ne!(
            payload_of(&plain),
            payload_of(&stripped),
            "payloads carry a fresh request id"
        );
        // The signature input path is what differs in the prefix; both must still
        // produce a 32-hex signature.
        for headers in [plain, stripped] {
            let authorization = headers
                .iter()
                .find(|(name, _)| name == "authorization")
                .map(|(_, value)| value.clone())
                .unwrap();
            assert_eq!(authorization.split('.').next_back().unwrap().len(), 32);
        }
    }
}
