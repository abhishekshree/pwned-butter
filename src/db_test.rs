#![allow(clippy::expect_used)]

use chrono::NaiveDate;

use super::same_event_scope;
use crate::models::ActionType;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).expect("valid test date")
}

#[test]
fn same_day_actions_are_one_event_even_when_the_label_differs() {
    assert!(same_event_scope(
        ActionType::LicenceSuspension,
        date(10),
        "stop_business",
        date(10),
    ));
    assert!(same_event_scope(
        ActionType::Inspection,
        date(10),
        "sealing",
        date(10),
    ));
}

#[test]
fn different_days_only_merge_for_the_same_action_type() {
    assert!(same_event_scope(
        ActionType::LicenceSuspension,
        date(10),
        "licence_suspension",
        date(4),
    ));
    assert!(!same_event_scope(
        ActionType::LicenceSuspension,
        date(10),
        "stop_business",
        date(12),
    ));
}

#[test]
fn reopenings_stay_separate_from_other_actions() {
    assert!(!same_event_scope(
        ActionType::Reopened,
        date(10),
        "licence_suspension",
        date(10),
    ));
    assert!(!same_event_scope(
        ActionType::LicenceSuspension,
        date(10),
        "reopened",
        date(10),
    ));
}

#[test]
fn same_action_type_matches_across_the_window() {
    assert!(same_event_scope(
        ActionType::LicenceSuspension,
        date(10),
        "licence_suspension",
        date(10),
    ));
}
