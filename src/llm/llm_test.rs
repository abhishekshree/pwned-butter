#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::ptr::{eq, from_ref};

use anyhow::Result as AnyResult;
use serde_json::{Value, json};

use super::{RunReport, absolute, evidence, extraction_payload, process, split, triage_payload};
use crate::models::{Article, LlmAction};
use crate::report::RunMetrics;

struct Replay<'a>(std::slice::Iter<'a, Option<&'a str>>);

impl super::CompletionClient for Replay<'_> {
    #[expect(
        clippy::unused_async_trait_impl,
        reason = "Replay implements the async CompletionClient trait without awaiting"
    )]
    async fn run<T>(
        &mut self,
        _: super::Stage,
        _: &str,
        _: &mut RunMetrics,
        parse: impl Fn(&str) -> AnyResult<T>,
    ) -> AnyResult<Option<T>> {
        self.0
            .next()
            .expect("unexpected model call")
            .map(parse)
            .transpose()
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

#[tokio::test]
async fn replay_split_keeps_valid_results_and_retries_only_failed_sources() {
    let items = [article("irrelevant"), article("valid"), article("failed")];
    let mut replies = Replay([
        Some(r#"{"indices":[1,2]}"#),
        None,
        Some(r#"{"actions":[{"sourceIndex":0,"establishment":"Cafe Shree","city":"Mumbai",
        "actionType":"inspection","actionDate":"2026-12-30","details":"Officials found spoiled food in the kitchen."}]}"#),
        Some(r#"{"actions":[{"sourceIndex":7}]}"#),
    ].iter());
    let report = process(&mut replies, &items).await;
    assert!(report.degraded());
    assert_eq!(report.metrics.splits, 1);
    assert_eq!(report.metrics.extraction_failures, 1);
    assert_eq!(
        report.processed_urls,
        [
            "https://example.test/irrelevant",
            "https://example.test/valid"
        ]
    );
    assert_eq!(
        report.candidates.first().unwrap().source_url,
        "https://example.test/valid"
    );
}

#[tokio::test]
async fn invalid_or_oversized_triage_never_marks_an_article_seen() {
    for response in [None, Some(r#"{"indices":[1]}"#)] {
        let report = process(&mut Replay([response].iter()), &[article("pending")]).await;
        assert_eq!(report.to_details()["degraded"], true);
        assert_eq!(report.metrics.triage_failures, 1);
        assert!(report.processed_urls.is_empty());
    }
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

    let mut output = RunReport::default();
    output.record(
        &[&source, &excluded, &missing_city],
        vec![
            (&source, valid),
            (&source, invalid),
            (&missing_city, incomplete),
        ],
    );

    assert_eq!(
        output.metrics.rejected, 2,
        "the invalid record must be counted as rejected"
    );
    assert_eq!(output.metrics.retry_urls, [source.url, missing_city.url]);
    assert_eq!(
        output.candidates.len(),
        1,
        "the valid candidate must be retained"
    );
    assert_eq!(
        output.processed_urls,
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
    let mut output = RunReport::default();

    output.record(&[&source], vec![(&source, action)]);

    assert_eq!(output.processed_urls, [source.url]);
    assert!(output.metrics.retry_urls.is_empty());
}

#[tokio::test]
async fn empty_items_skip_llm() {
    let extraction = process(&mut Replay([].iter()), &[]).await;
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
        eq(result[0].0, from_ref(&second)),
        "chunk-local index 1 resolves to the second article"
    );
    assert_eq!(result[0].1.establishment, "B");
    assert_eq!(result[0].1.source_index, 1, "wire index is left untouched");
    assert!(
        eq(result[1].0, from_ref(&first)),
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
