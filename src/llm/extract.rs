use std::{borrow::Cow, collections::VecDeque};

use anyhow::{Context, Result as AnyResult};
use reqwest::Response;
use serde_json::{Value, json};
use tracing::{instrument, warn};

use crate::config::Llm;
use crate::models::{Article, Candidate, LlmAction};
use crate::prefix;
use crate::report::{RunMetrics, RunReport};

use super::{
    client::{Router, Stage},
    groq::{self, Groq},
    schema,
};

/// A single scrape's inference session. Both stages share the same quota state.
pub struct Client<'a> {
    router: Router<'a>,
    provider: Groq<'a>,
}

impl<'a> Client<'a> {
    /// # Errors
    /// Returns an error for unsupported routes or HTTP client setup failures.
    pub fn new(llm: &'a Llm) -> AnyResult<Self> {
        let names = std::iter::once(&llm.model)
            .chain(&llm.fallbacks)
            .map(|m| m.trim());
        Ok(Self {
            router: Router::new(names, false),
            provider: Groq::new(llm)?,
        })
    }

    /// Decode scripted HTTP responses in order using a virtual clock and no network.
    pub fn replay(names: &[&'a str], replies: impl Into<Vec<Response>>) -> Self {
        Self {
            router: Router::new(names.iter().copied(), true),
            provider: Groq::replay(replies),
        }
    }
}

impl Stage {
    pub fn instructions(self) -> (&'static str, &'static str, Value) {
        match self {
            Self::Triage => (
                "triage",
                include_str!("../prompts/triage.txt"),
                schema::triage(),
            ),
            Self::Extraction => (
                "extraction",
                include_str!("../prompts/system.txt"),
                schema::extraction(),
            ),
        }
    }
}
fn triage_payload(items: &[Article]) -> String {
    let rows: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            (
                index,
                prefix(&item.title, 220),
                prefix(item.snippet.as_deref().unwrap_or_default(), 240),
            )
        })
        .collect();
    json!(rows).to_string()
}

// Preserve both the lead and outlet lists near the end of long roundups.
fn evidence(text: &str) -> Cow<'_, str> {
    const MAX: usize = 12_000;
    if text.len() <= MAX {
        return Cow::Borrowed(text);
    }
    let lead = text.floor_char_boundary(MAX / 2);
    let tail = text.ceil_char_boundary(text.len() - MAX / 2);
    format!(
        "{} ... {}",
        text.get(..lead).unwrap_or_default(),
        text.get(tail..).unwrap_or_default()
    )
    .into()
}

fn extraction_payload(chunk: &[&Article]) -> Value {
    let items: Vec<_> = chunk
        .iter()
        .enumerate()
        .map(|(index, item)| {
            json!({
                "sourceIndex": index,
                "title": prefix(&item.title, 220),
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
        self.metrics.selected_without_actions += chunk
            .iter()
            .filter(|article| {
                !batch
                    .iter()
                    .any(|(action_article, _)| action_article.url == article.url)
            })
            .count();
        let mut retry = Vec::new();
        for (article, action) in batch {
            match Candidate::try_new(action, article) {
                Ok(Some(candidate)) => self.candidates.push(candidate),
                Ok(None) => self.metrics.rejected += 1,
                Err(reason) => {
                    self.metrics.rejected += 1;
                    retry.push(article.url.as_str());
                    warn!(%reason, url = %article.url, "retrying incomplete record on next run");
                }
            }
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

impl Client<'_> {
    async fn next_batch<'a, I, T>(
        &mut self,
        stage: Stage,
        pending: &mut VecDeque<&'a [I]>,
        metrics: &mut RunMetrics,
        payload: impl Fn(&[I]) -> String,
        parse: impl Fn(&str, &'a [I]) -> AnyResult<T>,
    ) -> Option<(&'a [I], T)> {
        let limit = match stage {
            Stage::Triage => 16_000,
            Stage::Extraction => 13_000,
        };
        loop {
            let chunk = pending.pop_front()?;
            let input = payload(chunk);
            let result = if input.len() > limit && chunk.len() > 1 {
                Ok(None)
            } else {
                self.router
                    .run(
                        (stage, chunk.len()),
                        |model| groq::prepare(stage, model, &input),
                        async |body| self.provider.attempt(body).await,
                        metrics,
                        |text| parse(text, chunk),
                    )
                    .await
            };
            let error = match result {
                Ok(Some(value)) => return Some((chunk, value)),
                Ok(None) if split(chunk, pending, metrics) => continue,
                Ok(None) => anyhow::anyhow!("single article exceeds model limits"),
                Err(error) => error,
            };
            match stage {
                Stage::Triage => metrics.triage_failures += 1,
                Stage::Extraction => metrics.extraction_failures += 1,
            }
            warn!(?stage, %error, articles=chunk.len(), "batch failed");
        }
    }

    #[instrument(skip_all, fields(total = items.len()))]
    /// Process ranked articles and leave failed batches out of the seen cache.
    pub async fn process(&mut self, items: &[Article]) -> RunReport {
        self.process_inner(items, None).await
    }

    /// Additionally retain raw decisions for the local evaluation runner.
    pub async fn process_observed(
        &mut self,
        items: &[Article],
    ) -> (RunReport, ProcessObservations) {
        let mut observations = ProcessObservations::default();
        let report = self.process_inner(items, Some(&mut observations)).await;
        (report, observations)
    }
    async fn process_inner(
        &mut self,
        items: &[Article],
        mut observer: Option<&mut ProcessObservations>,
    ) -> RunReport {
        let mut output = RunReport {
            articles_new: items.len(),
            ..Default::default()
        };
        let mut articles = Vec::new();
        let mut pending: VecDeque<_> = items.chunks(40).collect();
        while let Some((chunk, indices)) = self
            .next_batch(
                Stage::Triage,
                &mut pending,
                &mut output.metrics,
                triage_payload,
                |text, chunk| schema::parse_verdicts(text, chunk.len()),
            )
            .await
        {
            for (index, item) in chunk.iter().enumerate() {
                if indices.contains(&index) {
                    articles.push(item);
                    if let Some(observations) = observer.as_deref_mut() {
                        observations.triaged_urls.push(item.url.clone());
                    }
                } else {
                    output.processed_urls.push(item.url.clone());
                }
            }
        }
        output.metrics.selected = articles.len();
        let mut pending: VecDeque<_> = articles.chunks(4).collect();
        while let Some((chunk, batch)) = self
            .next_batch(
                Stage::Extraction,
                &mut pending,
                &mut output.metrics,
                |chunk| extraction_payload(chunk).to_string(),
                |text, chunk| attach_sources(schema::parse_actions(text)?, chunk),
            )
            .await
        {
            if let Some(observations) = observer.as_deref_mut() {
                observations.actions.extend(
                    batch
                        .iter()
                        .map(|(article, action)| (article.url.clone(), action.clone())),
                );
            }
            output.record(chunk, batch);
        }
        output
    }
}

#[derive(Debug, Default)]
/// Triage selections and source-linked actions captured before candidate filtering.
pub struct ProcessObservations {
    pub triaged_urls: Vec<String>,
    pub actions: Vec<(String, LlmAction)>,
}

#[cfg(test)]
#[path = "llm_test.rs"]
mod tests;
