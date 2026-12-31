use std::time::Duration;

use anyhow::{Context, Result as AnyResult, bail};
use reqwest::{Response, StatusCode, header::HeaderMap};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};
use tracing::{info, warn};

use super::schema;
use crate::report::RunMetrics;

pub const ENDPOINT: &str = "https://api.groq.com/openai/v1/chat/completions";
const MAX_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy)]
pub enum Stage {
    Triage,
    Extraction,
}

impl Stage {
    fn request(self, input: &str) -> Value {
        let (name, prompt, schema) = match self {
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
        };
        json!({
            "messages":[{"role":"system","content":prompt},{"role":"user","content":input}],
            "temperature":0, "max_completion_tokens":self.default_limit(),
            "response_format":{"type":"json_schema","json_schema":{
                "name":name, "strict":true, "schema":schema
            }}
        })
    }
    const fn default_limit(self) -> u64 {
        match self {
            Self::Triage => 256,
            Self::Extraction => 960,
        }
    }

    fn limit(self, model: &str) -> u64 {
        // GPT-OSS spends part of the completion budget on reasoning.
        match model {
            "openai/gpt-oss-120b" | "openai/gpt-oss-20b" => match self {
                Self::Triage => 960,
                Self::Extraction => 3328,
            },
            _ => self.default_limit(),
        }
    }

    fn for_model(self, mut body: Value, model: &str) -> Value {
        body["model"] = json!(model);
        body["max_completion_tokens"] = json!(self.limit(model));
        match model {
            "qwen/qwen3.8-27b" => body["reasoning_effort"] = json!("none"),
            "openai/gpt-oss-120b" | "openai/gpt-oss-20b" => body["reasoning_effort"] = json!("low"),
            _ => {}
        }
        body
    }
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
    usage: Usage,
}

#[derive(Deserialize)]
struct Usage {
    prompt_tokens: usize,
    completion_tokens: usize,
}

#[derive(Deserialize)]
struct Choice {
    finish_reason: String,
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    content: Option<String>,
}

fn content(response: Completion, metrics: &mut RunMetrics) -> AnyResult<Option<String>> {
    metrics.input_tokens += response.usage.prompt_tokens;
    metrics.output_tokens += response.usage.completion_tokens;
    let choice = response
        .choices
        .into_iter()
        .next()
        .context("missing Groq choice")?;
    match choice.finish_reason.as_str() {
        "stop" => choice
            .message
            .content
            .filter(|s| !s.trim().is_empty())
            .context("empty completion")
            .map(Some),
        "length" => Ok(None),
        reason => bail!("unexpected finish reason {reason}"),
    }
}

fn header(headers: &HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.parse().ok()
}

struct Model<'a> {
    name: &'a str,
    ready: Instant,
    // Groq reports tokens per minute and remaining capacity on successful calls.
    budget: Option<(Instant, u64, u64)>,
}

impl Model<'_> {
    async fn response(
        &mut self,
        response: reqwest::Result<Response>,
    ) -> AnyResult<Option<Completion>> {
        let response = response
            .inspect_err(|_| self.ready = Instant::now() + Duration::from_secs(2))
            .context("send Groq request")?;
        let status = response.status();
        let headers = response.headers();
        if let Some(wait) = retry_delay(status, headers) {
            self.ready = Instant::now() + wait.min(Duration::from_hours(24));
            bail!("Groq HTTP {status}, retry after {wait:?}");
        }
        if status == StatusCode::PAYLOAD_TOO_LARGE {
            return Ok(None);
        }
        if !status.is_success() {
            bail!("Groq HTTP {status}");
        }
        self.budget = header(headers, "x-ratelimit-limit-tokens")
            .filter(|&n| n > 0)
            .zip(header(headers, "x-ratelimit-remaining-tokens"))
            .map(|(limit, left)| (Instant::now(), limit, left));
        let result = response
            .json::<Completion>()
            .await
            .context("decode Groq response")?;
        info!(
            model = self.name,
            input_tokens = result.usage.prompt_tokens,
            output_tokens = result.usage.completion_tokens,
            finish_reason = ?result.choices.first().map(|choice| &choice.finish_reason),
            "Groq response"
        );
        Ok(Some(result))
    }

    fn delay(&self, tokens: u64, now: Instant) -> Duration {
        let cooldown = self.ready.saturating_duration_since(now);
        let Some((at, limit, remaining)) = self.budget else {
            return cooldown;
        };
        let deficit = tokens.min(limit).saturating_sub(remaining);
        let refill = Duration::from_millis((deficit.saturating_mul(60_000)).div_ceil(limit));
        cooldown.max(refill.saturating_sub(now.duration_since(at)))
    }
}

fn retry_delay(status: StatusCode, headers: &HeaderMap) -> Option<Duration> {
    let default = match status.as_u16() {
        429 => 60,
        408 | 500..=599 => 2,
        _ => return None,
    };
    Some(Duration::from_secs(
        header(headers, "retry-after").unwrap_or(default),
    ))
}

pub struct Groq<'a, F> {
    send: F,
    models: Vec<Model<'a>>,
}

impl<'a, F: AsyncFnMut(&Value) -> reqwest::Result<Response>> Groq<'a, F> {
    pub fn new(names: impl IntoIterator<Item = &'a str>, send: F) -> Self {
        let mut models = Vec::<Model>::new();
        for name in names {
            if !models.iter().any(|model| model.name == name) {
                models.push(Model {
                    name,
                    ready: Instant::now(),
                    budget: None,
                });
            }
        }
        Self { send, models }
    }

    /// None means a model hit a size limit and no fallback succeeded.
    pub async fn run<T>(
        &mut self,
        stage: Stage,
        input: &str,
        metrics: &mut RunMetrics,
        parse: impl Fn(&str) -> AnyResult<T>,
    ) -> AnyResult<Option<T>> {
        let request = stage.request(input);
        // Approximate English input, including prompt and schema, plus output headroom.
        let input_tokens = u64::try_from(request.to_string().len())?.div_ceil(3);
        let mut pending: Vec<_> = self
            .models
            .iter_mut()
            .enumerate()
            .map(|(index, model)| (index, model, false))
            .collect();
        let mut oversized = false;
        loop {
            let now = Instant::now();
            // Prefer a ready fallback to sleeping. Break ties by configuration order.
            let next = pending
                .iter()
                .enumerate()
                .map(|(slot, (index, model, _))| {
                    let tokens = input_tokens + stage.limit(model.name);
                    (model.delay(tokens, now), *index, slot)
                })
                .min();
            let Some((delay, index, slot)) = next else {
                break;
            };
            let (_, model, retry) = pending.swap_remove(slot);
            if delay > MAX_WAIT {
                break;
            }
            if !delay.is_zero() {
                sleep(delay).await;
            }
            match stage {
                Stage::Triage => metrics.triage_calls += 1,
                Stage::Extraction => metrics.extraction_calls += 1,
            }
            if retry {
                metrics.retries += 1;
            } else if index > 0 {
                metrics.fallbacks += 1;
            }

            let body = stage.for_model(request.clone(), model.name);
            let response = (self.send)(&body).await;
            let result = match model.response(response).await {
                Ok(Some(response)) => content(response, metrics),
                Ok(None) => Ok(None),
                Err(error) => {
                    warn!(model = model.name, %error, "Groq call failed");
                    if !retry && model.ready > now + delay {
                        pending.push((index, model, true));
                    }
                    continue;
                }
            };
            let decode = |text: String| {
                tracing::debug!(target: "artifact", model = model.name, input, output = %text, "llm_call");
                parse(&text)
            };
            match result.and_then(|text| text.map(decode).transpose()) {
                Ok(Some(value)) => return Ok(Some(value)),
                Ok(None) => {
                    oversized = true;
                    warn!(
                        model = model.name,
                        ?stage,
                        "Groq input or output limit reached"
                    );
                }
                Err(error) => warn!(model = model.name, %error, "invalid Groq completion"),
            }
        }
        if oversized {
            return Ok(None);
        }
        bail!("no Groq model completed the batch")
    }
}

#[cfg(test)]
#[path = "groq_test.rs"]
mod tests;
