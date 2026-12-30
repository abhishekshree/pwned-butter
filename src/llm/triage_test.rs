use super::*;

#[test]
fn parses_verdicts_with_optional_reasons() {
    let text = r#"[{"sourceIndex":3,"reason":"licence suspended over pests"},
        {"sourceIndex":4}]"#;
    let verdicts = parse_verdicts(text).unwrap();
    assert_eq!(verdicts.len(), 2, "both verdicts should survive");
    assert_eq!(verdicts[0].source_index, 3);
    assert_eq!(
        verdicts[0].reason.as_deref(),
        Some("licence suspended over pests")
    );
    assert_eq!(verdicts[1].source_index, 4);
    assert_eq!(verdicts[1].reason, None, "reason defaults to None");
}

#[test]
fn invalid_verdicts_must_not_mark_articles_as_processed() {
    assert!(parse_verdicts(r#"[{"reason":"missing source"}]"#).is_err());
}
