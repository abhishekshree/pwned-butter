use anyhow::{Context, Result as AnyResult, ensure};

use super::extract::strip_code_fences;

pub(crate) const TRIAGE_PROMPT: &str = include_str!("../prompts/triage.txt");

pub(crate) fn parse_verdicts(text: &str, count: usize) -> AnyResult<Vec<usize>> {
    let mut indices: Vec<usize> =
        serde_json::from_str(&strip_code_fences(text)).context("invalid triage indices")?;
    ensure!(indices.iter().all(|&i| i < count), "unknown triage source");
    indices.sort_unstable();
    indices.dedup();
    Ok(indices)
}

#[cfg(test)]
#[path = "triage_test.rs"]
mod tests;
