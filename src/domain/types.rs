//! Validated domain types.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use strum::{EnumIter, IntoEnumIterator};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::error::Rejection;
use crate::models::{ActionType, LlmAction, OutletType};
use crate::rules::rules;

/// The only cities this tracker covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, Serialize)]
pub enum CoveredCity {
    Mumbai,
    Pune,
    Thane,
    NaviMumbai,
    Lonavala,
}

impl CoveredCity {
    /// Accepts locality qualifiers ("Mumbai Suburban") but not prefix lookalikes ("Mumbaiwadi").
    pub fn parse(raw: &str) -> Option<Self> {
        let value = raw.trim().to_lowercase();
        Self::iter()
            .filter(|city| {
                let name = city.as_str().to_lowercase();
                value
                    .strip_prefix(&name)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
            })
            .max_by_key(|city| city.as_str().len())
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mumbai => "Mumbai",
            Self::Pune => "Pune",
            Self::Thane => "Thane",
            Self::NaviMumbai => "Navi Mumbai",
            Self::Lonavala => "Lonavala",
        }
    }
}

/// An RSS item after enrichment, with its canonical URL resolved.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Article {
    pub title: String,
    pub url: String,
    pub source: Option<String>,
    pub published: Option<DateTime<Utc>>,
    pub snippet: Option<String>,
}

impl Article {
    pub fn haystack(&self) -> String {
        format!(
            "{} {} {}",
            self.title,
            self.snippet.as_deref().unwrap_or(""),
            self.source.as_deref().unwrap_or("")
        )
        .to_lowercase()
    }
}

/// A validated record ready for persistence and the insert DTO.
#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub establishment: String,
    pub area: Option<String>,
    pub city: CoveredCity,
    pub brand: Option<String>,
    pub operator: Option<String>,
    pub outlet_type: Option<OutletType>,
    pub action_type: ActionType,
    pub action_date: NaiveDate,
    pub violations: Vec<String>,
    pub compliance_score: Option<i32>,
    pub fssai_number: Option<String>,
    pub details: Option<String>,
    pub platforms: Vec<String>,
    pub source_url: String,
    pub source_publisher: Option<String>,
    pub source_headline: Option<String>,
    pub published_at: Option<DateTime<Utc>>,
}

impl Candidate {
    /// Unknown outlet codes become `None` because the DB column is nullable.
    pub fn try_new(action: LlmAction, article: &Article) -> Result<Self, Rejection> {
        let establishment =
            bounded_field(Some(&action.establishment), 200).ok_or(Rejection::NoEstablishment)?;
        let city = bounded_field(action.city.as_deref(), 120).ok_or(Rejection::NoCity)?;
        let city = CoveredCity::parse(&city).ok_or(Rejection::OutOfScopeCity)?;
        let action_date = action
            .action_date
            .as_deref()
            .and_then(|raw| NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").ok())
            // RSS timestamps are UTC, but the outlet's calendar day is in India.
            .filter(|date| {
                article.published.is_none_or(|published| {
                    *date <= (published + chrono::Duration::minutes(330)).date_naive()
                })
            })
            .ok_or(Rejection::NoActionDate)?;
        let details = bounded_field(action.details.as_deref(), 2000);

        let config = &rules().quality;
        let lower = establishment.to_lowercase();
        let hay = format!(
            "{lower} {}",
            details.as_deref().unwrap_or("").to_lowercase()
        );
        if lower.starts_with(['\'', '"', '‘', '“']) {
            return Err(Rejection::QuoteLedEstablishment);
        }
        if config.no_action_yet.iter().any(|w| hay.contains(w)) {
            return Err(Rejection::PendingAction);
        }
        if config.product_words.iter().any(|w| lower.contains(w)) {
            return Err(Rejection::ProductNotOutlet);
        }
        if config.regulator_words.iter().any(|w| lower.contains(w)) {
            return Err(Rejection::RegulatorNotOutlet);
        }
        if establishment.split_whitespace().count() > config.max_establishment_words {
            return Err(Rejection::HeadlineFragment);
        }
        if details
            .as_deref()
            .is_none_or(|d| d.chars().count() < config.min_details_chars)
        {
            return Err(Rejection::NoSubstantiveDetails);
        }

        Ok(Self {
            establishment,
            area: bounded_field(action.area.as_deref(), 120),
            city,
            brand: bounded_field(action.brand.as_deref(), 120),
            operator: bounded_field(action.operator.as_deref(), 200),
            outlet_type: action
                .outlet_type
                .as_deref()
                .and_then(|raw| raw.trim().parse::<OutletType>().ok()),
            action_type: action.action_type,
            action_date,
            violations: action
                .violations
                .into_iter()
                .map(|value| value.trim().chars().take(300).collect::<String>())
                .filter(|value| !value.is_empty())
                .take(5)
                .collect(),
            compliance_score: action
                .compliance_score
                .filter(|score| (0..=100).contains(score)),
            fssai_number: bounded_field(action.fssai_number.as_deref(), 64),
            details,
            platforms: action
                .platforms
                .into_iter()
                .map(|value| value.trim().to_lowercase())
                .filter(|value| !value.is_empty())
                .take(6)
                .collect(),
            source_url: article.url.clone(),
            source_publisher: nonempty(article.source.as_deref()),
            source_headline: Some(article.title.clone()),
            published_at: article.published,
        })
    }
}

fn nonempty(v: Option<&str>) -> Option<String> {
    v.map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("null"))
        .map(str::to_string)
}

fn bounded_field(value: Option<&str>, max: usize) -> Option<String> {
    let mut value = nonempty(value)?;
    if let Some((end, _)) = value.char_indices().nth(max) {
        value.truncate(end);
        value.truncate(value.trim_end().len());
    }
    Some(value)
}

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
    pub fn new(establishment: &'a str, city: Option<CoveredCity>) -> Self {
        Self {
            establishment,
            city,
        }
    }

    pub fn from_candidate(c: &'a Candidate) -> Self {
        Self::new(&c.establishment, Some(c.city))
    }

    /// Exact name or an appended locality.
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
