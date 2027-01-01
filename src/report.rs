use serde_json::{Value, json};

use crate::models::Candidate;

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct RunMetrics {
    pub triage_calls: usize,
    pub extraction_calls: usize,
    pub selected: usize,
    pub selected_without_actions: usize,
    pub fallbacks: usize,
    pub retries: usize,
    pub attempts: usize,
    pub wait_seconds: f64,
    pub elapsed_seconds: f64,
    pub invalid_responses: usize,
    pub input_tokens: usize,
    pub output_tokens: usize,
    pub attempts_by_model: std::collections::BTreeMap<String, usize>,
    pub failures: std::collections::BTreeMap<String, usize>,
    pub deferred_seconds: Option<u64>,
    pub estimated_tokens: u64,
    pub splits: usize,
    pub triage_failures: usize,
    pub extraction_failures: usize,
    pub rejected: usize,
    pub retry_urls: Vec<String>,
}

impl RunMetrics {
    #[must_use]
    pub const fn total_calls(&self) -> usize {
        self.triage_calls + self.extraction_calls
    }
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct StageSeconds {
    pub feed_fetch: f64,
    pub article_enrichment: f64,
    pub llm: f64,
    pub database_upsert: f64,
}

#[derive(Debug, Default, serde::Serialize)]
pub struct RunReport {
    pub articles_seen: usize,
    pub articles_new: usize,
    pub processed_urls: Vec<String>,
    pub actions_skipped: usize,
    pub actions_upserted: usize,
    pub web_metrics: Value,
    #[serde(flatten)]
    pub metrics: RunMetrics,
    pub candidates: Vec<Candidate>,
    pub stage_seconds: StageSeconds,
}

impl RunReport {
    #[must_use]
    pub const fn degraded(&self) -> bool {
        self.metrics.triage_failures + self.metrics.extraction_failures > 0
    }

    #[must_use]
    pub const fn zero_candidate_warning(&self) -> bool {
        self.metrics.selected >= 20 && self.candidates.is_empty()
    }

    /// One representation of a run's metrics for the `fetch_runs.details` column.
    #[must_use]
    pub fn to_details(&self) -> Value {
        let mut details = json!(self.metrics);
        details["processed_urls"] = json!(self.processed_urls);
        details["actions_skipped"] = json!(self.actions_skipped);
        details["degraded"] = json!(self.degraded());
        details["zero_candidate_warning"] = json!(self.zero_candidate_warning());
        if !self.web_metrics.is_null() {
            details["web"] = self.web_metrics.clone();
        }
        details["stage_seconds"] = json!(self.stage_seconds);
        details
    }
}
