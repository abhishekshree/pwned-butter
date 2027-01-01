//! Run database-free inference checks against the fixed evaluation articles.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result as AnyResult, bail};
use fda_mumbai_tracker::config::Llm;
use fda_mumbai_tracker::llm::{Client, ProcessObservations};
use fda_mumbai_tracker::models::{Article, LlmAction};
use fda_mumbai_tracker::news;
use fda_mumbai_tracker::report::{RunMetrics, RunReport};
use reqwest::Response;
use serde::{Deserialize, Serialize};

const FIXTURE_VERSION: &str = "evaluation-cases-v2";

#[derive(Deserialize)]
struct Corpus {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    id: String,
    article: Article,
}

#[derive(Serialize)]
struct Predictions {
    cases: Vec<Prediction>,
    #[serde(rename = "unfinished_case_ids")]
    unfinished_case_ids: Vec<String>,
}

#[derive(Serialize)]
struct Prediction {
    case_id: String,
    triaged: bool,
    actions: Vec<LlmAction>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Metrics<'a> {
    run_date: String,
    revision: String,
    diff_identity: String,
    fixture_version: &'static str,
    model_order: Vec<String>,
    elapsed_ms: u128,
    report: &'a RunMetrics,
    processed_count: usize,
    unfinished_case_ids: Vec<String>,
}

#[tokio::main]
async fn main() -> AnyResult<()> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_else(|| "replay".to_owned());
    let mut case_id = None;
    let mut all = false;
    let mut out = PathBuf::from("target/local-check/predictions.json");
    let mut limit = 5_usize;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--case" => case_id = Some(args.next().context("--case requires an ID")?),
            "--all" => all = true,
            "--out" => out = PathBuf::from(args.next().context("--out requires a path")?),
            "--limit" => {
                limit = args
                    .next()
                    .context("--limit requires a number")?
                    .parse()
                    .context("--limit must be a positive number")?;
                if limit == 0 {
                    bail!("--limit must be positive");
                }
            }
            _ => bail!("unknown argument: {arg}"),
        }
    }
    if case_id.is_some() && all {
        bail!("choose either --case or --all");
    }
    if mode == "live-web" {
        web_check(limit).await?;
        return Ok(());
    }
    let corpus: Corpus = serde_json::from_str(include_str!("evaluation/cases.json"))
        .context("parse bundled evaluation corpus")?;
    let mut cases = corpus.cases;
    let mut omitted = Vec::new();
    if let Some(id) = &case_id {
        cases.retain(|case| {
            if case.id == *id {
                true
            } else {
                omitted.push(case.id.clone());
                false
            }
        });
        if cases.is_empty() {
            bail!("unknown evaluation case: {id}");
        }
    }
    if mode == "live-model" && case_id.is_none() && !all {
        bail!("live-model requires --case ID or --all");
    }
    let articles: Vec<_> = cases.iter().map(|case| case.article.clone()).collect();
    let started = Instant::now();
    let (report, observations, model_order) = run(&mode, &articles).await?;
    let elapsed_ms = started.elapsed().as_millis();
    let processed: HashSet<_> = report.processed_urls.iter().collect();
    let triaged: HashSet<_> = observations.triaged_urls.iter().collect();
    let unfinished_case_ids = cases
        .iter()
        .zip(&articles)
        .filter(|(_, article)| !processed.contains(&article.url))
        .map(|(case, _)| case.id.clone())
        .collect::<Vec<_>>();
    let predictions = Predictions {
        cases: cases
            .iter()
            .zip(&articles)
            .map(|(case, article)| Prediction {
                case_id: case.id.clone(),
                triaged: triaged.contains(&article.url),
                actions: observations
                    .actions
                    .iter()
                    .filter(|(url, _)| url == &article.url)
                    .map(|(_, action)| action.clone())
                    .collect(),
            })
            .collect(),
        unfinished_case_ids: unfinished_case_ids.iter().cloned().chain(omitted).collect(),
    };
    let metrics = Metrics {
        run_date: jiff::Timestamp::now().to_string(),
        revision: command_output("git", &["rev-parse", "--short", "HEAD"]),
        diff_identity: diff_identity(),
        fixture_version: FIXTURE_VERSION,
        model_order,
        elapsed_ms,
        report: &report.metrics,
        processed_count: report.processed_urls.len(),
        unfinished_case_ids,
    };
    write_results(&out, &predictions, &metrics)?;
    anyhow::ensure!(
        metrics.unfinished_case_ids.is_empty(),
        "{} requested cases unfinished, see metrics",
        metrics.unfinished_case_ids.len()
    );
    Ok(())
}

async fn run(
    mode: &str,
    articles: &[Article],
) -> AnyResult<(RunReport, ProcessObservations, Vec<String>)> {
    let model_order;
    let (report, observations) = match mode {
        "replay" => {
            model_order = vec![
                "qwen/qwen3.8-27b".to_owned(),
                "openai/gpt-oss-120b".to_owned(),
            ];
            let selected = serde_json::json!({"indices": (0..articles.len()).collect::<Vec<_>>()});
            let mut responses = vec![completion(&selected.to_string())];
            responses
                .extend((0..articles.len().div_ceil(4)).map(|_| completion(r#"{"actions":[]}"#)));
            process(
                Client::replay(&["qwen/qwen3.8-27b", "openai/gpt-oss-120b"], responses),
                articles,
            )
            .await
        }
        "live-model" => {
            dotenvy::dotenv().ok();
            let config = Llm::from_env()?;
            model_order = std::iter::once(config.model.clone())
                .chain(config.fallbacks.iter().cloned())
                .collect();
            process(Client::new(&config)?, articles).await
        }
        _ => bail!("mode must be replay, live-model or live-web"),
    };
    Ok((report, observations, model_order))
}

fn write_results(out: &Path, predictions: &Predictions, metrics: &Metrics<'_>) -> AnyResult<()> {
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    fs::write(out, serde_json::to_vec_pretty(predictions)?)
        .with_context(|| format!("write {}", out.display()))?;
    let metrics_path = out.with_extension("metrics.json");
    fs::write(&metrics_path, serde_json::to_vec_pretty(metrics)?)
        .with_context(|| format!("write {}", metrics_path.display()))?;
    println!("predictions: {}", out.display());
    println!("metrics: {}", metrics_path.display());
    Ok(())
}

async fn web_check(limit: usize) -> AnyResult<()> {
    let http = reqwest::Client::builder()
        .user_agent(news::USER_AGENT)
        .timeout(Duration::from_secs(60))
        .build()
        .context("build web check client")?;
    let discovery = news::fetch_items(&http).await?;
    let discovered = discovery.len();
    let items = discovery.into_iter().take(limit).collect();
    let enrichment = news::enrich(&http, items, HashSet::<String>::new()).await?;
    let mut summary = serde_json::to_value(&enrichment)?;
    summary["discovered"] = serde_json::json!(discovered);
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}

async fn process(mut client: Client<'_>, articles: &[Article]) -> (RunReport, ProcessObservations) {
    client.process_observed(articles).await
}

fn completion(content: &str) -> Response {
    let body = serde_json::json!({
        "choices": [{"finish_reason":"stop", "message":{"content":content}}],
        "usage": {"prompt_tokens":1,"completion_tokens":1}
    });
    http::Response::new(body.to_string()).into()
}

fn command_output(command: &str, args: &[&str]) -> String {
    Command::new(command)
        .args(args)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map_or_else(
            || "unavailable".to_owned(),
            |output| String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        )
}

fn diff_identity() -> String {
    use std::hash::{DefaultHasher, Hasher};
    let mut hash = DefaultHasher::new();
    let paths = command_output(
        "git",
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            "src",
            "examples",
            "Cargo.lock",
            "Cargo.toml",
        ],
    );
    for path in paths.lines() {
        hash.write(path.as_bytes());
        if let Ok(bytes) = fs::read(path) {
            hash.write(&bytes);
        }
    }
    format!("{:016x}", hash.finish())
}
