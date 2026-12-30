use super::*;

#[test]
fn indices_are_unique_and_in_input_order() {
    assert_eq!(parse_verdicts("[3,1,3]", 4).expect("valid indices"), [1, 3]);
    assert!(
        parse_verdicts("[]", 2)
            .expect("valid empty list")
            .is_empty()
    );
}

#[test]
fn invalid_indices_fail_the_whole_batch_for_fallback() {
    for text in ["[0,2]", "[-1]", "[1, null]", "{}", "no results"] {
        assert!(parse_verdicts(text, 2).is_err(), "accepted {text}");
    }
}
