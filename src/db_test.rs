#![allow(clippy::expect_used)]

use jiff::civil::Date;

use super::{ExistingAction, already_recorded, insert_batch};
use crate::models::{ActionType, Candidate, CoveredCity};

fn date(day: i8) -> Date {
    Date::new(2026, 12, day).expect("valid test date")
}

fn candidate(
    establishment: &str,
    city: CoveredCity,
    action_type: ActionType,
    day: i8,
) -> Candidate {
    Candidate {
        establishment: establishment.into(),
        area: None,
        city,
        brand: None,
        operator: None,
        outlet_type: None,
        action_type,
        action_date: date(day),
        violations: Vec::new(),
        compliance_score: None,
        fssai_number: None,
        details: Some("Officials found spoiled food in the kitchen.".into()),
        platforms: Vec::new(),
        source_url: format!("https://example.test/{establishment}"),
        source_publisher: None,
        source_headline: None,
        published_at: None,
    }
}

fn stored(establishment: &str, city: Option<&str>, action_type: &str, day: i8) -> ExistingAction {
    ExistingAction::from_row(establishment, city, action_type, date(day)).expect("stored action")
}

#[test]
fn stored_row_with_an_unknown_action_type_is_rejected() {
    let error = ExistingAction::from_row("Cafe Shree", Some("Mumbai"), "raid", date(15))
        .expect_err("unknown action type");
    assert!(
        format!("{error:#}").contains("raid"),
        "error should name the bad action type: {error:#}"
    );
}

#[test]
fn same_outlet_and_action_within_ten_days_is_already_recorded() {
    let existing = [stored("Cafe Shree", Some("Mumbai"), "inspection", 10)];
    let row = candidate(
        "Cafe Shree",
        CoveredCity::Mumbai,
        ActionType::Inspection,
        15,
    );

    assert!(already_recorded(&row, &existing));
}

#[test]
fn same_chain_in_another_city_is_a_new_event() {
    let existing = [stored("BigBasket", Some("Pune"), "sealing", 15)];
    let row = candidate(
        "BigBasket",
        CoveredCity::NaviMumbai,
        ActionType::Sealing,
        15,
    );

    assert!(!already_recorded(&row, &existing));
}

#[test]
fn reopening_is_not_treated_as_the_same_event_as_a_shutdown() {
    let existing = [stored(
        "Cafe Shree",
        Some("Mumbai"),
        "licence_suspension",
        15,
    )];
    let row = candidate("Cafe Shree", CoveredCity::Mumbai, ActionType::Reopened, 15);

    assert!(!already_recorded(&row, &existing));
}

#[tokio::test]
async fn later_batch_row_sees_an_earlier_insert() -> anyhow::Result<()> {
    let first = candidate(
        "Cafe Shree",
        CoveredCity::Mumbai,
        ActionType::Inspection,
        15,
    );
    let second = candidate(
        "Cafe Shree, Andheri",
        CoveredCity::Mumbai,
        ActionType::Inspection,
        16,
    );

    let inserted = insert_batch(&[first, second], Vec::new(), async |_| Ok(true)).await?;

    assert_eq!(inserted, 1, "a later report must not insert twice");
    Ok(())
}

#[tokio::test]
async fn conflicting_insert_does_not_suppress_a_later_row() -> anyhow::Result<()> {
    let first = candidate(
        "Cafe Shree",
        CoveredCity::Mumbai,
        ActionType::Inspection,
        15,
    );
    let second = candidate(
        "Cafe Shree",
        CoveredCity::Mumbai,
        ActionType::Inspection,
        16,
    );

    let inserted = insert_batch(&[first, second], Vec::new(), async |row| {
        Ok(row.action_date == date(16))
    })
    .await?;

    assert_eq!(inserted, 1, "the second row should still be inserted");
    Ok(())
}
