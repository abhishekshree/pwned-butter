use std::env::var;

use anyhow::{Context, Result as AnyResult, bail};

use super::SecretString;

/// Groq credentials and model selection.
pub const QWEN: &str = "qwen/qwen3.8-27b";
pub const GPT_OSS: &str = "openai/gpt-oss-120b";

#[derive(Debug)]
pub struct Llm {
    pub key: SecretString,
    pub model: String,
    pub fallbacks: Vec<String>,
}

pub fn database_url() -> AnyResult<SecretString> {
    secret("DATABASE_URL")
}

impl Llm {
    pub fn from_env() -> AnyResult<Self> {
        let model = var("GROQ_MODEL").unwrap_or_else(|_| QWEN.into());
        let fallbacks = var("GROQ_FALLBACKS").unwrap_or_else(|_| GPT_OSS.into());
        Ok(Self {
            key: secret("GROQ_API_KEY")?,
            model: non_empty("GROQ_MODEL", model)?,
            fallbacks: fallbacks
                .split(',')
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_owned)
                .collect(),
        })
    }
}

fn secret(name: &str) -> AnyResult<SecretString> {
    let value = var(name).with_context(|| format!("{name} is not set"))?;
    Ok(SecretString::new(non_empty(name, value)?))
}

fn non_empty(name: &str, value: String) -> AnyResult<String> {
    if value.trim().is_empty() {
        bail!("{name} must not be empty");
    }
    Ok(value)
}
