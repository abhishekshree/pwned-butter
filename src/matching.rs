use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::models::{Candidate, CoveredCity};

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

    /// Exact name or an appended locality.
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        // A chain's outlets in different known cities are different events.
        // Comparing the enum keeps "Mumbai" and "Mumbai Suburban" equal.
        if let Some((a, b)) = self.city.zip(other.city)
            && a != b
        {
            return false;
        }
        let (a, b) = (
            normalize_name(self.establishment),
            normalize_name(other.establishment),
        );
        if a == b || extends(&a, &b) || extends(&b, &a) {
            return true;
        }
        // Limit spacing and possessive variants to full multi-word names.
        if !a.contains(' ') || !b.contains(' ') {
            return false;
        }
        if a.replace(' ', "") == b.replace(' ', "") {
            return true;
        }
        let without_possessive = |name: &str| {
            normalize_name(&name.to_lowercase().replace("’s ", " ").replace("'s ", " "))
        };
        without_possessive(self.establishment) == without_possessive(other.establishment)
    }
}
