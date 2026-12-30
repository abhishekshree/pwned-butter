use std::cmp::Reverse;
use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result as AnyResult};
use chrono::{DateTime, Utc};
use rss::Channel;
use scraper::{Html, Selector};
use tokio::sync::Semaphore;
use tokio::time::sleep;
use tracing::{error, info, instrument, warn};
use urlencoding::encode;

use crate::domain::Article;
use crate::rules::rules;

pub(crate) const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub(crate) const MAX_ITEMS: usize = 100;
const FETCH_CONCURRENCY: usize = 8;
/// One huge publisher page can OOM the run before the snippet is truncated.
const MAX_ARTICLE_BYTES: u64 = 5 * 1024 * 1024;
// Limit concurrent requests to the same RSS host.
const RSS_CONCURRENCY: usize = 4;

fn news_url(query: &str) -> String {
    format!(
        "https://www.bing.com/news/search?q={}&format=rss",
        encode(query)
    )
}

// Bing wraps publisher links in apiclick.aspx; the real URL is its `url` param.
fn article_url(link: &str) -> String {
    let Ok(parsed) = reqwest::Url::parse(link) else {
        return link.to_string();
    };
    if parsed.host_str() != Some("www.bing.com") || !parsed.path().ends_with("/apiclick.aspx") {
        return link.to_string();
    }
    if let Some((_, target)) = parsed.query_pairs().find(|(key, _)| key == "url") {
        return target.into_owned();
    }
    link.to_string()
}

fn description_snippet(raw: &str) -> Option<String> {
    let text = Html::parse_fragment(raw)
        .root_element()
        .text()
        .collect::<String>();
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

async fn fan_out<T, Fut>(concurrency: usize, jobs: Vec<Fut>) -> Vec<T>
where
    Fut: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let sem = Arc::new(Semaphore::new(concurrency));
    let mut handles = Vec::with_capacity(jobs.len());
    for job in jobs {
        let sem = Arc::clone(&sem);
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await.expect("semaphore closed");
            job.await
        }));
    }
    let mut out = Vec::with_capacity(handles.len());
    for h in handles {
        match h.await {
            Ok(v) => out.push(v),
            Err(e) => error!("fan-out task failed: {e}"),
        }
    }
    out
}

/// One retry covers transient 503 storms; a sustained block shows up as seen=0.
async fn fetch_feed(client: &reqwest::Client, url: &str) -> AnyResult<Vec<Article>> {
    match fetch_feed_once(client, url).await {
        Ok(items) => Ok(items),
        Err(first) => {
            sleep(Duration::from_secs(10)).await;
            fetch_feed_once(client, url)
                .await
                .map_err(|second| second.context(format!("after retry; first: {first:#}")))
        }
    }
}

async fn fetch_feed_once(client: &reqwest::Client, url: &str) -> AnyResult<Vec<Article>> {
    let resp = client
        .get(url)
        .send()
        .await
        .context("rss get")?
        .error_for_status()?;
    if resp.content_length().is_some_and(|n| n > MAX_ARTICLE_BYTES) {
        anyhow::bail!("rss feed too large: {url}");
    }
    let bytes = resp.bytes().await.context("rss bytes")?;
    if u64::try_from(bytes.len()).is_ok_and(|len| len > MAX_ARTICLE_BYTES) {
        anyhow::bail!("rss feed too large: {url}");
    }
    let channel = Channel::read_from(&bytes[..]).context("rss parse")?;
    let mut items = Vec::new();
    for it in channel.into_items() {
        let Some(title) = it.title() else { continue };
        let title = title.trim();
        if title.is_empty() {
            continue;
        }
        let Some(link) = it.link() else { continue };
        let link = link.trim();
        if link.is_empty() {
            continue;
        }
        let published = it
            .pub_date()
            .and_then(|d| DateTime::parse_from_rfc2822(d).ok())
            .map(|dt| dt.with_timezone(&Utc));
        items.push(Article {
            title: title.to_string(),
            url: article_url(link),
            source: it.source().and_then(|s| s.title().map(str::to_string)),
            published,
            snippet: it.description().and_then(description_snippet),
        });
    }
    Ok(items)
}

#[instrument(skip(client))]
pub(crate) async fn fetch_items(client: &reqwest::Client) -> AnyResult<Vec<Article>> {
    let jobs = rules()
        .news
        .queries
        .iter()
        .map(|query| {
            let url = news_url(query);
            let client = (*client).clone();
            async move { fetch_feed(&client, &url).await }
        })
        .collect();
    let mut items: Vec<Article> = Vec::new();
    for res in fan_out(RSS_CONCURRENCY, jobs).await {
        match res {
            Ok(found) => items.extend(found),
            Err(e) => warn!("rss query failed: {e}"),
        }
    }
    let fetched = items.len();
    let mut seen = HashSet::new();
    items.retain(|item| seen.insert(item.url.clone()));
    info!(
        "rss: {fetched} hits from {} queries, {} distinct article URLs",
        rules().news.queries.len(),
        items.len()
    );
    Ok(items)
}

fn enforcement_score(item: &Article) -> u32 {
    let config = &rules().news;
    let hay = item.haystack();
    let any = |words: &[String]| words.iter().any(|w| hay.contains(w));
    let mut score = 8 * u32::from(any(&config.authority_signals));
    score = score
        .saturating_add(3 * u32::from(any(&config.licence_words) && any(&config.licence_actions)));
    let action_hits = u32::try_from(
        config
            .action_signals
            .iter()
            .filter(|s| hay.contains(*s))
            .count(),
    )
    .unwrap_or(u32::MAX);
    score = score.saturating_add(action_hits.saturating_mul(3));
    score = score.saturating_add(u32::from(any(&config.venue_signals)));
    score
}

fn select_for_enrichment(
    mut items: Vec<Article>,
    seen: &HashSet<String>,
    max_items: usize,
) -> Vec<Article> {
    items.retain(|item| !seen.contains(&item.url));
    items.sort_by_cached_key(|item| {
        (
            Reverse(enforcement_score(item)),
            Reverse(item.published.unwrap_or(DateTime::<Utc>::MIN_UTC)),
            item.url.clone(),
        )
    });
    items.truncate(max_items);
    items
}

fn extract_snippet(document: &str) -> Option<String> {
    // The RSS headline travels separately. Spend the text budget on evidence.
    static BODY: OnceLock<Selector> = OnceLock::new();
    let selector = BODY.get_or_init(|| {
        Selector::parse(
            "p, article li, article tr, [itemprop=articleBody] li, [itemprop=articleBody] tr",
        )
        .expect("static news body selector")
    });
    let html = Html::parse_document(document);
    let mut body = String::new();
    for element in html.select(selector) {
        let line = element
            .text()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if line.is_empty() || (element.value().name() == "p" && line.len() < 20) {
            continue;
        }
        if !body.is_empty() {
            body.push(' ');
        }
        body.push_str(&line);
        if body.len() >= 12_000 {
            break;
        }
    }
    if body.to_lowercase().starts_with("google news") {
        return None;
    }
    (body.chars().count() >= 40).then(|| body.chars().take(12_000).collect())
}

struct FetchedArticle {
    final_url: String,
    snippet: Option<String>,
}

async fn fetch_article(client: &reqwest::Client, url: &str) -> AnyResult<FetchedArticle> {
    let resp = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("article get: {url}"))?
        .error_for_status()?;
    let final_url = resp.url().to_string();
    if resp.content_length().is_some_and(|n| n > MAX_ARTICLE_BYTES) {
        anyhow::bail!("article too large: {url}");
    }
    let bytes = resp.bytes().await.context("article body")?;
    // Content-Length is advisory; reject an oversized body after the read too.
    if u64::try_from(bytes.len()).is_ok_and(|len| len > MAX_ARTICLE_BYTES) {
        anyhow::bail!("article too large: {url}");
    }
    let text = String::from_utf8_lossy(&bytes);
    Ok(FetchedArticle {
        final_url,
        snippet: extract_snippet(&text),
    })
}

/// RSS descriptions that only repeat the headline give the extractor nothing
/// beyond the title, which produces records with no area or concrete findings.
fn fallback_snippet(item: &Article) -> Option<String> {
    let snippet = item.snippet.as_deref()?.trim();
    let beyond_title = snippet
        .strip_prefix(item.title.trim())
        .unwrap_or(snippet)
        .trim();
    (beyond_title.chars().count() >= 40).then(|| snippet.to_string())
}

fn canonical(item: &Article, fetched: Option<FetchedArticle>) -> (String, Option<String>) {
    match fetched {
        Some(FetchedArticle { final_url, snippet }) => {
            (final_url, snippet.or_else(|| fallback_snippet(item)))
        }
        None => (item.url.clone(), fallback_snippet(item)),
    }
}

#[instrument(skip(client, items, seen), fields(max_items = max_items, available = items.len()))]
pub(crate) async fn enrich(
    client: &reqwest::Client,
    items: Vec<Article>,
    seen: &HashSet<String>,
    max_items: usize,
) -> AnyResult<Vec<Article>> {
    let available = items.len();
    let items = select_for_enrichment(items, seen, max_items);
    info!(
        "article enrichment: selected {}/{} highest-signal RSS items",
        items.len(),
        available
    );
    let jobs = items
        .into_iter()
        .map(|item| {
            let client = (*client).clone();
            let url = item.url.clone();
            async move {
                let res = fetch_article(&client, &url).await;
                (item, res)
            }
        })
        .collect();
    let results = fan_out(FETCH_CONCURRENCY, jobs).await;

    collect_articles(results, seen)
}

fn collect_articles(
    results: Vec<(Article, AnyResult<FetchedArticle>)>,
    seen: &HashSet<String>,
) -> AnyResult<Vec<Article>> {
    let mut out: Vec<Article> = Vec::with_capacity(results.len());
    let mut unreadable = 0;
    let mut urls: HashSet<String> = HashSet::new();
    for (item, res) in results {
        let fetched = match res {
            Ok(fetched) => Some(fetched),
            Err(e) => {
                warn!("article fetch failed ({}): {e}", item.url);
                None
            }
        };
        let (url, snippet) = canonical(&item, fetched);
        if urls.contains(&url) || seen.contains(&url) {
            continue;
        }
        if snippet.is_none() {
            unreadable += 1;
            warn!("skipping headline-only article ({})", item.url);
            continue;
        }
        urls.insert(url.clone());
        out.push(Article {
            url,
            snippet,
            ..item
        });
    }
    anyhow::ensure!(
        unreadable == 0 || !out.is_empty(),
        "no usable article text for {unreadable} unseen stories"
    );
    out.sort_by(|a, b| {
        b.published
            .unwrap_or(DateTime::<Utc>::MIN_UTC)
            .cmp(&a.published.unwrap_or(DateTime::<Utc>::MIN_UTC))
    });
    Ok(out)
}

#[cfg(test)]
#[path = "news_test.rs"]
mod tests;
