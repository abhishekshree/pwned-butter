use anyhow::{Context, Result as AnyResult, bail};
use chrono::NaiveDate;

use crate::models::{Article, Candidate, CoveredCity, LlmAction, OutletType};
use crate::rules::RULES;

fn skip(article: &Article, reason: &str) -> Option<Candidate> {
    tracing::info!(url = %article.url, reason, "skipping unrelated record");
    None
}

impl Candidate {
    /// Out-of-scope reports return None. Incomplete records can be retried.
    pub fn try_new(action: LlmAction, article: &Article) -> AnyResult<Option<Self>> {
        let establishment =
            bounded_field(Some(&action.establishment), 200).context("no establishment named")?;
        let city = bounded_field(action.city.as_deref(), 120).context("no city named")?;
        let Some(city) = CoveredCity::parse(&city) else {
            return Ok(skip(article, "outside covered cities"));
        };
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
            .context("missing, invalid or post-publication action date")?;
        let details = bounded_field(action.details.as_deref(), 2000);

        let config = &RULES.quality;
        if establishment.starts_with(['\'', '"', '‘', '“']) {
            bail!("quote-led establishment");
        }
        let name = establishment.to_lowercase();
        let text = format!(
            "{name} {}",
            details.as_deref().unwrap_or_default().to_lowercase()
        );
        if config.no_action_yet.is_match(&text) {
            return Ok(skip(article, "no concrete action yet"));
        }
        if config.product_words.is_match(&name) {
            return Ok(skip(article, "establishment is a product, not an outlet"));
        }
        if config.regulator_words.is_match(&name) {
            return Ok(skip(
                article,
                "establishment is the regulator, not an outlet",
            ));
        }
        if establishment.split_whitespace().count() > config.max_establishment_words {
            bail!("establishment reads like a headline fragment");
        }
        if details
            .as_deref()
            .is_none_or(|d| d.chars().count() < config.min_details_chars)
        {
            bail!("no substantive details");
        }

        Ok(Some(Self {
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
        }))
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

#[cfg(test)]
#[path = "validation_test.rs"]
mod tests;
