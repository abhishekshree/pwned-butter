use std::ptr::eq;

use super::*;
use crate::models::ActionType;

fn article(title: &str) -> Article {
    Article {
        title: title.into(),
        url: "https://example.test/1".into(),
        source: None,
        published: None,
        snippet: None,
    }
}

#[test]
fn triage_payload_sends_only_headlines() {
    let item = Article {
        title: "FDA suspends licence".into(),
        url: "https://example.test/a/long/path/that/wastes/tokens".into(),
        source: Some("Times".into()),
        published: Some(chrono::Utc::now()),
        snippet: Some("x".repeat(1000)),
    };
    let payload = triage_payload(&[item]).expect("serialize compact triage payload");
    assert!(
        !payload.contains("example.test"),
        "URLs cost tokens and the prompt forbids opening them"
    );
    let parsed: Value = serde_json::from_str(&payload).expect("valid JSON payload");
    assert_eq!(parsed, json!([[0, "FDA suspends licence"]]));
}

#[test]
fn extraction_shares_space_across_articles() {
    let mut item = article("Mumbai roundup");
    item.snippet = Some("a".repeat(4000) + "named outlet");
    let solo = extraction_payload(&[&item]);
    assert!(
        solo["items"][0]["snippet"]
            .as_str()
            .expect("text")
            .contains("named outlet")
    );
    let full = extraction_payload(&[&item; 4]);
    assert_eq!(
        full["items"][0]["snippet"]
            .as_str()
            .expect("text")
            .chars()
            .count(),
        2251
    );
}

#[test]
fn parses_fenced_actions_and_object_wrappers() {
    let actions = parse_llm_text(
        "```json\n{\"records\":[{\"establishment\":\"X\",\"actionType\":\"inspection\",\"sourceIndex\":1}]}\n```",
    )
    .unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].establishment, "X");
    assert_eq!(actions[0].action_type, ActionType::Inspection);
    assert_eq!(actions[0].source_index, 1);
    assert!(parse_llm_text("not json").is_err());
}

#[test]
fn sanitizes_strings_and_limits_lists() {
    let action: LlmAction = serde_json::from_value(json!({
        "establishment": "  X  ",
        "actionType": "inspection",
        "sourceIndex": 0,
        "violations": ["  issue  ", ""],
        "platforms": [" Swiggy ", " "]
    }))
    .unwrap();
    let action = sanitize_action(action);
    assert_eq!(action.establishment, "X");
    assert_eq!(action.violations, vec!["issue"]);
    assert_eq!(action.platforms, vec!["swiggy"]);
}

#[test]
fn attaches_source_articles_and_rejects_out_of_range() {
    let first = article("first");
    let second = article("second");
    let chunk: Vec<&Article> = vec![&first, &second];
    let actions = vec![
        LlmAction {
            source_index: 1,
            establishment: "B".into(),
            ..Default::default()
        },
        LlmAction {
            source_index: 0,
            establishment: "A".into(),
            ..Default::default()
        },
    ];

    let result = absolute(actions, &chunk).expect("both sources exist");
    let invalid = LlmAction {
        source_index: 7,
        ..Default::default()
    };
    assert!(
        absolute(vec![invalid], &chunk).is_err(),
        "unknown sources must fail the batch"
    );
    assert!(
        eq(result[0].0, &second),
        "chunk-local index 1 resolves to the second article"
    );
    assert_eq!(result[0].1.establishment, "B");
    assert_eq!(result[0].1.source_index, 1, "wire index is left untouched");
    assert!(
        eq(result[1].0, &first),
        "chunk-local index 0 resolves to the first article"
    );
    assert_eq!(result[1].1.establishment, "A");
    assert_eq!(result[1].1.source_index, 0, "wire index is left untouched");
}

#[test]
fn malformed_extraction_is_not_a_successful_empty_result() {
    assert!(parse_llm_text(r#"[{"establishment":"Torii"}]"#).is_err());
    assert!(parse_llm_text("[]").expect("valid empty result").is_empty());
}

#[test]
fn extraction_explicitly_numbers_sources_in_each_batch() {
    let batch = extraction_payload(&[&article("order"), &article("reopening")]);
    assert_eq!(batch["items"][0]["sourceIndex"], 0);
    assert_eq!(batch["items"][1]["sourceIndex"], 1);
    assert_eq!(batch["items"][1]["title"], "reopening");
}
