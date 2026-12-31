#![allow(clippy::expect_used)]

use super::*;

#[test]
fn indices_are_unique_and_in_input_order() {
    assert_eq!(
        parse_verdicts(r#"{"indices":[3,1,3]}"#, 4).expect("valid indices"),
        [1, 3]
    );
    assert!(
        parse_verdicts(r#"{"indices":[]}"#, 2)
            .expect("valid empty list")
            .is_empty()
    );
}

#[test]
fn invalid_indices_fail_the_whole_batch_for_fallback() {
    for text in [
        r#"{"indices":[0,2]}"#,
        r#"{"indices":[-1]}"#,
        r#"{"indices":[1,null]}"#,
        r#"{"indices":[],"extra":true}"#,
        "[0]",
        "```json\n{\"indices\":[0]}\n```",
        "no results",
    ] {
        assert!(parse_verdicts(text, 2).is_err(), "accepted {text}");
    }
}
