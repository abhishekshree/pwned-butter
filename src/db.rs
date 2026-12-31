use std::collections::HashSet;
use std::time::Duration;

use anyhow::{Context, Result as AnyResult};
use jiff::{Timestamp, civil::Date};
use jiff_sqlx::ToSqlx;
use serde_json::json;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

use crate::config::SecretString;
use crate::matching::{EventKey, NormalizedEventKey, same_event_scope};
use crate::models::{ActionType, Candidate, CoveredCity};
use crate::report::RunReport;

pub async fn pool(database_url: &SecretString) -> AnyResult<PgPool> {
    PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(15))
        .connect(database_url.expose())
        .await
        .context("connect to neon")
}

pub async fn seen_urls(pool: &PgPool, cutoff: Timestamp) -> AnyResult<HashSet<String>> {
    Ok(
        sqlx::query_scalar::<_, String>(include_str!("db/seen_urls.sql"))
            .bind(cutoff.to_sqlx())
            .fetch_all(pool)
            .await?
            .into_iter()
            .collect(),
    )
}

#[derive(Debug, Clone)]
struct ExistingAction {
    key: NormalizedEventKey,
    action_type: ActionType,
    action_date: Date,
}

impl ExistingAction {
    fn from_row(
        establishment: &str,
        city: Option<&str>,
        action_type: &str,
        action_date: Date,
    ) -> AnyResult<Self> {
        let action_type = action_type
            .parse()
            .with_context(|| format!("parse stored action type {action_type:?}"))?;
        Ok(Self {
            key: EventKey::new(establishment, city.and_then(CoveredCity::parse)).normalized(),
            action_type,
            action_date,
        })
    }

    fn from_candidate(row: &Candidate) -> Self {
        Self {
            key: EventKey::from_candidate(row).normalized(),
            action_type: row.action_type,
            action_date: row.action_date,
        }
    }
}

fn already_recorded(row: &Candidate, existing: &[ExistingAction]) -> bool {
    let key = EventKey::from_candidate(row).normalized();
    existing.iter().any(|action| {
        same_event_scope(
            row.action_type,
            row.action_date,
            action.action_type,
            action.action_date,
        ) && key.matches(&action.key)
    })
}

async fn actions_in_windows(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    dates: &[Date],
) -> AnyResult<Vec<ExistingAction>> {
    let dates = dates.iter().map(|date| date.to_sqlx()).collect::<Vec<_>>();
    let rows: Vec<(String, Option<String>, String, jiff_sqlx::Date)> =
        sqlx::query_as(include_str!("db/actions_in_windows.sql"))
            .bind(dates.as_slice())
            .fetch_all(&mut **tx)
            .await
            .context("load nearby actions for deduplication")?;

    rows.into_iter()
        .map(|(establishment, city, action_type, action_date)| {
            ExistingAction::from_row(
                &establishment,
                city.as_deref(),
                &action_type,
                action_date.to_jiff(),
            )
        })
        .collect()
}

async fn insert_action(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    row: &Candidate,
) -> AnyResult<bool> {
    let result = sqlx::query(include_str!("db/insert_action.sql"))
        .bind(&row.establishment)
        .bind(&row.area)
        .bind(row.city.as_str())
        .bind(&row.brand)
        .bind(&row.operator)
        .bind(row.outlet_type.map(<&'static str>::from))
        .bind(<&'static str>::from(row.action_type))
        .bind(row.action_date.to_sqlx())
        .bind(&row.violations)
        .bind(row.compliance_score)
        .bind(&row.fssai_number)
        .bind(&row.details)
        .bind(&row.platforms)
        .bind(&row.source_url)
        .bind(&row.source_publisher)
        .bind(&row.source_headline)
        .bind(row.published_at.map(ToSqlx::to_sqlx))
        .execute(&mut **tx)
        .await
        .context("insert action")?;
    Ok(result.rows_affected() > 0)
}

/// `EventKey` is the dedup authority; the SQL EXCLUDE constraint is the backstop.
pub async fn upsert_actions(pool: &PgPool, rows: &[Candidate]) -> AnyResult<usize> {
    if rows.is_empty() {
        return Ok(0);
    }

    let mut dates = rows.iter().map(|row| row.action_date).collect::<Vec<_>>();
    dates.sort_unstable();
    dates.dedup();

    let mut tx = pool.begin().await?;
    // Serialize application writers so the prefetch sees the prior batch.
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('fda-mumbai-tracker:actions-upsert', 0))",
    )
    .execute(&mut *tx)
    .await
    .context("serialize action upserts")?;

    let existing = actions_in_windows(&mut tx, &dates).await?;
    let inserted = insert_batch(rows, existing, async |row| {
        insert_action(&mut tx, row).await
    })
    .await?;
    tx.commit().await?;
    Ok(inserted)
}

async fn insert_batch(
    rows: &[Candidate],
    mut existing: Vec<ExistingAction>,
    mut insert: impl AsyncFnMut(&Candidate) -> AnyResult<bool>,
) -> AnyResult<usize> {
    let mut inserted = 0;
    for row in rows {
        if already_recorded(row, &existing) {
            continue;
        }
        if insert(row).await? {
            inserted += 1;
            existing.push(ExistingAction::from_candidate(row));
        }
    }
    Ok(inserted)
}

pub async fn begin_run(pool: &PgPool) -> AnyResult<i64> {
    sqlx::query_scalar("INSERT INTO fetch_runs (status) VALUES ('running') RETURNING id")
        .fetch_one(pool)
        .await
        .context("start scrape run")
}

pub async fn finish_run(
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
    .bind(if report.degraded() { "error" } else { "ok" })
    .bind(report.degraded().then_some("incomplete LLM processing"))
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn fail_run(pool: &PgPool, run_id: i64, error: &str) -> AnyResult<()> {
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
