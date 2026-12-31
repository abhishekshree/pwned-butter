#![allow(clippy::expect_used)]

use super::*;
use crate::models::{ActionType, LlmAction};

const FULL: &str = "licence suspended over cockroach infestation found during inspection";

fn article() -> Article {
    Article {
        title: "source headline".into(),
        url: "https://example.test/1".into(),
        source: None,
        published: None,
        snippet: None,
    }
}

fn candidate(est: &str, details: Option<&str>) -> AnyResult<Option<Candidate>> {
    let action = LlmAction {
        establishment: est.into(),
        city: Some("Mumbai".into()),
        action_date: Some("2026-08-11".into()),
        details: details.map(str::to_string),
        ..Default::default()
    };
    Candidate::try_new(action, &article())
}

#[test]
fn gates_junk_shapes() {
    for (name, details) in [
        ("Domino's Vile Parle", FULL),
        ("IIT Bombay Hostel Canteen (Hostels 12, 13 & 14)", FULL),
        ("Domino's Vile Parle", "12345678901234567890"),
    ] {
        assert!(
            matches!(candidate(name, Some(details)), Ok(Some(_))),
            "{name}"
        );
    }
    for (name, details) in [
        ("'Popularity was never my goal'", Some(FULL)),
        (
            "Popular Re 1 Digestive Item Fails Maharashtra Quality Test Today Here",
            Some(FULL),
        ),
        ("Domino's Vile Parle", None),
        ("Domino's Vile Parle", Some("1234567890123456789")),
        ("   ", Some(FULL)),
    ] {
        assert!(candidate(name, details).is_err(), "should retry {name}");
    }
    for (name, details) in [
        (
            "Popular Re 1 Ayurvedic Digestive Tablet Fails Maharashtra FDA Quality Test",
            FULL,
        ),
        ("Maharashtra FDA rolls out year", FULL),
        (
            "FDA awaiting response from restaurants at Mumbai Cricket Association premises",
            FULL,
        ),
        ("FDA awaits replies from restaurants at MCA premises", FULL),
        (
            "Maharashtra FDA awaits replies from five MCA restaurants over licensing violations",
            FULL,
        ),
        (
            "MCA BKC Club",
            "FDA has issued a notice and seeks explanation from the club within seven days",
        ),
        ("DIGESTIVE TABLETS", FULL),
        ("Maharashtra (FDA)", FULL),
    ] {
        assert!(
            matches!(candidate(name, Some(details)), Ok(None)),
            "should skip {name}"
        );
    }
}

#[test]
fn keeps_inspection_without_violations_when_detailed() {
    let action = LlmAction {
        establishment: "Bombay High Court Canteen".into(),
        city: Some("Mumbai".into()),
        action_date: Some("2026-08-11".into()),
        action_type: ActionType::Inspection,
        details: Some(
            "FDA team inspected canteens inside the Bombay High Court premises following queries from the court.".into(),
        ),
        ..Default::default()
    };
    assert!(matches!(
        Candidate::try_new(action, &article()),
        Ok(Some(_))
    ));
}

#[test]
fn candidate_normalizes_and_bounds_llm_fields() {
    let action = LlmAction {
        establishment: format!(" {} ", "X".repeat(205)),
        area: Some(format!(" {} ", "A".repeat(125))),
        city: Some("Mumbai".into()),
        brand: Some(" Brand ".into()),
        operator: Some("O".repeat(205)),
        action_date: Some("2026-08-11".into()),
        violations: vec![
            "  issue  ".into(),
            "v".repeat(305),
            String::new(),
            "v2".into(),
            "v3".into(),
            "v4".into(),
            "v5".into(),
            "v6".into(),
        ],
        fssai_number: Some("1".repeat(70)),
        details: Some("d".repeat(2005)),
        platforms: vec![
            " Swiggy ".into(),
            " ".into(),
            "Blinkit".into(),
            "Zomato".into(),
            "Zepto".into(),
            "Dunzo".into(),
            "Uber Eats".into(),
            "Extra".into(),
        ],
        ..Default::default()
    };

    let candidate = Candidate::try_new(action, &article())
        .expect("complete")
        .expect("valid normalized candidate");

    assert_eq!(candidate.establishment, "X".repeat(200));
    assert_eq!(candidate.area.as_deref(), Some("A".repeat(120).as_str()));
    assert_eq!(candidate.brand.as_deref(), Some("Brand"));
    assert_eq!(
        candidate.operator.as_deref(),
        Some("O".repeat(200).as_str())
    );
    assert_eq!(
        candidate.violations,
        vec![
            "issue".to_string(),
            "v".repeat(300),
            "v2".to_string(),
            "v3".to_string(),
            "v4".to_string(),
        ]
    );
    assert_eq!(
        candidate.fssai_number.as_deref(),
        Some("1".repeat(64).as_str())
    );
    assert_eq!(candidate.details.as_deref().map(str::len), Some(2000));
    assert_eq!(
        candidate.platforms,
        vec!["swiggy", "blinkit", "zomato", "zepto", "dunzo", "uber eats"]
    );
}
