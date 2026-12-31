use std::collections::VecDeque;

use anyhow::{Context, Result as AnyResult};
use serde_json::{Value, json};
use tracing::{debug, info, instrument, warn};

use crate::config::Config;
use crate::domain::{Article, Candidate};
use crate::error::Rejection;
use crate::models::LlmAction;
use crate::report::RunMetrics;

use super::{
    groq::{Groq, Stage, TooLarge},
    schema, triage,
};

pub const SYSTEM_PROMPT: &str = include_str!("../prompts/system.txt");

/// The result of an LLM run, including degradation the caller must not ignore.
#[derive(Debug)]
pub struct Extraction {
    pub processed_urls: Vec<String>,
    pub candidates: Vec<Candidate>,
    pub metrics: RunMetrics,
    pub degraded: bool,
}

fn triage_payload(items: &[Article]) -> String {
    let rows: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let title: String = item.title.chars().take(220).collect();
            let snippet: String = item
                .snippet
                .as_deref()
                .unwrap_or_default()
                .chars()
                .take(240)
                .collect();
            (index, title, snippet)
        })
        .collect();
    json!(rows).to_string()
}

// Preserve both the lead and outlet lists near the end of long roundups.
fn evidence(text: &str) -> String {
    const MAX: usize = 12_000;
    if text.len() <= MAX {
        return text.to_owned();
    }
    let lead = text.floor_char_boundary(MAX / 2);
    let tail = text.ceil_char_boundary(text.len() - MAX / 2);
    format!(
        "{} ... {}",
        text.get(..lead).unwrap_or_default(),
        text.get(tail..).unwrap_or_default()
    )
}

fn extraction_payload(chunk: &[&Article]) -> Value {
    let items: Vec<_> = chunk.iter().enumerate().map(|(index,item)| json!({
        "sourceIndex":index, "title":item.title.chars().take(220).collect::<String>(),
        "published":item.published, "snippet":evidence(item.snippet.as_deref().unwrap_or_default())
    })).collect();
    json!({"items":items})
}

fn split<'a, T>(chunk: &'a [T], pending: &mut VecDeque<&'a [T]>, metrics: &mut RunMetrics) -> bool {
    if chunk.len() < 2 {
        return false;
    }
    let (left, right) = chunk.split_at(chunk.len() / 2);
    pending.push_front(right);
    pending.push_front(left);
    metrics.splits += 1;
    true
}

fn absolute<'a>(
    actions: Vec<LlmAction>,
    chunk: &[&'a Article],
) -> AnyResult<Vec<(&'a Article, LlmAction)>> {
    actions
        .into_iter()
        .map(|action| {
            let article = chunk
                .get(action.source_index)
                .context("extraction source index out of range")?;
            Ok((*article, action))
        })
        .collect()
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

fn process_extracted_batch(
    chunk: &[&Article],
    batch: Vec<(&Article, LlmAction)>,
    candidates: &mut Vec<Candidate>,
    metrics: &mut RunMetrics,
    processed: &mut Vec<String>,
) {
    let mut retry = Vec::new();
    for (article, action) in batch {
        match Candidate::try_new(action, article) {
            Ok(candidate) => candidates.push(candidate),
            Err(reason) => {
                metrics.rejected += 1;
                match reason {
                    Rejection::NoCity
                    | Rejection::NoActionDate
                    | Rejection::NoEstablishment
                    | Rejection::QuoteLedEstablishment
                    | Rejection::HeadlineFragment
                    | Rejection::NoSubstantiveDetails => retry.push(article.url.as_str()),
                    Rejection::OutOfScopeCity
                    | Rejection::PendingAction
                    | Rejection::ProductNotOutlet
                    | Rejection::RegulatorNotOutlet => {}
                }
                warn!(%reason, url = %article.url, "dropping rejected LLM record");
            }
        }
    }
    for article in chunk {
        if retry.contains(&article.url.as_str()) {
            metrics.retry_urls.push(article.url.clone());
        } else {
            processed.push(article.url.clone());
        }
    }
}

#[instrument(skip_all, fields(total = items.len(), model = %config.llm.model))]
pub(crate) async fn extract(config: &Config, items: &[Article]) -> AnyResult<Extraction> {
    let mut client = Groq::new(&config.llm)?;
    let mut metrics = RunMetrics::default();
    let mut processed_urls = Vec::new();
    let mut articles = Vec::new();
    let mut pending: VecDeque<_> = items.chunks(40).collect();
    while let Some(chunk) = pending.pop_front() {
        let input = triage_payload(chunk);
        if input.len() > 16_000 && split(chunk, &mut pending, &mut metrics) {
            continue;
        }
        match client
            .run(Stage::Triage, &input, &mut metrics, |text| {
                triage::parse_verdicts(text, chunk.len())
            })
            .await
        {
            Ok(indices) => partition_batch(chunk, &indices, &mut articles, &mut processed_urls),
            Err(error) if error.is::<TooLarge>() && split(chunk, &mut pending, &mut metrics) => {
                continue;
            }
            Err(error) => {
                metrics.triage_failures += 1;
                warn!(%error,"triage batch failed");
            }
        }
    }
    metrics.selected = articles.len();
    info!(relevant = articles.len(), total = items.len(), "llm triage");

    let mut candidates = Vec::new();
    let mut pending: VecDeque<_> = articles.chunks(4).collect();
    while let Some(chunk) = pending.pop_front() {
        let input = extraction_payload(chunk).to_string();
        if input.len() > 13_000 && split(chunk, &mut pending, &mut metrics) {
            continue;
        }
        match client
            .run(Stage::Extraction, &input, &mut metrics, |text| {
                absolute(schema::parse_actions(text)?, chunk)
            })
            .await
        {
            Ok(batch) => process_extracted_batch(
                chunk,
                batch,
                &mut candidates,
                &mut metrics,
                &mut processed_urls,
            ),
            Err(error) if error.is::<TooLarge>() && split(chunk, &mut pending, &mut metrics) => {
                continue;
            }
            Err(error) => {
                metrics.extraction_failures += 1;
                warn!(%error,"extraction batch failed");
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

#[cfg(test)]
#[path = "llm_test.rs"]
mod tests;
