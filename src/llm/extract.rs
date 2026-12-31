use std::{collections::VecDeque, time::Duration};

use anyhow::{Context, Result as AnyResult};
use reqwest::{Client, Response};
use serde_json::{Value, json};
use tracing::{info, instrument, warn};

use crate::config::Llm;
use crate::models::{Article, Candidate, LlmAction};
use crate::report::{RunMetrics, RunReport};

use super::{
    groq::{ENDPOINT, Groq, Stage},
    schema, triage,
};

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
    let items: Vec<_> = chunk
        .iter()
        .enumerate()
        .map(|(index, item)| {
            json!({
                "sourceIndex": index,
                "title": item.title.chars().take(220).collect::<String>(),
                "published": item.published,
                "snippet": evidence(item.snippet.as_deref().unwrap_or_default())
            })
        })
        .collect();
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

fn attach_sources<'a>(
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

impl RunReport {
    fn record(&mut self, chunk: &[&Article], batch: Vec<(&Article, LlmAction)>) {
        let mut retry = Vec::new();
        for (article, action) in batch {
            match Candidate::try_new(action, article) {
                Ok(Some(candidate)) => {
                    tracing::debug!(establishment = %candidate.establishment, city = candidate.city.as_str(),
                        action_type = %candidate.action_type, action_date = %candidate.action_date, "record");
                    self.candidates.push(candidate);
                    continue;
                }
                Ok(None) => {}
                Err(reason) => {
                    retry.push(article.url.as_str());
                    warn!(%reason, url = %article.url, "retrying incomplete record on next run");
                }
            }
            self.metrics.rejected += 1;
        }
        for article in chunk {
            if retry.contains(&article.url.as_str()) {
                self.metrics.retry_urls.push(article.url.clone());
            } else {
                self.processed_urls.push(article.url.clone());
            }
        }
    }
}

#[instrument(skip_all, fields(total = items.len(), model = %llm.model))]
pub async fn extract(llm: &Llm, items: &[Article]) -> AnyResult<RunReport> {
    let client = Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .context("build Groq client")?;
    let models = std::iter::once(&llm.model)
        .chain(&llm.fallbacks)
        .map(String::as_str);
    let mut groq = Groq::new(models, async |body| {
        client
            .post(ENDPOINT)
            .bearer_auth(llm.key.expose())
            .json(body)
            .send()
            .await
    });
    Ok(groq.process(items).await)
}

impl<F: AsyncFnMut(&Value) -> reqwest::Result<Response>> Groq<'_, F> {
    async fn batches<'a, I, T>(
        &mut self,
        stage: Stage,
        items: &'a [I],
        metrics: &mut RunMetrics,
        payload: impl Fn(&[I]) -> String,
        parse: impl Fn(&str, &'a [I]) -> AnyResult<T>,
    ) -> Vec<(&'a [I], T)> {
        let (size, limit) = match stage {
            Stage::Triage => (40, 16_000),
            Stage::Extraction => (4, 13_000),
        };
        let mut pending: VecDeque<_> = items.chunks(size).collect();
        let mut completed = Vec::new();
        while let Some(chunk) = pending.pop_front() {
            let input = payload(chunk);
            let result = if input.len() > limit && chunk.len() > 1 {
                Ok(None)
            } else {
                self.run(stage, &input, metrics, |text| parse(text, chunk))
                    .await
            };
            let error = match result {
                Ok(Some(value)) => {
                    completed.push((chunk, value));
                    continue;
                }
                Ok(None) if split(chunk, &mut pending, metrics) => continue,
                Ok(None) => anyhow::anyhow!("single article exceeds model limits"),
                Err(error) => error,
            };
            match stage {
                Stage::Triage => metrics.triage_failures += 1,
                Stage::Extraction => metrics.extraction_failures += 1,
            }
            warn!(?stage, %error, articles=chunk.len(), "batch failed");
        }
        completed
    }

    async fn process(&mut self, items: &[Article]) -> RunReport {
        let mut output = RunReport {
            articles_new: items.len(),
            ..Default::default()
        };
        let mut articles = Vec::new();
        for (chunk, indices) in self
            .batches(
                Stage::Triage,
                items,
                &mut output.metrics,
                triage_payload,
                |text, chunk| triage::parse_verdicts(text, chunk.len()),
            )
            .await
        {
            for (index, item) in chunk.iter().enumerate() {
                if indices.contains(&index) {
                    articles.push(item);
                } else {
                    output.processed_urls.push(item.url.clone());
                }
            }
        }
        output.metrics.selected = articles.len();
        info!(relevant = articles.len(), total = items.len(), "llm triage");
        for (chunk, batch) in self
            .batches(
                Stage::Extraction,
                &articles,
                &mut output.metrics,
                |chunk| extraction_payload(chunk).to_string(),
                |text, chunk| attach_sources(schema::parse_actions(text)?, chunk),
            )
            .await
        {
            output.record(chunk, batch);
        }
        info!(
            candidates = output.candidates.len(),
            degraded = output.degraded(),
            "llm extraction done"
        );
        output
    }
}

#[cfg(test)]
#[path = "llm_test.rs"]
mod tests;
