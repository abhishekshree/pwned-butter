use std::collections::HashSet;
use std::time::Duration;

use anyhow::{Context, Result as AnyResult};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Row};

use crate::config::Config;
use crate::domain::{Candidate, CoveredCity, EventKey};
use crate::models::ActionType;
use crate::report::{RunReport, StoreOutcome};

pub async fn pool(config: &Config) -> AnyResult<PgPool> {
    PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(15))
        .connect(config.database_url.expose())
        .await
        .context("connect to neon")
}

pub(crate) async fn seen_urls(pool: &PgPool, cutoff: DateTime<Utc>) -> AnyResult<HashSet<String>> {
    // Give an incomplete source one more attempt within the seen window,
    // even if another outlet from the same roundup was already inserted.
    Ok(sqlx::query_scalar::<_, String>(
        "WITH retries AS (
             SELECT jsonb_array_elements_text(details->'retry_urls') AS url
             FROM fetch_runs WHERE started_at > $1
         )
         SELECT source_url FROM actions WHERE created_at > $1
         EXCEPT SELECT url FROM retries
         UNION SELECT url FROM retries GROUP BY url HAVING count(*) >= 2
         UNION
             SELECT jsonb_array_elements_text(details->'processed_urls')
             FROM fetch_runs WHERE started_at > $1",
    )
    .bind(cutoff)
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect())
}

const INSERT_SQL: &str = "INSERT INTO actions (
            establishment, area, city, brand, operator, outlet_type, action_type,
            action_date, violations, compliance_score, fssai_number, details,
            platforms, source_url, source_publisher, source_headline, published_at
         ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17)
         ON CONFLICT DO NOTHING";

/// Same action type anywhere in the window, or a different type on the same
/// day. Reopenings stay separate so a suspension is not swallowed.
fn same_event_scope(
    candidate_type: ActionType,
    candidate_date: NaiveDate,
    row_type: &str,
    row_date: NaiveDate,
) -> bool {
    let Ok(row_type) = row_type.parse::<ActionType>() else {
        return false;
    };
    if row_type == candidate_type {
        return true;
    }
    if candidate_type == ActionType::Reopened || row_type == ActionType::Reopened {
        return false;
    }
    row_date == candidate_date
}

/// `EventKey` is the dedup authority; the SQL EXCLUDE constraint is the backstop.
pub(crate) async fn upsert_actions(pool: &PgPool, rows: &[Candidate]) -> AnyResult<StoreOutcome> {
    let mut tx = pool.begin().await?;
    let mut outcome = StoreOutcome::default();
    for r in rows {
        // Two inclusive five-day SQL ranges overlap up to ten days apart.
        let key = EventKey::from_candidate(r);
        let candidates: Vec<(String, Option<String>, String, NaiveDate)> = sqlx::query_as(
            "SELECT establishment, city, action_type, action_date FROM actions
                 WHERE action_date BETWEEN $1 - 10 AND $1 + 10",
        )
        .bind(r.action_date)
        .fetch_all(&mut *tx)
        .await
        .context("load nearby actions for deduplication")?;
        if candidates.iter().any(|(name, city, row_type, row_date)| {
            same_event_scope(r.action_type, r.action_date, row_type, *row_date)
                && key.matches(&EventKey::new(
                    name,
                    city.as_deref().and_then(CoveredCity::parse),
                ))
        }) {
            outcome.skipped += 1;
            continue;
        }
        let written = usize::try_from(
            sqlx::query(INSERT_SQL)
                .bind(&r.establishment)
                .bind(&r.area)
                .bind(r.city.as_str())
                .bind(&r.brand)
                .bind(&r.operator)
                .bind(r.outlet_type.map(|t| t.to_string()))
                .bind(r.action_type.to_string())
                .bind(r.action_date)
                .bind(&r.violations)
                .bind(r.compliance_score)
                .bind(&r.fssai_number)
                .bind(&r.details)
                .bind(&r.platforms)
                .bind(&r.source_url)
                .bind(&r.source_publisher)
                .bind(&r.source_headline)
                .bind(r.published_at)
                .execute(&mut *tx)
                .await?
                .rows_affected(),
        )?;
        outcome.inserted += written;
        outcome.skipped += usize::from(written == 0);
    }
    tx.commit().await?;
    Ok(outcome)
}

pub(crate) async fn begin_run(pool: &PgPool) -> AnyResult<i64> {
    let row = sqlx::query("INSERT INTO fetch_runs (status) VALUES ('running') RETURNING id")
        .fetch_one(pool)
        .await?;
    row.try_get("id").map_err(Into::into)
}

pub(crate) async fn finish_run(
    pool: &PgPool,
    run_id: i64,
    report: &RunReport,
    model: &str,
) -> AnyResult<()> {
    let mut details_json = report.to_details();
    details_json["model"] = json!(model);

    sqlx::query(
        "UPDATE fetch_runs SET finished_at = now(), status = $7, error = $8,
         articles_seen = $1, articles_new = $2, actions_upserted = $3, llm_calls = $4, details = $5
         WHERE id = $6",
    )
    .bind(i64::try_from(report.articles_seen)?)
    .bind(i64::try_from(report.articles_new)?)
    .bind(i64::try_from(report.actions_upserted)?)
    .bind(i64::try_from(report.metrics.total_calls())?)
    .bind(&details_json)
    .bind(run_id)
    .bind(if report.degraded { "error" } else { "ok" })
    .bind(report.degraded.then_some("incomplete LLM processing"))
    .execute(pool)
    .await?;
    Ok(())
}

pub(crate) async fn fail_run(pool: &PgPool, run_id: i64, error: &str) -> AnyResult<()> {
    sqlx::query(
        "UPDATE fetch_runs SET finished_at = now(), status = 'error', error = $1 WHERE id = $2",
    )
    .bind(error)
    .bind(run_id)
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
#[path = "db_test.rs"]
mod tests;
