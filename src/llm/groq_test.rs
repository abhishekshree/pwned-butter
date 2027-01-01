use reqwest::header::{HeaderMap, HeaderValue};

use super::duration;

#[test]
fn parses_compound_rate_limit_resets() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-ratelimit-reset-tokens",
        HeaderValue::from_static("2m59.56s"),
    );
    assert_eq!(
        duration(&headers, "x-ratelimit-reset-tokens"),
        Some(std::time::Duration::from_millis(179_560))
    );
}

#[test]
fn rejects_malformed_and_excessive_rate_limit_resets() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "retry-after",
        HeaderValue::from_static("999999999999999999999999999h"),
    );
    assert_eq!(duration(&headers, "retry-after"), None);
    headers.insert("retry-after", HeaderValue::from_static("2xs"));
    assert_eq!(duration(&headers, "retry-after"), None);
}

#[test]
fn model_settings_keep_strict_schema_and_include_overhead_in_estimates() {
    use super::{GPT_OSS, QWEN, Stage, prepare};
    for (stage, model, limit, effort) in [
        (Stage::Triage, QWEN, 256, "none"),
        (Stage::Extraction, QWEN, 960, "none"),
        (Stage::Triage, GPT_OSS, 960, "low"),
        (Stage::Extraction, GPT_OSS, 3328, "low"),
    ] {
        let (body, tokens) = prepare(stage, model, "[]");
        assert_eq!(body["model"], model);
        assert_eq!(body["max_completion_tokens"], limit);
        assert_eq!(body["reasoning_effort"], effort);
        assert_eq!(body["response_format"]["json_schema"]["strict"], true);
        assert_eq!(tokens, (body.to_string().len() as u64).div_ceil(3) + limit);
    }
}
