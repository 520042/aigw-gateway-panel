use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerificationSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCheck {
    pub source_id: String,
    pub model: String,
    pub revision: u64,
    pub status: String,
    pub checked_at: u64,
    pub duration_ms: u64,
    pub request_id: String,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationJob {
    pub id: String,
    pub batch_id: String,
    pub source_id: String,
    pub model: String,
    pub revision: u64,
    pub automatic: bool,
    pub status: String,
    pub created_at: u64,
    pub request_id: Option<String>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationBatch {
    pub id: String,
    pub source_id: String,
    pub trigger: String,
    pub status: String,
    pub total: usize,
    pub queued: usize,
    pub running: usize,
    pub completed: usize,
    pub cancelled: usize,
    pub created_at: u64,
    pub jobs: Vec<VerificationJob>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationState {
    pub settings: VerificationSettings,
    pub revision: u64,
    pub checks: Vec<ModelCheck>,
    pub batches: Vec<VerificationBatch>,
    pub automatic_attempts_today: usize,
    pub daily_limit: usize,
}

pub struct ProbeSource {
    pub record: crate::SourceRecord,
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationRequest {
    pub models: Vec<String>,
}
