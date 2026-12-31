use std::{borrow::Cow, collections::VecDeque};

use anyhow::{Context, Result as AnyResult};
use serde_json::{Value, json};
use tracing::{instrument, warn};

use crate::models::{Article, Candidate, LlmAction};
use crate::prefix;
use crate::report::{RunMetrics, RunReport};

use super::{
    groq::{Groq, Stage},
    schema,
};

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

impl Groq<'_> {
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
                self.run(stage, &input, metrics, |text| parse(text, chunk))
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
    pub async fn process(&mut self, items: &[Article]) -> RunReport {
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
            output.record(chunk, batch);
        }
        output
    }
}

#[cfg(test)]
#[path = "llm_test.rs"]
mod tests;
