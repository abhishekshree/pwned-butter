#![allow(clippy::expect_used)]

use jiff::civil::Date;

use super::same_event_scope;
use crate::models::ActionType;

fn date(day: i8) -> Date {
    Date::new(2026, 12, day).expect("valid test date")
}

#[test]
fn same_action_type_matches_through_ten_days() {
    assert!(same_event_scope(
        ActionType::LicenceSuspension,
        date(15),
        ActionType::LicenceSuspension,
        date(5),
    ));
    assert!(same_event_scope(
        ActionType::LicenceSuspension,
        date(5),
        ActionType::LicenceSuspension,
        date(15),
    ));
    assert!(!same_event_scope(
        ActionType::LicenceSuspension,
        date(15),
        ActionType::LicenceSuspension,
        date(4),
    ));
}

#[test]
fn different_action_types_match_only_on_the_same_day() {
    assert!(same_event_scope(
        ActionType::LicenceSuspension,
        date(15),
        ActionType::Inspection,
        date(15),
    ));
    assert!(!same_event_scope(
        ActionType::LicenceSuspension,
        date(15),
        ActionType::Inspection,
        date(14),
    ));
}

#[test]
fn reopening_stays_distinct_from_another_action_type() {
    assert!(!same_event_scope(
        ActionType::Reopened,
        date(15),
        ActionType::LicenceSuspension,
        date(15),
    ));
    assert!(!same_event_scope(
        ActionType::LicenceSuspension,
        date(15),
        ActionType::Reopened,
        date(15),
    ));
    assert!(same_event_scope(
        ActionType::Reopened,
        date(15),
        ActionType::Reopened,
        date(5),
    ));
}
