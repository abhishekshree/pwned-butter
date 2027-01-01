use std::time::Duration;

use anyhow::{Context, Result as AnyResult};
use reqwest::{Client, Response, StatusCode, header::HeaderMap};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::{GPT_OSS, Llm, QWEN};

use super::client::{Attempt, Failure, Stage};
use super::quota::QuotaUpdate;

const ENDPOINT: &str = "https://api.groq.com/openai/v1/chat/completions";

pub struct Groq<'a> {
    transport: Transport<'a>,
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
    usage: Option<Usage>,
}
#[derive(Deserialize)]
struct Choice {
    finish_reason: Option<String>,
    message: Message,
}
#[derive(Deserialize)]
struct Message {
    content: Option<String>,
}
#[derive(Deserialize)]
struct Usage {
    prompt_tokens: Option<usize>,
    completion_tokens: Option<usize>,
}

enum Transport<'a> {
    Http(Client, &'a str),
    Replay(std::vec::IntoIter<Response>),
}

impl<'a> Groq<'a> {
    pub fn new(llm: &'a Llm) -> AnyResult<Self> {
        for name in std::iter::once(&llm.model).chain(&llm.fallbacks) {
            anyhow::ensure!(
                matches!(name.trim(), QWEN | GPT_OSS),
                "unsupported Groq model for free strict extraction"
            );
        }
        let client = Client::builder()
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(45))
            .build()
            .context("build Groq client")?;
        Ok(Self {
            transport: Transport::Http(client, llm.key.expose()),
        })
    }

    pub fn replay(replies: impl Into<Vec<Response>>) -> Self {
        Self {
            transport: Transport::Replay(replies.into().into_iter()),
        }
    }

    async fn send(&mut self, body: &Value) -> AnyResult<Response> {
        match &mut self.transport {
            Transport::Http(client, key) => client
                .post(ENDPOINT)
                .bearer_auth(key)
                .json(body)
                .send()
                .await
                .context("send Groq request"),
            Transport::Replay(replies) => replies
                .next()
                .context("unexpected Groq request during replay"),
        }
    }

    pub async fn attempt(&mut self, body: &Value) -> Attempt {
        match self.send(body).await {
            Ok(response) => decode(response).await,
            Err(error) => Attempt::failed(if error.is::<reqwest::Error>() {
                Failure::Transient("transport")
            } else {
                Failure::Rejected("replay exhausted")
            }),
        }
    }
}

pub fn prepare(stage: Stage, model: &str, input: &str) -> (Value, u64) {
    let mut body = request(stage, input);
    let output = set_model(stage, &mut body, model);
    let estimate = (body.to_string().len() as u64).div_ceil(3) + output;
    (body, estimate)
}

fn request(stage: Stage, input: &str) -> Value {
    let (name, prompt, json_schema) = stage.instructions();
    json!({"messages":[{"role":"system","content":prompt},{"role":"user","content":input}],"temperature":0,
        "response_format":{"type":"json_schema","json_schema":{"name":name,"strict":true,"schema":json_schema}}})
}

fn set_model(stage: Stage, body: &mut Value, model: &str) -> u64 {
    let limit = match (stage, model) {
        (Stage::Triage, GPT_OSS) => 960,
        (Stage::Extraction, GPT_OSS) => 3328,
        (Stage::Triage, _) => 256,
        (Stage::Extraction, _) => 960,
    };
    body["model"] = json!(model);
    body["max_completion_tokens"] = json!(limit);
    match model {
        QWEN => body["reasoning_effort"] = json!("none"),
        GPT_OSS => body["reasoning_effort"] = json!("low"),
        _ => {
            body.as_object_mut()
                .map(|fields| fields.remove("reasoning_effort"));
        }
    }
    limit
}

async fn decode(response: Response) -> Attempt {
    let status = response.status();
    let quota = quota_update(response.headers());
    let failure = match status {
        StatusCode::PAYLOAD_TOO_LARGE => Some(Failure::Size("input too large")),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::PAYMENT_REQUIRED => {
            Some(Failure::Credentials)
        }
        StatusCode::TOO_MANY_REQUESTS => Some(Failure::Transient("rate limited")),
        StatusCode::REQUEST_TIMEOUT => Some(Failure::Transient("timeout")),
        s if s.is_server_error() => Some(Failure::Transient("server error")),
        s if !s.is_success() => Some(Failure::Rejected("request rejected")),
        _ => None,
    };
    if let Some(reason) = failure {
        return Attempt {
            quota,
            ..Attempt::failed(reason)
        };
    }
    let Ok(completion) = response.json::<Completion>().await else {
        return Attempt {
            quota,
            ..Attempt::failed(Failure::Malformed)
        };
    };
    let usage = completion
        .usage
        .and_then(|u| Some((u.prompt_tokens?, u.completion_tokens?)));
    let result = match completion.choices.into_iter().next() {
        Some(choice) if choice.finish_reason.as_deref() == Some("length") => {
            Err(Failure::Size("output truncated"))
        }
        Some(choice) if choice.finish_reason.as_deref() == Some("stop") => choice
            .message
            .content
            .filter(|text| !text.trim().is_empty())
            .ok_or(Failure::Malformed),
        _ => Err(Failure::Malformed),
    };
    Attempt {
        result,
        usage,
        quota,
    }
}

fn quota_update(headers: &HeaderMap) -> QuotaUpdate {
    QuotaUpdate {
        token_limit: integer(headers, "x-ratelimit-limit-tokens"),
        tokens_remaining: integer(headers, "x-ratelimit-remaining-tokens"),
        token_reset: duration(headers, "x-ratelimit-reset-tokens"),
        requests_remaining: integer(headers, "x-ratelimit-remaining-requests"),
        request_reset: duration(headers, "x-ratelimit-reset-requests"),
        retry_after: duration(headers, "retry-after"),
    }
}

fn integer(headers: &HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.parse().ok()
}

fn duration(headers: &HeaderMap, name: &str) -> Option<Duration> {
    let raw = headers.get(name)?.to_str().ok()?.trim();
    if raw.is_empty() {
        return None;
    }
    if name == "retry-after"
        && let Ok(seconds) = raw.parse::<u64>()
    {
        return Some(Duration::from_secs(seconds));
    }
    let mut rest = raw;
    let mut total = 0.0;
    while !rest.is_empty() {
        let (number, units) = rest.split_at(rest.find(|c: char| c.is_ascii_alphabetic())?);
        let value = number.parse::<f64>().ok()?;
        let (scale, tail) = [("ms", 0.001), ("s", 1.0), ("m", 60.0), ("h", 3600.0)]
            .into_iter()
            .find_map(|(unit, scale)| units.strip_prefix(unit).map(|tail| (scale, tail)))?;
        if value < 0.0 {
            return None;
        }
        total = value.mul_add(scale, total);
        rest = tail;
    }
    Duration::try_from_secs_f64(total).ok()
}

#[cfg(test)]
#[path = "groq_test.rs"]
mod tests;
