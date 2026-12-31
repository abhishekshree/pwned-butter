use std::fs::{self, File};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result as AnyResult};
use chrono::{Duration as ChronoDuration, Utc};
use reqwest::Client;
use serde_json::json;
use tracing::info;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt;
use tracing_subscriber::layer::{Layer, SubscriberExt};

use fda_mumbai_tracker::config::{Llm, database_url};
use fda_mumbai_tracker::llm::Groq;
use fda_mumbai_tracker::{artifacts, db, news};

const SEEN_DAYS: i64 = 21;

#[tokio::main]
async fn main() -> AnyResult<()> {
    dotenvy::dotenv().ok();
    let dir = std::env::var_os("ARTIFACT_DIR").map(PathBuf::from);
    let dir = dir.as_deref();
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let stderr = fmt::layer()
        .with_writer(std::io::stderr)
        .with_target(false)
        .with_filter(filter);
    let artifacts = if let Some(dir) = dir {
        fs::create_dir_all(dir).context("create artifact directory")?;
        let file = File::create(dir.join("llm.jsonl")).context("create Groq log")?;
        Some(
            fmt::layer()
                .json()
                .with_writer(file)
                .with_filter(EnvFilter::new("artifact=debug")),
        )
    } else {
        None
    };
    tracing::subscriber::set_global_default(
        tracing_subscriber::registry().with(stderr).with(artifacts),
    )
    .context("initialize logging")?;
    let llm = Llm::from_env()?;
    let mut groq = Groq::new(&llm)?;
    let http = Client::builder()
        .user_agent(news::USER_AGENT)
        .timeout(Duration::from_secs(60))
        .build()
        .context("build http client")?;
    let pool = db::pool(&database_url()?).await?;
    let run_id = db::begin_run(&pool).await?;

    let result: AnyResult<_> = async {
        let seen = Utc::now() - ChronoDuration::days(SEEN_DAYS);

        let started = Instant::now();
        let (items, already_seen) =
            tokio::try_join!(news::fetch_items(&http), db::seen_urls(&pool, seen))?;
        let feed = started.elapsed().as_secs_f64();
        if let Some(dir) = dir {
            artifacts::write_json(dir, "items.json", &items)?;
        }

        let started = Instant::now();
        let articles_seen = items.len();
        let articles = news::enrich(&http, items, already_seen).await?;
        let enrichment = started.elapsed().as_secs_f64();
        if let Some(dir) = dir {
            artifacts::write_json(dir, "articles.json", &articles)?;
        }

        let started = Instant::now();
        let mut report = groq.process(&articles).await;
        let inference = started.elapsed().as_secs_f64();

        let started = Instant::now();
        report.actions_upserted = db::upsert_actions(&pool, &report.candidates).await?;
        let writes = started.elapsed().as_secs_f64();

        report.articles_seen = articles_seen;
        report.actions_skipped = report.candidates.len() - report.actions_upserted;
        let Some(dir) = dir else {
            return Ok(report);
        };
        let mut run = json!(report);
        run["degraded"] = json!(report.degraded());
        run["model"] = json!(llm.model);
        run["stage_seconds"] = json!({
            "feed_fetch": feed, "article_enrichment": enrichment,
            "llm": inference, "database_upsert": writes
        });
        artifacts::write_json(dir, "run.json", &run)?;
        Ok(report)
    }
    .await;
    let report = match result {
        Ok(report) => report,
        Err(error) => {
            db::fail_run(&pool, run_id, &format!("{error:#}")).await?;
            return Err(error);
        }
    };
    db::finish_run(&pool, run_id, &report, &llm.model).await?;
    anyhow::ensure!(
        !report.degraded(),
        "run {run_id}: incomplete LLM processing"
    );
    info!(
        run_id,
        seen = report.articles_seen,
        new = report.articles_new,
        inserted = report.actions_upserted,
        calls = report.metrics.total_calls(),
        rejected = report.metrics.rejected,
        "scrape complete"
    );
    Ok(())
}
