use reqwest::{Response, StatusCode};

use super::*;

fn status(code: StatusCode) -> Response {
    let mut response = http::Response::new(String::new());
    *response.status_mut() = code;
    response.into()
}

fn completion(text: &str) -> Response {
    let body = json!({
        "choices": [{"finish_reason":"stop", "message":{"content":text}}],
        "usage": {"prompt_tokens":1,"completion_tokens":1}
    });
    http::Response::new(body.to_string()).into()
}

async fn replay(items: &[Article], replies: impl Into<Vec<Response>>) -> RunReport {
    let mut groq = Client::replay(&["offline"], replies);
    groq.process(items).await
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
async fn rate_limit_uses_ready_fallback() {
    let mut groq = Client::replay(
        &["primary", "fallback"],
        [
            status(StatusCode::TOO_MANY_REQUESTS),
            completion(r#"{"indices":[]}"#),
        ],
    );
    let report = groq.process(&[article("irrelevant")]).await;
    assert_eq!(report.processed_urls, ["https://example.test/irrelevant"]);
    assert_eq!(report.metrics.fallbacks, 1);
    assert_eq!(report.metrics.retries, 0);
}

#[tokio::test]
async fn truncated_batch_splits_before_spending_fallback_quota() {
    let truncated = json!({
        "choices": [{"finish_reason":"length", "message":{"content":"{"}}],
        "usage": {"prompt_tokens":100,"completion_tokens":960}
    });
    let mut groq = Client::replay(
        &["primary", "fallback"],
        [
            completion(r#"{"indices":[0,1]}"#),
            http::Response::new(truncated.to_string()).into(),
            completion(r#"{"actions":[]}"#),
            completion(r#"{"actions":[]}"#),
        ],
    );
    let report = groq.process(&[article("first"), article("second")]).await;

    assert_eq!(report.metrics.splits, 1);
    assert_eq!(report.metrics.fallbacks, 0);
    assert_eq!(
        report.processed_urls,
        ["https://example.test/first", "https://example.test/second"]
    );
}

#[tokio::test]
async fn oversized_single_article_still_uses_fallback() {
    let mut groq = Client::replay(
        &["primary", "fallback"],
        [
            completion(r#"{"indices":[0]}"#),
            status(StatusCode::PAYLOAD_TOO_LARGE),
            completion(r#"{"actions":[]}"#),
        ],
    );
    let report = groq.process(&[article("only")]).await;

    assert_eq!(report.metrics.fallbacks, 1);
    assert_eq!(report.processed_urls, ["https://example.test/only"]);
}

#[tokio::test]
async fn replay_split_keeps_valid_results_and_retries_only_failed_sources() {
    let items = [article("irrelevant"), article("valid"), article("failed")];
    let report = replay(&items, [
        completion(r#"{"indices":[1,2]}"#),
        status(StatusCode::PAYLOAD_TOO_LARGE),
        completion(r#"{"actions":[{"sourceIndex":0,"establishment":"Cafe Shree","city":"Mumbai",
        "actionType":"inspection","actionDate":"2026-12-30","details":"Officials found spoiled food in the kitchen."}]}"#),
        completion(r#"{"actions":[{"sourceIndex":7,"establishment":"Cafe","actionType":"inspection"}]}"#),
    ]).await;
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
        report.candidates.first().map(|c| c.source_url.as_str()),
        Some("https://example.test/valid")
    );
}

#[tokio::test]
async fn malformed_action_retries_whole_batch_on_fallback() {
    let items = [article("first"), article("second")];
    let malformed = r#"{"actions":[
        {"sourceIndex":0,"establishment":"Cafe Shree","city":"Mumbai","actionType":"inspection",
         "actionDate":"2026-12-30","details":"Officials found spoiled food in the kitchen."},
        {"sourceIndex":7,"establishment":"Cafe","actionType":"inspection"}
    ]}"#;
    let valid = r#"{"actions":[
        {"sourceIndex":0,"establishment":"Cafe Shree","city":"Mumbai","actionType":"inspection",
         "actionDate":"2026-12-30","details":"Officials found spoiled food in the kitchen."},
        {"sourceIndex":1,"establishment":"Cafe India","city":"Pune","actionType":"sealing",
         "actionDate":"2026-12-30","details":"Officials sealed the kitchen after finding pests."}
    ]}"#;
    let replies = [
        completion(r#"{"indices":[0,1]}"#),
        completion(malformed),
        completion(valid),
    ];
    let mut groq = Client::replay(&["primary", "fallback"], replies);
    let report = groq.process(&items).await;

    assert_eq!(report.candidates.len(), 2);
    assert_eq!(
        report
            .candidates
            .iter()
            .map(|c| c.source_url.as_str())
            .collect::<Vec<_>>(),
        ["https://example.test/first", "https://example.test/second"]
    );
    assert_eq!(
        report.processed_urls,
        ["https://example.test/first", "https://example.test/second"]
    );
    assert_eq!(report.metrics.fallbacks, 1);
    assert_eq!(report.metrics.extraction_failures, 0);
}

#[tokio::test]
async fn failed_middle_chunk_leaves_only_its_urls_unprocessed() {
    let items: Vec<_> = (0..12)
        .map(|index| article(&format!("item{index}")))
        .collect();
    let action = |name: &str| {
        format!(
            r#"{{"actions":[{{"sourceIndex":0,"establishment":"{name}","city":"Mumbai",
            "actionType":"inspection","actionDate":"2026-12-30",
            "details":"Officials found spoiled food in the kitchen."}}]}}"#
        )
    };
    let replies = [
        completion(r#"{"indices":[0,1,2,3,4,5,6,7,8,9,10,11]}"#),
        completion(&action("Cafe First")),
        status(StatusCode::BAD_REQUEST),
        completion(&action("Cafe Last")),
    ];
    let report = replay(&items, replies).await;

    let processed: Vec<_> = (0..4)
        .chain(8..12)
        .map(|i| format!("https://example.test/item{i}"))
        .collect();
    assert_eq!(report.processed_urls, processed);
    assert_eq!(report.metrics.extraction_failures, 1);
    assert_eq!(
        report
            .candidates
            .iter()
            .map(|c| c.establishment.as_str())
            .collect::<Vec<_>>(),
        ["Cafe First", "Cafe Last"]
    );
}

#[tokio::test]
async fn invalid_or_oversized_triage_never_marks_an_article_seen() {
    for response in [
        status(StatusCode::PAYLOAD_TOO_LARGE),
        completion(r#"{"indices":[1]}"#),
    ] {
        let report = replay(&[article("pending")], [response]).await;
        assert_eq!(report.to_details()["degraded"], true);
        assert_eq!(report.metrics.triage_failures, 1);
        assert!(report.processed_urls.is_empty());
    }
}

#[tokio::test]
async fn successful_empty_action_responses_count_sources_and_flag_large_zero_candidate_runs() {
    let items: Vec<_> = (0..20)
        .map(|index| article(&format!("item{index}")))
        .collect();
    let mut replies = vec![completion(
        r#"{"indices":[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19]}"#,
    )];
    replies.extend((0..5).map(|_| completion(r#"{"actions":[]}"#)));
    let report = replay(&items, replies).await;

    assert_eq!(report.metrics.selected, 20);
    assert_eq!(report.metrics.selected_without_actions, 20);
    assert!(report.candidates.is_empty());
    assert!(report.zero_candidate_warning());
    assert_eq!(report.to_details()["zero_candidate_warning"], true);
    assert!(!report.degraded());
}

#[tokio::test]
async fn failed_extraction_does_not_count_sources_without_raw_actions() {
    let report = replay(
        &[article("selected")],
        [
            completion(r#"{"indices":[0]}"#),
            status(StatusCode::BAD_REQUEST),
        ],
    )
    .await;

    assert_eq!(report.metrics.extraction_failures, 1);
    assert_eq!(report.metrics.selected_without_actions, 0);
    assert!(report.degraded());
}

#[tokio::test]
async fn incomplete_records_retry_their_sources_and_keep_valid_candidates() {
    let items = [article("source"), article("excluded"), article("no-city")];
    let actions = r#"{"actions":[
        {"sourceIndex":2,"establishment":"Cafe India","actionType":"inspection"},
        {"sourceIndex":0,"establishment":"Cafe Shree","city":"Mumbai","actionType":"inspection",
         "actionDate":"2026-12-30","details":"Officials found spoiled food in the kitchen."},
        {"sourceIndex":0,"establishment":"Other Cafe","city":"Mumbai","actionType":"inspection"}
    ]}"#;
    let report = replay(
        &items,
        [completion(r#"{"indices":[0,1,2]}"#), completion(actions)],
    )
    .await;

    assert_eq!(report.metrics.rejected, 2);
    assert_eq!(
        report.metrics.retry_urls,
        [
            "https://example.test/source",
            "https://example.test/no-city"
        ]
    );
    assert_eq!(report.processed_urls, ["https://example.test/excluded"]);
    assert_eq!(report.candidates.len(), 1);
    assert_eq!(
        report.candidates.first().map(|c| c.source_url.as_str()),
        Some("https://example.test/source")
    );
}

#[tokio::test]
async fn out_of_scope_records_are_terminal() {
    let actions = r#"{"actions":[
        {"sourceIndex":0,"establishment":"Cafe Shree","city":"Delhi","actionType":"inspection"}
    ]}"#;
    let report = replay(
        &[article("outside")],
        [completion(r#"{"indices":[0]}"#), completion(actions)],
    )
    .await;

    assert_eq!(report.processed_urls, ["https://example.test/outside"]);
    assert!(report.metrics.retry_urls.is_empty());
}

#[tokio::test]
async fn empty_items_skip_llm() {
    let extraction = replay(&[], []).await;
    assert!(extraction.candidates.is_empty());
    assert_eq!(extraction.metrics.total_calls(), 0);
}

#[test]
fn triage_payload_includes_bounded_evidence() -> AnyResult<()> {
    let item = Article {
        title: "FDA suspends licence".into(),
        url: "https://example.test/a/long/path/that/wastes/tokens".into(),
        source: Some("Times".into()),
        published: Some(jiff::Timestamp::UNIX_EPOCH),
        snippet: Some("x".repeat(1000)),
    };
    let payload = triage_payload(&[item]);
    assert!(
        !payload.contains("example.test"),
        "URLs cost tokens and the prompt forbids opening them"
    );
    let parsed: Value = serde_json::from_str(&payload)?;
    assert_eq!(
        parsed,
        json!([[0, "FDA suspends licence", "x".repeat(240)]])
    );
    Ok(())
}

#[test]
fn attaches_source_articles_and_rejects_out_of_range() -> AnyResult<()> {
    let first = article("first");
    let second = article("second");
    let chunk: Vec<&Article> = vec![&first, &second];
    let action = |source_index| LlmAction {
        source_index,
        ..Default::default()
    };
    let batch = attach_sources(vec![action(1), action(0)], &chunk)?;
    let sources: Vec<_> = batch
        .iter()
        .map(|(item, action)| (item.title.as_str(), action.source_index))
        .collect();
    assert_eq!(sources, [("second", 1), ("first", 0)]);
    assert!(attach_sources(vec![action(7)], &chunk).is_err());
    Ok(())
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

#[tokio::test]
async fn triage_continues_after_a_failed_chunk() {
    let items: Vec<_> = (0..81).map(|id| article(&id.to_string())).collect();
    let report = replay(
        &items,
        [
            completion(r#"{"indices":[]}"#),
            status(StatusCode::BAD_REQUEST),
            completion(r#"{"indices":[0]}"#),
            completion(r#"{"actions":[]}"#),
        ],
    )
    .await;

    assert_eq!(report.metrics.triage_failures, 1);
    assert_eq!(report.metrics.selected, 1);
    let expected: Vec<_> = items
        .iter()
        .take(40)
        .chain(items.last())
        .map(|item| &item.url)
        .collect();
    assert_eq!(report.processed_urls.iter().collect::<Vec<_>>(), expected);
}

fn limited(seconds: &'static str) -> Response {
    let mut response = status(StatusCode::TOO_MANY_REQUESTS);
    response.headers_mut().insert(
        "retry-after",
        reqwest::header::HeaderValue::from_static(seconds),
    );
    response
}

#[tokio::test]
async fn retry_after_is_cumulative_and_never_shortened_or_split() {
    let mut client = Client::replay(&["a", "b"], [limited("61"), limited("120")]);
    let items = [article("one"), article("two")];
    let report = client.process(&items).await;
    assert_eq!(report.metrics.attempts, 2);
    assert_eq!(report.metrics.splits, 0);
    assert_eq!(report.metrics.wait_seconds.to_bits(), 0);
    assert_eq!(client.process(&items).await.metrics.attempts, 0);
}

#[tokio::test]
async fn retry_after_or_malformed_header_uses_bounded_wait_then_recovers() {
    for (header, wait) in [("38", 38_f64), ("invalid", 2_f64)] {
        let report = replay(
            &[article("a")],
            [limited(header), completion(r#"{"indices":[]}"#)],
        )
        .await;
        assert_eq!(report.metrics.wait_seconds.to_bits(), wait.to_bits());
        assert_eq!(report.metrics.retries, 1);
        assert_eq!(report.processed_urls.len(), 1);
    }
}

#[tokio::test]
async fn rejected_credentials_disable_the_entire_account() {
    for code in [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN] {
        let mut client = Client::replay(&["a", "b"], [status(code)]);
        assert_eq!(client.process(&[article("a")]).await.metrics.attempts, 1);
        assert_eq!(client.process(&[article("b")]).await.metrics.attempts, 0);
    }
}

#[tokio::test]
async fn bad_request_does_not_spend_fallback_quota_but_server_errors_retry_once() {
    let mut client = Client::replay(&["a", "b"], [status(StatusCode::BAD_REQUEST)]);
    let report = client.process(&[article("a")]).await;
    assert_eq!(report.metrics.attempts, 1);
    let report = replay(
        &[article("a")],
        [
            status(StatusCode::BAD_GATEWAY),
            status(StatusCode::BAD_GATEWAY),
        ],
    )
    .await;
    assert_eq!(report.metrics.attempts, 2);
    assert_eq!(report.metrics.retries, 1);
    assert!(report.processed_urls.is_empty());
}

#[tokio::test]
async fn failed_completion_still_accounts_for_usage_and_never_marks_seen() {
    for reason in ["length", "content_filter"] {
        let body = json!({"choices":[{"finish_reason":reason,"message":{"content":"{}"}}],"usage":{"prompt_tokens":12,"completion_tokens":18}});
        let report = replay(
            &[article("a")],
            [http::Response::new(body.to_string()).into()],
        )
        .await;
        assert_eq!(
            (report.metrics.input_tokens, report.metrics.output_tokens),
            (12, 18)
        );
        assert!(report.processed_urls.is_empty());
    }
}

#[tokio::test]
async fn daily_exhaustion_does_not_turn_into_a_minute_retry() -> AnyResult<()> {
    let response = http::Response::builder()
        .status(429)
        .header("x-ratelimit-remaining-requests", "0")
        .header("x-ratelimit-reset-requests", "12h")
        .body(String::new())?
        .into();
    let report = replay(&[article("a")], [response]).await;
    assert_eq!(report.metrics.attempts, 1);
    assert!(report.processed_urls.is_empty());
    Ok(())
}
#[tokio::test]
async fn lower_advertised_limit_prevents_impossible_retry() -> AnyResult<()> {
    let response = http::Response::builder()
        .status(429)
        .header("x-ratelimit-limit-tokens", "100")
        .header("x-ratelimit-reset-tokens", "1s")
        .header("x-ratelimit-remaining-tokens", "0")
        .body(String::new())?
        .into();
    let report = replay(&[article("large")], [response]).await;
    assert_eq!(report.metrics.attempts, 1);
    assert_eq!(report.metrics.wait_seconds.to_bits(), 0);
    assert!(report.processed_urls.is_empty());
    Ok(())
}

#[tokio::test]
async fn shared_request_limit_applies_across_routes() {
    let items: Vec<_> = (0..11).map(|id| article(&id.to_string())).collect();
    let mut client = Client::replay(
        &["a", "b"],
        (0..11)
            .map(|_| completion(r#"{"indices":[]}"#))
            .collect::<Vec<_>>(),
    );
    for item in &items {
        let report = client.process(std::slice::from_ref(item)).await;
        assert_eq!(report.processed_urls.len(), 1);
        assert_eq!(report.metrics.fallbacks, 0);
        let expected = if item.title == "10" { 60_f64 } else { 0_f64 };
        assert_eq!(report.metrics.wait_seconds.to_bits(), expected.to_bits());
    }
}
