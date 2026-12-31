use super::*;

#[test]
fn strict_requests_use_model_specific_reasoning() {
    let request = Stage::Triage.request("[]");
    let primary = Stage::Triage.for_model(request.clone(), "qwen/qwen3.8-27b");
    assert_eq!(
        Stage::Extraction.for_model(Stage::Extraction.request("[]"), "openai/gpt-oss-120b")["max_completion_tokens"],
        3328
    );
    assert_eq!(primary["reasoning_effort"], "none");
    assert_eq!(primary["response_format"]["json_schema"]["strict"], true);
    assert_eq!(
        Stage::Triage.for_model(request.clone(), "openai/gpt-oss-120b")["reasoning_effort"],
        "low"
    );
    assert!(
        Stage::Triage
            .for_model(request, "custom")
            .get("reasoning_effort")
            .is_none()
    );
}

#[test]
fn token_budget_refills_without_a_fixed_pause() {
    let now = Instant::now();
    let model = Model {
        name: "qwen",
        ready: now,
        budget: Some((now, 6000, 1000)),
    };
    assert_eq!(model.delay(900, now), Duration::ZERO);
    assert_eq!(
        model.delay(2000, now + Duration::from_secs(4)),
        Duration::from_secs(6)
    );
}

#[test]
fn only_transient_statuses_back_off() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "retry-after",
        reqwest::header::HeaderValue::from_static("7"),
    );
    assert_eq!(
        retry_delay(StatusCode::TOO_MANY_REQUESTS, &headers),
        Some(Duration::from_secs(7))
    );
    assert_eq!(
        retry_delay(StatusCode::SERVICE_UNAVAILABLE, &HeaderMap::new()),
        Some(Duration::from_secs(2))
    );
    assert_eq!(retry_delay(StatusCode::BAD_REQUEST, &headers), None);
    assert_eq!(retry_delay(StatusCode::PAYLOAD_TOO_LARGE, &headers), None);
}

#[test]
fn incomplete_content_counts_usage_but_never_passes_as_empty_success() -> AnyResult<()> {
    let mut metrics = RunMetrics::default();
    for (reason, text) in [
        ("length", "{}"),
        ("stop", " "),
        ("content_filter", "{}"),
        ("stop", "{}"),
    ] {
        let response = serde_json::from_value(json!({
            "choices":[{"finish_reason":reason,"message":{"content":text}}],
            "usage":{"prompt_tokens":120,"completion_tokens":30}
        }))?;
        let result = content(response, &mut metrics);
        assert_eq!(
            matches!(result, Ok(Some(_))),
            reason == "stop" && text == "{}"
        );
        assert_eq!(matches!(result, Ok(None)), reason == "length");
    }
    assert_eq!((metrics.input_tokens, metrics.output_tokens), (480, 120));
    Ok(())
}
