use jiff::civil::Date;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::models::{ActionType, Candidate, CoveredCity};

fn normalize_name(name: &str) -> String {
    name.to_lowercase()
        .replace('&', " and ")
        .nfd()
        .filter(|c| !matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{02bc}'))
        .filter(|c| !is_combining_mark(*c))
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .map(|word| match word {
            "sweets" => "sweet",
            "restaurants" => "restaurant",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Words a report appends as the venue type, not as part of the outlet's identity.
const VENUE_WORDS: &[&str] = &[
    "restaurant",
    "hotel",
    "cafe",
    "caterer",
    "eatery",
    "bakery",
    "dhaba",
    "mess",
    "kitchen",
];

fn venue_words(rest: &str) -> bool {
    rest.split_whitespace().all(|w| VENUE_WORDS.contains(&w))
}

/// A report may append a locality ("Otters Club, Carter Road") or a venue type
/// ("Torii restaurant") to the name. A short brand still matches a pure venue
/// suffix, but never a branch ("KFC Andheri").
fn extends(long: &str, short: &str) -> bool {
    long.strip_prefix(short)
        .filter(|rest| rest.starts_with(' '))
        .is_some_and(|rest| short.len() >= 6 || venue_words(rest))
}

/// Outlet identity used to detect the same action across reports.
///
/// Borrows the name, so a pre-check can build keys straight from DB rows.
/// `city` is `None` only for rows stored before the column was reliable;
/// an unknown city on either side falls back to name matching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventKey<'a> {
    pub establishment: &'a str,
    pub city: Option<CoveredCity>,
}

impl<'a> EventKey<'a> {
    #[must_use]
    pub const fn new(establishment: &'a str, city: Option<CoveredCity>) -> Self {
        Self {
            establishment,
            city,
        }
    }

    #[must_use]
    pub fn from_candidate(c: &'a Candidate) -> Self {
        Self::new(&c.establishment, Some(c.city))
    }

    pub(crate) fn normalized(self) -> NormalizedEventKey {
        let without_possessive = has_possessive(self.establishment).then(|| {
            let lowercase = self.establishment.to_lowercase();
            normalize_name(&lowercase.replace("’s ", " ").replace("'s ", " "))
        });
        NormalizedEventKey {
            establishment: normalize_name(self.establishment),
            without_possessive,
            city: self.city,
        }
    }

    /// Exact name or an appended locality.
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        self.normalized().matches(&other.normalized())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NormalizedEventKey {
    establishment: String,
    without_possessive: Option<String>,
    city: Option<CoveredCity>,
}

impl NormalizedEventKey {
    #[must_use]
    pub(crate) fn matches(&self, other: &Self) -> bool {
        if self.city.zip(other.city).is_some_and(|(a, b)| a != b) {
            return false;
        }
        let (a, b) = (&self.establishment, &other.establishment);
        if a == b || extends(a, b) || extends(b, a) {
            return true;
        }
        // Limit spacing and possessive variants to full multi-word names.
        if !a.contains(' ') || !b.contains(' ') {
            return false;
        }
        if a.bytes()
            .filter(|&c| c != b' ')
            .eq(b.bytes().filter(|&c| c != b' '))
        {
            return true;
        }
        self.without_possessive
            .as_deref()
            .unwrap_or(self.establishment.as_str())
            == other
                .without_possessive
                .as_deref()
                .unwrap_or(other.establishment.as_str())
    }
}

fn has_possessive(name: &str) -> bool {
    name.contains('\'') || name.contains('’')
}

/// Same action type within ten days, or a different non-reopening type that day.
#[must_use]
pub(crate) fn same_event_scope(
    candidate_type: ActionType,
    candidate_date: Date,
    row_type: ActionType,
    row_date: Date,
) -> bool {
    if candidate_type == row_type {
        return (candidate_date - row_date).get_days().abs() <= 10;
    }
    candidate_type != ActionType::Reopened
        && row_type != ActionType::Reopened
        && candidate_date == row_date
}

#[cfg(test)]
#[path = "matching_test.rs"]
mod tests;
