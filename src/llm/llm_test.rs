use std::ptr::eq;

use serde_json::{Value, json};

use super::{
    absolute, evidence, extract, extraction_payload, partition_batch, process_extracted_batch,
    split, triage_payload,
};
use crate::config::{Config, Llm, SecretString};
use crate::domain::Article;
use crate::models::LlmAction;
use crate::report::RunMetrics;

fn config() -> Config {
    Config {
        database_url: SecretString::new(String::new()),
        llm: Llm {
            key: SecretString::new("key".into()),
            model: "model".into(),
            fallbacks: Vec::new(),
        },
    }
}

fn article(title: &str) -> Article {
    Article {
        title: title.into(),
        url: format!("https://example.test/{title}"),
        source: None,
        published: None,
        snippet: None,
    }
}

#[test]
fn failed_and_pending_articles_remain_eligible_for_retry() {
    let batch = [article("irrelevant"), article("pending")];
    let mut kept = vec![];
    let mut done = vec![];
    partition_batch(&batch, &[1], &mut kept, &mut done);
    assert_eq!(done, ["https://example.test/irrelevant"]);
    assert_eq!(
        kept.first().map(|item| item.title.as_str()),
        Some("pending")
    );
}

#[test]
fn rejected_record_keeps_its_url_retryable_and_keeps_valid_candidates() {
    let source = article("source");
    let excluded = article("excluded");
    let missing_city = article("no-city");
    let valid = LlmAction {
        establishment: "Cafe Shree".into(),
        details: Some("Officials suspended the licence after finding spoiled food.".into()),
        city: Some("Mumbai".into()),
        action_date: Some("2026-12-30".into()),
        ..Default::default()
    };
    let invalid = LlmAction {
        establishment: "Other Cafe".into(),
        city: Some("Mumbai".into()),
        ..Default::default()
    };
    let incomplete = LlmAction {
        establishment: "Cafe India".into(),
        ..Default::default()
    };
    let mut candidates = Vec::new();

    let mut metrics = RunMetrics::default();
    let mut processed = Vec::new();
    process_extracted_batch(
        &[&source, &excluded, &missing_city],
        vec![
            (&source, valid),
            (&source, invalid),
            (&missing_city, incomplete),
        ],
        &mut candidates,
        &mut metrics,
        &mut processed,
    );

    assert_eq!(
        metrics.rejected, 2,
        "the invalid record must be counted as rejected"
    );
    assert_eq!(metrics.retry_urls, [source.url, missing_city.url]);
    assert_eq!(candidates.len(), 1, "the valid candidate must be retained");
    assert_eq!(
        processed,
        [excluded.url],
        "the rejected source remains retryable while an excluded source is processed"
    );
}

#[test]
fn out_of_scope_records_are_terminal() {
    let source = article("outside");
    let action = LlmAction {
        establishment: "Cafe Shree".into(),
        city: Some("Delhi".into()),
        ..Default::default()
    };
    let mut metrics = RunMetrics::default();
    let mut processed = Vec::new();

    process_extracted_batch(
        &[&source],
        vec![(&source, action)],
        &mut Vec::new(),
        &mut metrics,
        &mut processed,
    );

    assert_eq!(processed, [source.url]);
    assert!(metrics.retry_urls.is_empty());
}

#[tokio::test]
async fn empty_items_skip_llm() {
    let extraction = extract(&config(), &[]).await.unwrap();
    assert!(extraction.candidates.is_empty());
    assert_eq!(
        extraction.metrics.triage_calls + extraction.metrics.extraction_calls,
        0
    );
}

#[test]
fn triage_payload_includes_bounded_evidence() {
    let item = Article {
        title: "FDA suspends licence".into(),
        url: "https://example.test/a/long/path/that/wastes/tokens".into(),
        source: Some("Times".into()),
        published: Some(chrono::Utc::now()),
        snippet: Some("x".repeat(1000)),
    };
    let payload = triage_payload(&[item]);
    assert!(
        !payload.contains("example.test"),
        "URLs cost tokens and the prompt forbids opening them"
    );
    let parsed: Value = serde_json::from_str(&payload).expect("valid JSON payload");
    assert_eq!(
        parsed,
        json!([[0, "FDA suspends licence", "x".repeat(240)]])
    );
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
fn extraction_explicitly_numbers_sources_in_each_batch() {
    let batch = extraction_payload(&[&article("order"), &article("reopening")]);
    assert_eq!(batch["items"][0]["sourceIndex"], 0);
    assert_eq!(batch["items"][1]["sourceIndex"], 1);
    assert_eq!(batch["items"][1]["title"], "reopening");
}

#[test]
fn long_unicode_evidence_keeps_the_lead_and_last_outlet() {
    let text = format!("first{}last", "अ".repeat(6000));
    let excerpt = evidence(&text);
    assert!(excerpt.starts_with("first") && excerpt.ends_with("last"));
    assert!(excerpt.len() <= 12005);
    assert_eq!(evidence("short"), "short");
}

#[test]
fn splitting_preserves_order_and_stops_at_one_source() {
    let mut pending = std::collections::VecDeque::new();
    let mut metrics = RunMetrics::default();
    assert!(split(&[1, 2, 3], &mut pending, &mut metrics));
    assert_eq!(pending.pop_front(), Some(&[1][..]));
    assert!(!split(&[1], &mut pending, &mut metrics));
    assert_eq!(pending.pop_front(), Some(&[2, 3][..]));
    assert_eq!(metrics.splits, 1);
}
