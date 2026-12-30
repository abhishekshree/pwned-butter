use std::time::Duration;

use anyhow::Result as AnyResult;
use tokio::time::sleep;
use tracing::{debug, info, instrument, warn};

use crate::config::{Config, Llm};
use crate::domain::{Article, Candidate};
use crate::report::RunMetrics;

pub const SYSTEM_PROMPT: &str = include_str!("../prompts/system.txt");

/// Free models truncate long JSON output; keep extraction responses short.
const EXTRACT_BATCH_SIZE: usize = 4;
/// One window per call keeps both the input and output token limits clear.
const TPM_PAUSE: Duration = Duration::from_secs(60);

use super::genai;

/// The result of an LLM run, including degradation the caller must not ignore.
#[derive(Debug)]
pub struct Extraction {
    pub processed_urls: Vec<String>,
    pub candidates: Vec<Candidate>,
    pub metrics: RunMetrics,
    pub degraded: bool,
}

fn models_for(llm: &Llm) -> Vec<String> {
    let mut models = Vec::new();
    for name in std::iter::once(&llm.model).chain(&llm.fallbacks) {
        let model = format!("groq::{name}");
        if !models.contains(&model) {
            models.push(model);
        }
    }
    models
}

fn partition_batch<'a>(
    chunk: &'a [Article],
    indices: &[usize],
    kept: &mut Vec<&'a Article>,
    processed: &mut Vec<String>,
) {
    for (index, item) in chunk.iter().enumerate() {
        if indices.binary_search(&index).is_ok() {
            kept.push(item);
        } else {
            processed.push(item.url.clone());
        }
    }
}

#[instrument(skip_all, fields(total = items.len(), model = %config.llm.model))]
pub(crate) async fn extract(config: &Config, items: &[Article]) -> AnyResult<Extraction> {
    let client = genai::client(&config.llm)?;
    let models = models_for(&config.llm);
    let mut metrics = RunMetrics::default();
    let mut processed_urls = Vec::new();
    let mut articles = Vec::new();
    // Bound the input per minute even when the feed fills all 100 slots.
    'batches: for (batch, chunk) in items.chunks(40).enumerate() {
        if batch > 0 {
            sleep(TPM_PAUSE).await;
        }
        for model in &models {
            let (result, calls) = genai::triage_batch(&client, model, chunk).await;
            metrics.triage_calls += calls;
            match result {
                Ok(indices) => {
                    partition_batch(chunk, &indices, &mut articles, &mut processed_urls);
                    continue 'batches;
                }
                Err(error) => warn!(model, %error, "triage model failed"),
            }
        }
        metrics.triage_failures += 1;
    }
    info!(relevant = articles.len(), total = items.len(), "llm triage");

    let mut candidates = Vec::new();
    for (batch_no, chunk) in articles.chunks(EXTRACT_BATCH_SIZE).enumerate() {
        sleep(TPM_PAUSE).await;
        let (result, calls) = genai::extract_batch(&client, chunk, &models).await;
        metrics.extraction_calls += calls;
        match result {
            Ok(batch) => {
                processed_urls.extend(chunk.iter().map(|item| item.url.clone()));
                for (article, action) in batch {
                    let action = genai::sanitize_action(action);
                    match Candidate::try_new(action, article) {
                        Ok(candidate) => candidates.push(candidate),
                        Err(rejection) => {
                            metrics.rejected += 1;
                            warn!(reason = %rejection, url = %article.url, "dropping rejected LLM record");
                        }
                    }
                }
            }
            Err(error) => {
                metrics.extraction_failures += 1;
                warn!(
                    batch = batch_no,
                    error = %format!("{error:#}"),
                    "llm batch failed"
                );
            }
        }
    }
    info!(
        candidates = candidates.len(),
        failed_batches = metrics.extraction_failures,
        "llm extraction done"
    );
    for candidate in &candidates {
        debug!(
            establishment = %candidate.establishment,
            city = candidate.city.as_str(),
            action_type = %candidate.action_type,
            action_date = %candidate.action_date,
            "record"
        );
    }
    let degraded = metrics.triage_failures + metrics.extraction_failures > 0;
    Ok(Extraction {
        processed_urls,
        candidates,
        metrics,
        degraded,
    })
}

pub(super) fn strip_code_fences(s: &str) -> String {
    let s = s.trim();
    let Some(body) = s.strip_prefix("```") else {
        return s.to_string();
    };
    let body = body.trim_suffix("```").trim();
    match body.split_once('\n') {
        Some((_lang, rest)) => rest.trim().to_string(),
        None => body.to_string(),
    }
}

#[cfg(test)]
#[path = "llm_test.rs"]
mod tests;
