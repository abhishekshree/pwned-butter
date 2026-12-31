use std::time::Duration;

use anyhow::{Context, Result as AnyResult, bail};
use reqwest::{Client, StatusCode, header::HeaderMap};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};
use tracing::{info, warn};

use super::{extract::CompletionClient, schema};
use crate::config::Llm;
use crate::report::RunMetrics;

const ENDPOINT: &str = "https://api.groq.com/openai/v1/chat/completions";
const MAX_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy)]
pub enum Stage {
    Triage,
    Extraction,
}

impl Stage {
    fn request(self, input: &str) -> Value {
        let (name, prompt, schema, limit) = match self {
            Self::Triage => (
                "triage",
                include_str!("../prompts/triage.txt"),
                schema::triage(),
                256,
            ),
            Self::Extraction => (
                "extraction",
                include_str!("../prompts/system.txt"),
                schema::extraction(),
                960,
            ),
        };
        json!({
            "messages":[{"role":"system","content":prompt},{"role":"user","content":input}],
            "temperature":0, "max_completion_tokens":limit,
            "response_format":{"type":"json_schema","json_schema":{
                "name":name, "strict":true, "schema":schema
            }}
        })
    }
}

fn for_model(mut body: Value, model: &str) -> Value {
    body["model"] = json!(model);
    match model {
        "qwen/qwen3.8-27b" => body["reasoning_effort"] = json!("none"),
        "openai/gpt-oss-120b" | "openai/gpt-oss-20b" => {
            body["reasoning_effort"] = json!("low");
            // GPT-OSS spends part of the completion budget on reasoning.
            body["max_completion_tokens"] =
                if body["response_format"]["json_schema"]["name"] == "triage" {
                    json!(960)
                } else {
                    json!(3328)
                };
        }
        _ => {}
    }
    body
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
    async fn send(
        &mut self,
        client: &Client,
        key: &str,
        body: &Value,
    ) -> AnyResult<Option<Completion>> {
        let response = client
            .post(ENDPOINT)
            .bearer_auth(key)
            .json(body)
            .send()
            .await
            .inspect_err(|_| self.ready = Instant::now() + Duration::from_secs(2))
            .context("send Groq request")?;
        let status = response.status();
        let headers = response.headers();
        if let Some(wait) = retry_delay(status, headers) {
            self.ready = Instant::now() + wait.min(Duration::from_secs(86400));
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

pub struct Groq<'a> {
    client: Client,
    key: &'a str,
    models: Vec<Model<'a>>,
}

impl<'a> Groq<'a> {
    pub fn new(llm: &'a Llm) -> AnyResult<Self> {
        let client = Client::builder()
            .timeout(Duration::from_secs(45))
            .build()
            .context("build Groq client")?;
        let mut models = Vec::<Model>::new();
        for name in std::iter::once(&llm.model).chain(&llm.fallbacks) {
            if !models.iter().any(|model| model.name == name) {
                models.push(Model {
                    name,
                    ready: Instant::now(),
                    budget: None,
                });
            }
        }
        Ok(Self {
            client,
            key: llm.key.expose(),
            models,
        })
    }
}

impl CompletionClient for Groq<'_> {
    async fn run<T>(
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
            .map(|(index, model)| {
                let body = for_model(request.clone(), model.name);
                let tokens =
                    input_tokens + body["max_completion_tokens"].as_u64().unwrap_or_default();
                (index, model, false, body, tokens)
            })
            .collect();
        let mut oversized = false;
        while !pending.is_empty() {
            let now = Instant::now();
            // A ready fallback takes precedence over sleeping through a rate limit.
            pending.sort_by_key(|(index, model, _, _, tokens)| {
                std::cmp::Reverse((model.delay(*tokens, now), *index))
            });
            let Some((index, model, retry, body, tokens)) = pending.pop() else {
                break;
            };
            let delay = model.delay(tokens, now);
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

            let result = match model.send(&self.client, self.key, &body).await {
                Ok(Some(response)) => content(response, metrics),
                Ok(None) => Ok(None),
                Err(error) => {
                    warn!(model = model.name, %error, "Groq call failed");
                    if !retry && model.ready > now + delay {
                        pending.push((index, model, true, body, tokens));
                    }
                    continue;
                }
            };
            match result {
                Ok(Some(text)) => {
                    tracing::debug!(target:"artifact",model=model.name,input,output=%text,"llm_call");
                    match parse(&text) {
                        Ok(value) => return Ok(Some(value)),
                        Err(error) => warn!(model = model.name, %error, "invalid Groq completion"),
                    }
                }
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
