use std::collections::BTreeSet;

use anyhow::{Context, Result as AnyResult, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TriageResponse {
    indices: BTreeSet<usize>,
}

pub fn parse_verdicts(text: &str, count: usize) -> AnyResult<BTreeSet<usize>> {
    let TriageResponse { indices } =
        serde_json::from_str(text).context("invalid triage indices")?;
    ensure!(indices.iter().all(|&i| i < count), "unknown triage source");
    Ok(indices)
}

#[cfg(test)]
#[path = "triage_test.rs"]
mod tests;
