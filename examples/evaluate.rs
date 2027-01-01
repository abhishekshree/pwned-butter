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
    triage: TriageLabel,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum TriageLabel {
    Eligible,
    Irrelevant,
}

#[derive(Debug, Deserialize)]
struct Predictions {
    cases: Vec<Prediction>,
    #[serde(default)]
    unfinished_case_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Prediction {
    case_id: String,
    triaged: bool,
    actions: Vec<LlmAction>,
}

#[derive(Default)]
struct Counts {
    true_positive: usize,
    false_positive: usize,
    false_negative: usize,
}

impl Counts {
    fn summary(&self) -> serde_json::Value {
        let ratio = |other| {
            let total = u32::try_from(self.true_positive + other).ok()?;
            let hits = u32::try_from(self.true_positive).ok()?;
            (total > 0).then(|| f64::from(hits) / f64::from(total))
        };
        serde_json::json!({
            "truePositive": self.true_positive, "falsePositive": self.false_positive,
            "falseNegative": self.false_negative, "precision": ratio(self.false_positive),
            "recall": ratio(self.false_negative),
        })
    }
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
    anyhow::ensure!(
        by_id
            .keys()
            .all(|id| corpus.cases.iter().any(|case| case.id == *id)),
        "unknown case ID"
    );
    let unfinished: HashSet<_> = predictions
        .unfinished_case_ids
        .iter()
        .map(String::as_str)
        .collect();
    anyhow::ensure!(
        unfinished.len() == predictions.unfinished_case_ids.len(),
        "duplicate unfinished case ID"
    );
    anyhow::ensure!(
        unfinished
            .iter()
            .all(|id| corpus.cases.iter().any(|case| case.id.as_str() == *id)),
        "unknown unfinished case ID"
    );
    let mut action_counts = Counts::default();
    let mut triage_counts = Counts::default();
    let mut invalid_predictions = 0;
    let mut case_results = Vec::with_capacity(corpus.cases.len());

    for case in &corpus.cases {
        if unfinished.contains(case.id.as_str()) {
            by_id.remove(case.id.as_str());
            case_results.push(serde_json::json!({"caseId": case.id, "processed": false}));
            continue;
        }
        let prediction = by_id
            .remove(case.id.as_str())
            .with_context(|| format!("missing prediction for {}", case.id))?;
        let mut expected = case
            .expected
            .iter()
            .map(|action| {
                Candidate::try_new(action.clone(), &case.article)?.context("out-of-scope label")
            })
            .collect::<AnyResult<Vec<_>>>()
            .with_context(|| format!("invalid gold label in {}", case.id))?;
        let selected = case.triage == TriageLabel::Eligible;
        if selected && prediction.triaged {
            triage_counts.true_positive += 1;
        } else if selected {
            triage_counts.false_negative += 1;
        } else if prediction.triaged {
            triage_counts.false_positive += 1;
        }

        let mut case_invalid = 0;
        let mut matches = 0;
        for action in &prediction.actions {
            let Ok(Some(candidate)) = Candidate::try_new(action.clone(), &case.article) else {
                case_invalid += 1;
                continue;
            };
            if let Some(index) = expected
                .iter()
                .position(|gold| same_action(gold, &candidate))
            {
                expected.remove(index);
                matches += 1;
            }
        }
        let extras = prediction.actions.len() - matches;
        invalid_predictions += case_invalid;
        action_counts.true_positive += matches;
        action_counts.false_positive += extras;
        action_counts.false_negative += expected.len();
        case_results.push(serde_json::json!({
            "caseId": case.id,
            "processed": true,
            "expectedActionsMissed": expected.len(),
            "validMatches": matches,
            "extraOrRejectedActions": extras,
            "rejectedByRustValidation": case_invalid,
        }));
    }

    Ok(serde_json::json!({
        "cases": case_results,
        "actionExtraction": action_counts.summary(),
        "triage": triage_counts.summary(),
        "rejectedByRustValidation": invalid_predictions,
        "unfinishedCaseIds": predictions.unfinished_case_ids,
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
