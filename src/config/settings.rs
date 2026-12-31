use std::env::var;

use anyhow::{Context, Result as AnyResult, bail};

use super::SecretString;

/// Groq credentials and model selection.
#[derive(Debug, Clone)]
pub struct Llm {
    pub key: SecretString,
    pub model: String,
    pub fallbacks: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: SecretString,
    pub llm: Llm,
}

impl Config {
    pub fn from_env() -> AnyResult<Self> {
        let model = var("GROQ_MODEL").unwrap_or_else(|_| "qwen/qwen3.8-27b".into());
        let fallbacks = var("GROQ_FALLBACKS").unwrap_or_else(|_| "openai/gpt-oss-120b".into());
        Ok(Self {
            database_url: secret("DATABASE_URL")?,
            llm: Llm {
                key: secret("GROQ_API_KEY")?,
                model: non_empty("GROQ_MODEL", model)?,
                fallbacks: fallbacks
                    .split(',')
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned)
                    .collect(),
            },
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
