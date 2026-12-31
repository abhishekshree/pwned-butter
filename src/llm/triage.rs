use anyhow::{Context, Result as AnyResult, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TriageResponse {
    indices: Vec<usize>,
}

pub fn parse_verdicts(text: &str, count: usize) -> AnyResult<Vec<usize>> {
    let response: TriageResponse = serde_json::from_str(text).context("invalid triage indices")?;
    let mut indices = response.indices;
    ensure!(indices.iter().all(|&i| i < count), "unknown triage source");
    indices.sort_unstable();
    indices.dedup();
    Ok(indices)
}

#[cfg(test)]
#[path = "triage_test.rs"]
mod tests;
