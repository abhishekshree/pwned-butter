#![allow(clippy::expect_used)]

use jiff::Timestamp;

use fda_mumbai_tracker::models::{ActionType, LlmAction};
use fda_mumbai_tracker::models::{Article, Candidate, CoveredCity};

fn article(published: Option<Timestamp>) -> Article {
    Article {
        title: "Domino's licence suspended in Mumbai".into(),
        url: "https://a.test/1".into(),
        source: Some("Test Press".into()),
        published,
        snippet: Some("licence suspended over cockroach infestation".into()),
    }
}

fn action() -> LlmAction {
    LlmAction {
        establishment: "Domino's Vile Parle".into(),
        city: Some("Mumbai".into()),
        action_type: ActionType::LicenceSuspension,
        action_date: Some("2026-08-11".into()),
        details: Some(
            "licence suspended over cockroach infestation found during inspection".into(),
        ),
        ..Default::default()
    }
}

fn published() -> Timestamp {
    "2026-11-18T09:00:00Z".parse().expect("valid test date")
}

#[test]
fn candidate_keeps_its_source_provenance() {
    let mut action = action();
    action.brand = Some("Domino's".into());
    action.outlet_type = Some("restaurant".into());
    let source = article(Some(published()));
    let candidate = Candidate::try_new(action, &source)
        .expect("complete")
        .expect("valid");

    assert_eq!(candidate.source_url, "https://a.test/1");
    assert_eq!(candidate.source_publisher.as_deref(), Some("Test Press"));
    assert_eq!(
        candidate.source_headline.as_deref(),
        Some("Domino's licence suspended in Mumbai")
    );
    assert_eq!(candidate.brand.as_deref(), Some("Domino's"));
    assert_eq!(candidate.action_type, ActionType::LicenceSuspension);
    assert_eq!(candidate.city, CoveredCity::Mumbai);
}

#[test]
fn rejects_out_of_scope_city() {
    let mut action = action();
    action.city = Some("Nashik".into());
    assert!(
        matches!(
            Candidate::try_new(action, &article(Some(published()))),
            Ok(None)
        ),
        "uncovered city is rejected at the boundary"
    );
}

#[test]
fn rejects_missing_action_date() {
    let mut action = action();
    action.action_date = None;
    assert!(
        Candidate::try_new(action, &article(None)).is_err(),
        "no reported or published date means no fabricated date"
    );
}

#[test]
fn unknown_outlet_code_becomes_none() {
    let mut action = action();
    action.outlet_type = Some("pavement stand".into());
    let candidate = Candidate::try_new(action, &article(Some(published())))
        .expect("complete")
        .expect("valid candidate");
    assert_eq!(
        candidate.outlet_type, None,
        "unknown codes are not an error sink"
    );
}

#[test]
fn compliance_score_keeps_only_0_to_100() {
    let cases = [
        ("in range", Some(54), Some(54)),
        ("too high", Some(999), None),
        ("negative", Some(-5), None),
        ("just out of range", Some(101), None),
        ("absent", None, None),
    ];
    for (name, score, expected) in cases {
        let mut action = action();
        action.compliance_score = score;
        let candidate = Candidate::try_new(action, &article(Some(published())))
            .expect("complete")
            .expect("valid candidate");
        assert_eq!(candidate.compliance_score, expected, "{name}: {score:?}");
    }
}

#[test]
fn publication_cannot_date_an_undated_shutdown() {
    for date in [None, Some("not a date"), Some("2026-12-24")] {
        let mut record = action();
        record.action_date = date.map(str::to_owned);
        assert!(
            Candidate::try_new(record, &article(Some(published()))).is_err(),
            "a missing, malformed or later date {date:?} cannot establish a past order"
        );
    }
}

#[test]
fn late_utc_publication_allows_the_next_indian_calendar_day() {
    let mut record = action();
    record.action_date = Some("2026-12-23".into());
    record.action_type = ActionType::Reopened;
    let published = "2026-12-22T19:00:00Z"
        .parse::<Timestamp>()
        .expect("valid UTC publication timestamp");
    let result = Candidate::try_new(record, &article(Some(published)))
        .expect("complete")
        .expect("already Dec 23 in India");
    assert_eq!(result.action_type, ActionType::Reopened);
}

#[test]
fn action_date_requires_the_prompt_calendar_date_format() {
    for date in ["2026-12-23T00:00:00", "20261223", "2026-02-30"] {
        let mut record = action();
        record.action_date = Some(date.into());
        assert!(
            Candidate::try_new(record, &article(None)).is_err(),
            "non-date prompt value was accepted: {date}"
        );
    }

    let mut record = action();
    record.action_date = Some(" 2026-08-11 ".into());
    assert!(
        Candidate::try_new(record, &article(None)).is_ok(),
        "surrounding whitespace should be trimmed before date validation"
    );
}
