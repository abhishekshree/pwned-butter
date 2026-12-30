use anyhow::{Context, Result as AnyResult};
use serde::Deserialize;

use super::extract::strip_code_fences;

pub(crate) const TRIAGE_PROMPT: &str = include_str!("../prompts/triage.txt");

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Verdict {
    pub(crate) source_index: usize,
    #[serde(default)]
    pub(crate) reason: Option<String>,
}

pub(crate) fn parse_verdicts(text: &str) -> AnyResult<Vec<Verdict>> {
    let text = strip_code_fences(text);
    serde_json::from_str(&text).context("invalid triage verdicts")
}

#[cfg(test)]
#[path = "triage_test.rs"]
mod tests;
