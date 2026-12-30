//! Optional timeout for receiving upstream response headers.
use std::time::Duration;

pub const ENV_NAME: &str = "GATEWAY_FIRST_BYTE_TIMEOUT_MS";
pub const DEFAULT_MS: u64 = 0;
pub const MAX_MS: u64 = 600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirstByteTimeout {
    duration: Duration,
}

impl Default for FirstByteTimeout {
    fn default() -> Self {
        Self::from_millis(DEFAULT_MS)
    }
}

impl FirstByteTimeout {
    pub fn from_millis(ms: u64) -> Self {
        Self {
            duration: Duration::from_millis(ms.min(MAX_MS)),
        }
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let Some(raw) = lookup(ENV_NAME) else {
            return Self::default();
        };
        match raw.trim().parse::<u64>() {
            Ok(ms) => Self::from_millis(ms),
            Err(_) => {
                eprintln!("first_byte_timeout_invalid value={raw} default_kept=true");
                Self::default()
            }
        }
    }

    pub fn from_env() -> Self {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn duration(self) -> Option<Duration> {
        (self.duration > Duration::ZERO).then_some(self.duration)
    }

    pub fn millis(self) -> u64 {
        self.duration.as_millis() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_is_default_off_without_environment() {
        let timeout = FirstByteTimeout::from_lookup(|_| None);
        assert_eq!(timeout.millis(), 0);
        assert_eq!(timeout.duration(), None);
    }

    #[test]
    fn lookup_parses_and_caps_without_touching_environment() {
        assert_eq!(FirstByteTimeout::from_lookup(|_| Some("200".into())).millis(), 200);
        assert_eq!(FirstByteTimeout::from_lookup(|_| Some("999999".into())).millis(), MAX_MS);
        assert_eq!(FirstByteTimeout::from_lookup(|_| Some("bad".into())).millis(), 0);
    }
}
