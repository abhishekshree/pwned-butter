//! Score saved model outputs against a small, offline-labelled corpus.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result as AnyResult, bail};
use fda_mumbai_tracker::matching::EventKey;
use fda_mumbai_tracker::models::{Article, Candidate, LlmAction};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Corpus {
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
struct Case {
    id: String,
    article: Article,
    expected: Vec<LlmAction>,
}

#[derive(Debug, Deserialize)]
struct Predictions {
    cases: Vec<Prediction>,
}

#[derive(Debug, Deserialize)]
struct Prediction {
    case_id: String,
    triaged: bool,
    actions: Vec<LlmAction>,
}

#[derive(Debug, Clone, Copy)]
struct Counts {
    true_positive: usize,
    false_positive: usize,
    false_negative: usize,
}

impl Counts {
    fn precision(self) -> Option<f64> {
        ratio(self.true_positive, self.true_positive + self.false_positive)
    }

    fn recall(self) -> Option<f64> {
        ratio(self.true_positive, self.true_positive + self.false_negative)
    }
}

fn ratio(numerator: usize, denominator: usize) -> Option<f64> {
    if denominator == 0 {
        return None;
    }
    let numerator = f64::from(u32::try_from(numerator).ok()?);
    let denominator = f64::from(u32::try_from(denominator).ok()?);
    Some(numerator / denominator)
}

fn main() -> AnyResult<()> {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .context("usage: cargo run --example evaluate -- <predictions.json>")?;
    let corpus: Corpus = serde_json::from_str(include_str!("evaluation/cases.json"))
        .context("parse bundled evaluation corpus")?;
    let predictions: Predictions = serde_json::from_slice(
        &fs::read(&path).with_context(|| format!("read {}", path.display()))?,
    )
    .with_context(|| format!("parse {}", path.display()))?;
    let result = evaluate(&corpus, &predictions)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

fn evaluate(corpus: &Corpus, predictions: &Predictions) -> AnyResult<serde_json::Value> {
    let mut by_id = HashMap::new();
    for prediction in &predictions.cases {
        if by_id
            .insert(prediction.case_id.as_str(), prediction)
            .is_some()
        {
            bail!("duplicate prediction for case {}", prediction.case_id);
        }
    }
    let known_ids: HashSet<_> = corpus.cases.iter().map(|case| case.id.as_str()).collect();
    if by_id.len() != known_ids.len() || by_id.keys().any(|id| !known_ids.contains(id)) {
        bail!("predictions must contain exactly one entry for every corpus case");
    }

    let mut action_counts = Counts {
        true_positive: 0,
        false_positive: 0,
        false_negative: 0,
    };
    let mut triage_counts = action_counts;
    let mut invalid_predictions = 0;
    let mut case_results = Vec::with_capacity(corpus.cases.len());

    for case in &corpus.cases {
        let prediction = by_id
            .get(case.id.as_str())
            .context("validated prediction case disappeared")?;
        let mut expected = case
            .expected
            .iter()
            .map(|action| {
                Candidate::try_new(action.clone(), &case.article)?.context("out-of-scope label")
            })
            .collect::<AnyResult<Vec<_>>>()
            .with_context(|| format!("invalid gold label in {}", case.id))?;
        let selected = !expected.is_empty();
        if selected && prediction.triaged {
            triage_counts.true_positive += 1;
        } else if selected {
            triage_counts.false_negative += 1;
        } else if prediction.triaged {
            triage_counts.false_positive += 1;
        }

        let mut case_invalid = 0;
        let mut case_true_positive = 0;
        let mut case_false_positive = 0;
        for action in &prediction.actions {
            let Ok(Some(candidate)) = Candidate::try_new(action.clone(), &case.article) else {
                invalid_predictions += 1;
                case_invalid += 1;
                action_counts.false_positive += 1;
                case_false_positive += 1;
                continue;
            };
            let found = expected
                .iter()
                .position(|gold| same_action(gold, &candidate));
            if let Some(index) = found {
                expected.remove(index);
                action_counts.true_positive += 1;
                case_true_positive += 1;
            } else {
                action_counts.false_positive += 1;
                case_false_positive += 1;
            }
        }
        action_counts.false_negative += expected.len();
        case_results.push(serde_json::json!({
            "caseId": case.id,
            "expectedActionsMissed": expected.len(),
            "validMatches": case_true_positive,
            "extraOrRejectedActions": case_false_positive,
            "rejectedByRustValidation": case_invalid,
        }));
    }

    Ok(serde_json::json!({
        "cases": case_results,
        "actionExtraction": {
            "truePositive": action_counts.true_positive,
            "falsePositive": action_counts.false_positive,
            "falseNegative": action_counts.false_negative,
            "precision": action_counts.precision(),
            "recall": action_counts.recall(),
        },
        "triage": {
            "truePositive": triage_counts.true_positive,
            "falsePositive": triage_counts.false_positive,
            "falseNegative": triage_counts.false_negative,
            "precision": triage_counts.precision(),
            "recall": triage_counts.recall(),
        },
        "rejectedByRustValidation": invalid_predictions,
    }))
}

fn same_action(expected: &Candidate, actual: &Candidate) -> bool {
    EventKey::from_candidate(expected).matches(&EventKey::from_candidate(actual))
        && expected.action_type == actual.action_type
        && expected.action_date == actual.action_date
}

#[cfg(test)]
#[path = "evaluation/test.rs"]
mod tests;
