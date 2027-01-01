use std::time::{Duration, Instant};

use anyhow::{Context, Result as AnyResult};
use jiff::{SignedDuration, Timestamp};
use reqwest::Client as HttpClient;
use tracing::{info, warn};

use fda_mumbai_tracker::config::{Llm, database_url};
use fda_mumbai_tracker::llm::Client as InferenceClient;
use fda_mumbai_tracker::logging;
use fda_mumbai_tracker::report::StageSeconds;
use fda_mumbai_tracker::{db, news};

const SEEN_DAYS: i64 = 21;

#[tokio::main]
async fn main() -> AnyResult<()> {
    dotenvy::dotenv().ok();
    logging::init()?;
    let llm = Llm::from_env()?;
    let mut inference = InferenceClient::new(&llm)?;
    let http = HttpClient::builder()
        .user_agent(news::USER_AGENT)
        .timeout(Duration::from_secs(60))
        .build()
        .context("build http client")?;
    let pool = db::pool(&database_url()?).await?;
    let run_id = db::begin_run(&pool).await?;

    let result: AnyResult<_> = async {
        let seen = Timestamp::now().checked_sub(SignedDuration::from_hours(SEEN_DAYS * 24))?;

        let started = Instant::now();
        let (discovery, already_seen) =
            tokio::try_join!(news::fetch_items(&http), db::seen_urls(&pool, seen))?;
        let feed = started.elapsed().as_secs_f64();

        let started = Instant::now();
        let articles_seen = discovery.len();
        let enrichment_report = news::enrich(&http, discovery, already_seen).await?;
        let enrichment = started.elapsed().as_secs_f64();

        let started = Instant::now();
        let mut report = inference.process(&enrichment_report.articles).await;
        let inference = started.elapsed().as_secs_f64();

        let started = Instant::now();
        report.actions_upserted = db::upsert_actions(&pool, &report.candidates).await?;
        let writes = started.elapsed().as_secs_f64();

        report.articles_seen = articles_seen;
        report.web_metrics = serde_json::to_value(&enrichment_report)?;
        report.actions_skipped = report.candidates.len() - report.actions_upserted;
        report.stage_seconds = StageSeconds {
            feed_fetch: feed,
            article_enrichment: enrichment,
            llm: inference,
            database_upsert: writes,
        };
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
    if report.zero_candidate_warning() {
        warn!(
            selected = report.metrics.selected,
            rejected = report.metrics.rejected,
            selected_without_actions = report.metrics.selected_without_actions,
            "many sources selected but no validated actions produced"
        );
    }
    let mut summary = report.to_details();
    summary["articles_seen"] = serde_json::json!(report.articles_seen);
    summary["articles_new"] = serde_json::json!(report.articles_new);
    summary["actions_upserted"] = serde_json::json!(report.actions_upserted);
    summary["candidates"] = serde_json::json!(report.candidates.len());
    summary["model"] = serde_json::json!(llm.model);
    println!("{summary}");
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
