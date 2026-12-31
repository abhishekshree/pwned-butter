use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result as AnyResult;
use chrono::{Duration as ChronoDuration, Utc};
use serde_json::json;
use tracing::instrument;

use crate::artifacts;
use crate::config::Config;
use crate::context::AppContext;
use crate::db;
use crate::llm;
use crate::news;
use crate::report::{RunReport, StoreOutcome};

const SEEN_DAYS: i64 = 21;

pub async fn run_scrape(config: &Config, ctx: &AppContext) -> AnyResult<RunReport> {
    let run_id = db::begin_run(&ctx.db).await?;

    match scrape_once(ctx, config).await {
        // An empty feed is a source outage, not a quiet day. Record it as one before failing.
        Ok(report) if report.articles_seen == 0 => {
            let error = "no articles seen; news fetch returned nothing";
            db::fail_run(&ctx.db, run_id, error).await?;
            anyhow::bail!("{error}")
        }
        Ok(report) => {
            db::finish_run(&ctx.db, run_id, &report, &config.llm.model).await?;
            anyhow::ensure!(!report.degraded, "run {run_id}: incomplete LLM processing");
            Ok(report)
        }
        Err(error) => {
            db::fail_run(&ctx.db, run_id, &format!("{error:#}")).await?;
            Err(error)
        }
    }
}

fn dump_artifact<T: serde::Serialize>(
    dir: Option<&PathBuf>,
    name: &str,
    value: &T,
) -> AnyResult<()> {
    let Some(dir) = dir else {
        return Ok(());
    };
    artifacts::write_json(dir, name, value)
}

#[instrument(skip_all, fields(seen_days = SEEN_DAYS, max_items = news::MAX_ITEMS))]
async fn scrape_once(ctx: &AppContext, config: &Config) -> AnyResult<RunReport> {
    let seen = Utc::now() - ChronoDuration::days(SEEN_DAYS);
    let artifact_dir = std::env::var_os("ARTIFACT_DIR").map(PathBuf::from);

    let started = Instant::now();
    let items = news::fetch_items(&ctx.http).await?;
    let feed_fetch_seconds = started.elapsed().as_secs_f64();
    dump_artifact(artifact_dir.as_ref(), "items.json", &items)?;

    let started = Instant::now();
    let already_seen = db::seen_urls(&ctx.db, seen).await?;
    let articles_seen = items.len();
    let articles = news::enrich(&ctx.http, items, &already_seen, news::MAX_ITEMS).await?;
    let article_enrichment_seconds = started.elapsed().as_secs_f64();
    dump_artifact(artifact_dir.as_ref(), "articles.json", &articles)?;
    let articles_new = articles.len();

    let started = Instant::now();
    let extraction = llm::extract(config, &articles).await?;
    let llm_seconds = started.elapsed().as_secs_f64();
    let started = Instant::now();
    let StoreOutcome { inserted, skipped } =
        db::upsert_actions(&ctx.db, &extraction.candidates).await?;
    let database_upsert_seconds = started.elapsed().as_secs_f64();
    let report = RunReport {
        articles_seen,
        articles_new,
        processed_urls: extraction.processed_urls,
        actions_skipped: skipped,
        actions_upserted: inserted,
        metrics: extraction.metrics,
        degraded: extraction.degraded,
    };
    let mut run = report.to_details();
    run["articles_seen"] = json!(articles_seen);
    run["articles_new"] = json!(articles_new);
    run["actions_upserted"] = json!(inserted);
    run["model"] = json!(config.llm.model);
    run["candidates"] = json!(extraction.candidates);
    run["stage_seconds"] = json!({
        "feed_fetch": feed_fetch_seconds,
        "article_enrichment": article_enrichment_seconds,
        "llm": llm_seconds,
        "database_upsert": database_upsert_seconds,
    });
    dump_artifact(artifact_dir.as_ref(), "run.json", &run)?;
    Ok(report)
}

#[cfg(test)]
#[path = "scrape_test.rs"]
mod tests;
