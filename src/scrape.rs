use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result as AnyResult};
use chrono::{Duration as ChronoDuration, Utc};
use reqwest::Client;
use serde_json::json;
use sqlx::PgPool;
use tracing::instrument;

use crate::config::Config;

use crate::report::RunReport;
use crate::{artifacts, db, llm, news};

const SEEN_DAYS: i64 = 21;

pub async fn run_scrape(config: &Config) -> AnyResult<RunReport> {
    let http = Client::builder()
        .user_agent(news::USER_AGENT)
        .timeout(Duration::from_secs(60))
        .build()
        .context("build http client")?;
    let pool = db::pool(config).await?;
    let run_id = db::begin_run(&pool).await?;

    match scrape_once(&http, &pool, config).await {
        Ok(report) if report.articles_seen == 0 => {
            let error = "no articles seen; news fetch returned nothing";
            db::fail_run(&pool, run_id, error).await?;
            anyhow::bail!(error)
        }
        Ok(report) => {
            db::finish_run(&pool, run_id, &report, &config.llm.model).await?;
            anyhow::ensure!(
                !report.degraded(),
                "run {run_id}: incomplete LLM processing"
            );
            Ok(report)
        }
        Err(error) => {
            db::fail_run(&pool, run_id, &format!("{error:#}")).await?;
            Err(error)
        }
    }
}

#[instrument(skip_all, fields(seen_days = SEEN_DAYS, max_items = news::MAX_ITEMS))]
async fn scrape_once(http: &Client, pool: &PgPool, config: &Config) -> AnyResult<RunReport> {
    let seen = Utc::now() - ChronoDuration::days(SEEN_DAYS);
    let artifact_dir = std::env::var_os("ARTIFACT_DIR").map(PathBuf::from);

    let mut timings = json!({});
    let started = Instant::now();
    let items = news::fetch_items(http).await?;
    timings["feed_fetch"] = json!(started.elapsed().as_secs_f64());
    if let Some(dir) = &artifact_dir {
        artifacts::write_json(dir, "items.json", &items)?;
    }

    let started = Instant::now();
    let already_seen = db::seen_urls(pool, seen).await?;
    let articles_seen = items.len();
    let articles = news::enrich(http, items, &already_seen).await?;
    timings["article_enrichment"] = json!(started.elapsed().as_secs_f64());
    if let Some(dir) = &artifact_dir {
        artifacts::write_json(dir, "articles.json", &articles)?;
    }

    let started = Instant::now();
    let mut report = llm::extract(&config.llm, &articles).await?;
    timings["llm"] = json!(started.elapsed().as_secs_f64());
    let started = Instant::now();
    report.actions_upserted = db::upsert_actions(pool, &report.candidates).await?;
    timings["database_upsert"] = json!(started.elapsed().as_secs_f64());
    report.articles_seen = articles_seen;
    report.actions_skipped = report.candidates.len() - report.actions_upserted;
    let Some(dir) = artifact_dir else {
        return Ok(report);
    };
    let mut run = json!(report);
    run["degraded"] = json!(report.degraded());
    run["model"] = json!(config.llm.model);
    run["stage_seconds"] = timings;
    artifacts::write_json(&dir, "run.json", &run)?;
    Ok(report)
}
