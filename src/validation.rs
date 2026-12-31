use anyhow::{Context, Result as AnyResult, bail};
use jiff::{
    civil::Date,
    tz::{Offset, TimeZone},
};

use crate::models::{Article, Candidate, CoveredCity, LlmAction, OutletType};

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
        let india = TimeZone::fixed(Offset::from_seconds(19_800)?);
        let action_date = action
            .action_date
            .as_deref()
            .and_then(|raw| Date::strptime("%Y-%m-%d", raw.trim()).ok())
            // RSS timestamps are UTC, but the outlet's calendar day is in India.
            .filter(|date| {
                article
                    .published
                    .is_none_or(|published| *date <= published.to_zoned_datetime(india).date())
            })
            .context("missing, invalid or post-publication action date")?;
        let details = bounded_field(action.details.as_deref(), 2000);

        if establishment.starts_with(['\'', '"', '‘', '“']) {
            bail!("quote-led establishment");
        }
        let name = establishment.to_lowercase();
        let text = format!(
            "{name} {}",
            details.as_deref().unwrap_or_default().to_lowercase()
        );
        if [
            "awaits repl",
            "awaiting respon",
            "reply awaited",
            "response awaited",
            "seeks explanation",
            "seeks reply",
            "sought explanation",
            "yet to respond",
        ]
        .iter()
        .any(|phrase| text.contains(phrase))
        {
            return Ok(skip(article, "no concrete action yet"));
        }
        if ["tablet", "syrup", "medicine", "drug"]
            .iter()
            .any(|word| name.contains(word))
        {
            return Ok(skip(article, "establishment is a product, not an outlet"));
        }
        if name.contains("fda") {
            return Ok(skip(
                article,
                "establishment is the regulator, not an outlet",
            ));
        }
        if establishment.split_whitespace().count() > 9 {
            bail!("establishment reads like a headline fragment");
        }
        if details.as_deref().is_none_or(|d| d.chars().count() < 20) {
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
            source_publisher: nonempty(article.source.as_deref()).map(str::to_owned),
            source_headline: Some(article.title.clone()),
            published_at: article.published,
        }))
    }
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("null"))
}

fn bounded_field(value: Option<&str>, max: usize) -> Option<String> {
    Some(crate::prefix(nonempty(value)?, max).trim_end().to_owned())
}

#[cfg(test)]
#[path = "validation_test.rs"]
mod tests;
