use serde_json::{Value, json};

#[derive(Debug, Default, Clone)]
pub struct RunMetrics {
    pub triage_calls: usize,
    pub extraction_calls: usize,
    pub selected: usize,
    pub input_tokens: usize,
    pub output_tokens: usize,
    pub fallbacks: usize,
    pub retries: usize,
    pub splits: usize,
    pub triage_failures: usize,
    pub extraction_failures: usize,
    pub rejected: usize,
    pub retry_urls: Vec<String>,
}

impl RunMetrics {
    pub fn total_calls(&self) -> usize {
        self.triage_calls + self.extraction_calls
    }
}

#[derive(Debug, Default, Clone)]
pub struct RunReport {
    pub articles_seen: usize,
    pub articles_new: usize,
    pub processed_urls: Vec<String>,
    pub actions_skipped: usize,
    pub actions_upserted: usize,
    pub metrics: RunMetrics,
    pub degraded: bool,
}

impl RunReport {
    /// One representation of a run's metrics for the `fetch_runs.details` column.
    pub fn to_details(&self) -> Value {
        json!({
            "processed_urls": self.processed_urls,
            "actions_skipped": self.actions_skipped,
            "triage_calls": self.metrics.triage_calls,
            "extraction_calls": self.metrics.extraction_calls,
            "selected": self.metrics.selected,
            "input_tokens": self.metrics.input_tokens,
            "output_tokens": self.metrics.output_tokens,
            "fallbacks": self.metrics.fallbacks,
            "retries": self.metrics.retries,
            "splits": self.metrics.splits,
            "triage_failures": self.metrics.triage_failures,
            "extraction_failures": self.metrics.extraction_failures,
            "rejected": self.metrics.rejected,
            "retry_urls": self.metrics.retry_urls,
            "degraded": self.degraded,
        })
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct StoreOutcome {
    pub inserted: usize,
    pub skipped: usize,
}
