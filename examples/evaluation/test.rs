#![allow(clippy::expect_used)]

use super::{Corpus, Prediction, Predictions, evaluate};

fn corpus() -> Corpus {
    serde_json::from_str(include_str!("cases.json")).expect("evaluation labels should decode")
}

fn empty_predictions(corpus: &Corpus) -> Predictions {
    Predictions {
        unfinished_case_ids: Vec::new(),
        cases: corpus
            .cases
            .iter()
            .map(|case| Prediction {
                case_id: case.id.clone(),
                triaged: false,
                actions: Vec::new(),
            })
            .collect(),
    }
}

#[test]
fn labelled_actions_pass_candidate_validation_and_score_as_perfect_predictions() {
    let corpus = corpus();
    let predictions = Predictions {
        unfinished_case_ids: Vec::new(),
        cases: corpus
            .cases
            .iter()
            .map(|case| Prediction {
                case_id: case.id.clone(),
                triaged: !case.expected.is_empty(),
                actions: case.expected.clone(),
            })
            .collect(),
    };

    let result = evaluate(&corpus, &predictions).expect("all labels should score");
    assert_eq!(result["actionExtraction"]["truePositive"], 14);
    assert_eq!(result["actionExtraction"]["falsePositive"], 0);
    assert_eq!(result["actionExtraction"]["falseNegative"], 0);
    assert_eq!(result["triage"]["truePositive"], 4);
    assert_eq!(result["triage"]["falsePositive"], 0);
    assert_eq!(result["triage"]["falseNegative"], 0);
}

#[test]
fn empty_model_output_counts_labelled_actions_as_missed() {
    let corpus = corpus();
    let result = evaluate(&corpus, &empty_predictions(&corpus))
        .expect("empty output should still be scoreable");

    assert_eq!(result["actionExtraction"]["truePositive"], 0);
    assert_eq!(result["actionExtraction"]["falseNegative"], 14);
    assert_eq!(result["triage"]["falseNegative"], 4);
}

#[test]
fn unfinished_case_is_excluded_from_scoring() {
    let corpus = corpus();
    let predictions = Predictions {
        unfinished_case_ids: vec![corpus.cases[0].id.clone()],
        cases: corpus
            .cases
            .iter()
            .map(|case| Prediction {
                case_id: case.id.clone(),
                triaged: !case.expected.is_empty(),
                actions: case.expected.clone(),
            })
            .collect(),
    };

    let result = evaluate(&corpus, &predictions).expect("unfinished case should be excluded");
    assert_eq!(result["actionExtraction"]["truePositive"], 13);
    assert_eq!(result["actionExtraction"]["falseNegative"], 0);
    assert_eq!(result["triage"]["truePositive"], 3);
    assert_eq!(result["cases"][0]["processed"], false);
    assert_eq!(result["unfinishedCaseIds"][0], corpus.cases[0].id);
}

#[test]
fn unknown_or_duplicate_prediction_ids_are_rejected() {
    let corpus = corpus();
    let mut predictions = empty_predictions(&corpus);
    predictions.cases[0].case_id = "unknown".into();
    assert!(evaluate(&corpus, &predictions).is_err());

    let mut predictions = empty_predictions(&corpus);
    predictions.cases[1].case_id = predictions.cases[0].case_id.clone();
    assert!(evaluate(&corpus, &predictions).is_err());
}

#[test]
fn duplicate_and_invalid_actions_each_count_as_one_false_positive() {
    let corpus = corpus();
    let mut predictions = empty_predictions(&corpus);
    let (label, prediction) = corpus
        .cases
        .iter()
        .zip(&mut predictions.cases)
        .find_map(|(case, prediction)| Some((case.expected.first()?, prediction)))
        .expect("corpus needs a positive example");
    let mut invalid = label.clone();
    invalid.establishment.clear();
    prediction.triaged = true;
    prediction.actions = vec![label.clone(), label.clone(), invalid];

    let result = evaluate(&corpus, &predictions).expect("mixed predictions should score");
    assert_eq!(result["actionExtraction"]["truePositive"], 1);
    assert_eq!(result["actionExtraction"]["falsePositive"], 2);
    assert_eq!(result["rejectedByRustValidation"], 1);
}
