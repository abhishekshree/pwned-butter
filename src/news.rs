use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::hash::BuildHasher;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use anyhow::{Context, Result as AnyResult};
use futures_util::{StreamExt, stream};
use rss::Channel;
use scraper::{Html, Selector};
use tokio::sync::{Mutex, Semaphore};

use tokio::time::sleep;
use tracing::{instrument, warn};
use urlencoding::encode;

use crate::models::Article;

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub const MAX_ITEMS: usize = 100;
const GLOBAL_DOWNLOADS: usize = 8;
const HOST_DOWNLOADS: usize = 2;
const ENRICHMENT_BUDGET: Duration = Duration::from_mins(5);
/// One huge publisher page can OOM the run before the snippet is truncated.
const MAX_ARTICLE_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TextSource {
    Publisher,
    Rss,
    Unavailable,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleOutcome {
    pub url: String,
    pub canonical_url: String,
    pub text_source: TextSource,
    pub failure: Option<String>,
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrichmentMetrics {
    pub selected: usize,
    pub successful_downloads: usize,
    pub status_or_transport_failures: usize,
    pub rss_rescues: usize,
    pub unreadable: usize,
}

#[derive(Debug, serde::Serialize)]
pub struct EnrichmentReport {
    #[serde(skip)]
    pub articles: Vec<Article>,
    #[serde(flatten)]
    pub metrics: EnrichmentMetrics,
    pub outcomes: Vec<ArticleOutcome>,
}

fn news_url(query: &str) -> String {
    format!(
        "https://www.bing.com/news/search?q={}&format=rss",
        encode(query)
    )
}

// Bing wraps publisher links in apiclick.aspx; the real URL is its `url` param.
fn article_url(link: &str) -> String {
    reqwest::Url::parse(link)
        .ok()
        .filter(|url| {
            url.host_str() == Some("www.bing.com") && url.path().ends_with("/apiclick.aspx")
        })
        .and_then(|url| {
            url.query_pairs()
                .find(|(key, _)| key == "url")
                .map(|(_, value)| value.into_owned())
        })
        .unwrap_or_else(|| link.to_owned())
}

fn description_snippet(raw: &str) -> Option<String> {
    let text = Html::parse_fragment(raw)
        .root_element()
        .text()
        .collect::<String>();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

// Retry once after any feed fetch failure.
async fn fetch_feed(client: &reqwest::Client, url: &str) -> AnyResult<Vec<Article>> {
    let first = match fetch_feed_once(client, url).await {
        Ok(items) => return Ok(items),
        Err(error) => error,
    };
    sleep(Duration::from_secs(10)).await;
    fetch_feed_once(client, url)
        .await
        .with_context(|| format!("RSS retry failed after {first:#}"))
}

async fn fetch_feed_once(client: &reqwest::Client, url: &str) -> AnyResult<Vec<Article>> {
    let (_, bytes) = download(client, url).await.context("download RSS feed")?;
    tokio::task::spawn_blocking(move || parse_feed(&bytes))
        .await
        .context("parse RSS feed")?
}

fn parse_feed(bytes: &[u8]) -> AnyResult<Vec<Article>> {
    let channel = Channel::read_from(bytes).context("rss parse")?;
    Ok(channel
        .items()
        .iter()
        .filter_map(|item| {
            let title = item.title()?.trim();
            let link = item.link()?.trim();
            if title.is_empty() || link.is_empty() {
                return None;
            }
            Some(Article {
                title: title.to_owned(),
                url: article_url(link),
                source: item.source().and_then(|s| s.title()).map(str::to_owned),
                published: item
                    .pub_date()
                    .and_then(|d| jiff::fmt::rfc2822::parse(d).ok())
                    .map(|dt| dt.timestamp()),
                snippet: item.description().and_then(description_snippet),
            })
        })
        .collect())
}

#[instrument(skip(client))]
pub async fn fetch_items(client: &reqwest::Client) -> AnyResult<Vec<Article>> {
    discover(include_str!("queries.txt").lines(), |query| async move {
        fetch_feed(client, &news_url(query)).await
    })
    .await
}

async fn discover<'a, F: Future<Output = AnyResult<Vec<Article>>>>(
    queries: impl Iterator<Item = &'a str>,
    search: impl Fn(&'a str) -> F,
) -> AnyResult<Vec<Article>> {
    merge_feeds(collect_ordered(queries.map(search), 4).await)
}

fn merge_feeds(
    feeds: impl IntoIterator<Item = AnyResult<Vec<Article>>>,
) -> AnyResult<Vec<Article>> {
    let mut items = Vec::new();
    for res in feeds {
        match res {
            Ok(found) => items.extend(found),
            Err(e) => warn!("rss query failed: {e}"),
        }
    }
    let mut seen = HashSet::new();
    items.retain(|item| seen.insert(item.url.clone()));
    anyhow::ensure!(
        !items.is_empty(),
        "no articles seen; news fetch returned nothing"
    );
    Ok(items)
}

async fn collect_ordered<T, F>(jobs: impl IntoIterator<Item = F>, concurrency: usize) -> Vec<T>
where
    F: Future<Output = T>,
{
    // Refill concurrency as soon as any job completes, then restore source order.
    let mut results = stream::iter(jobs)
        .enumerate()
        .map(|(index, job)| async move { (index, job.await) })
        .buffer_unordered(concurrency)
        .collect::<Vec<_>>()
        .await;
    results.sort_unstable_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

fn enforcement_score(item: &Article) -> usize {
    let text = format!(
        "{} {} {}",
        item.title,
        item.snippet.as_deref().unwrap_or_default(),
        item.source.as_deref().unwrap_or_default()
    )
    .to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
    let licence = has(&["licence", "license"]) && has(&["suspend", "cancel", "revok"]);
    let actions = [
        "ordered to shut",
        "ordered to stop",
        "cease business",
        "stop operations",
        "sealed",
        "seized",
        "reopen",
    ]
    .iter()
    .filter(|word| text.contains(**word))
    .count();
    let authority = has(&[
        "maharashtra fda",
        "food and drug administration",
        "tukaram mundhe",
    ]);
    let venue = has(&[
        "restaurant",
        "hotel",
        "cafe",
        "caterer",
        "dark store",
        "quick-commerce",
    ]);
    8 * usize::from(authority) + 3 * (usize::from(licence) + actions) + usize::from(venue)
}

fn select_for_enrichment(
    mut items: Vec<Article>,
    seen: &HashSet<String, impl BuildHasher>,
    max_items: usize,
) -> Vec<Article> {
    items.retain(|item| !seen.contains(&item.url));
    items.sort_by_cached_key(|item| {
        (
            Reverse(enforcement_score(item)),
            Reverse(item.published),
            item.url.clone(),
        )
    });
    items.truncate(max_items);
    items
}

fn extract_snippet(document: &str) -> Option<String> {
    // The RSS headline travels separately. Spend the text budget on evidence.
    static BODY: LazyLock<Selector> = LazyLock::new(|| {
        #[expect(
            clippy::expect_used,
            reason = "static selector literal is always valid"
        )]
        let selector = Selector::parse(
            "p, article li, article tr, [itemprop=articleBody] li, [itemprop=articleBody] tr",
        )
        .expect("static news body selector");
        selector
    });
    let html = Html::parse_document(document);
    let mut body = String::new();
    for element in html.select(&BODY) {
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
    if crate::prefix(&body, 11).eq_ignore_ascii_case("google news") {
        return None;
    }
    body.chars().nth(39)?;
    body.truncate(crate::prefix(&body, 12_000).len());
    Some(body)
}

struct FetchedArticle {
    final_url: String,
    snippet: Option<String>,
}

#[derive(Debug)]
struct HttpStatus {
    status: reqwest::StatusCode,
    retry_after: Option<Duration>,
}

impl std::fmt::Display for HttpStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "HTTP status {}", self.status)
    }
}

impl std::error::Error for HttpStatus {}

fn is_transient_download_error(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<HttpStatus>()
        .is_some_and(|status| status.status.is_server_error())
        || error.chain().any(|cause| {
            cause.downcast_ref::<reqwest::Error>().is_some_and(|error| {
                error.is_timeout()
                    || error
                        .status()
                        .is_some_and(|status| status.is_server_error())
            })
        })
}

fn should_retry_download(attempt: usize, error: &anyhow::Error) -> bool {
    attempt == 0 && is_transient_download_error(error)
}

async fn download(client: &reqwest::Client, url: &str) -> AnyResult<(String, Vec<u8>)> {
    let mut response = client.get(url).send().await.context("news request")?;
    if !response.status().is_success() {
        let status = response.status();
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .map(Duration::from_secs);
        anyhow::bail!(HttpStatus {
            status,
            retry_after
        });
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_ARTICLE_BYTES)
    {
        anyhow::bail!("response too large: {url}");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.context("read news body")? {
        anyhow::ensure!(
            u64::try_from(bytes.len() + chunk.len())? <= MAX_ARTICLE_BYTES,
            "response too large: {url}"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok((response.url().to_string(), bytes))
}

type Cooldowns = Mutex<HashMap<String, Instant>>;

async fn fetch_article(
    client: &reqwest::Client,
    host: &str,
    url: &str,
    global: &Semaphore,
    cooldowns: &Cooldowns,
) -> AnyResult<FetchedArticle> {
    let mut attempt = 0;
    let (final_url, bytes) = loop {
        let permit = global
            .acquire()
            .await
            .context("global download limiter closed")?;
        // Preserve the RSS fallback instead of holding up the run on a busy host.
        if cooldowns
            .lock()
            .await
            .get(host)
            .is_some_and(|until| *until > Instant::now())
        {
            anyhow::bail!("publisher rate limit cooldown");
        }
        let result = download(client, url).await;
        if let Err(error) = &result
            && let Some(status) = error.downcast_ref::<HttpStatus>()
            && status.status == reqwest::StatusCode::TOO_MANY_REQUESTS
        {
            let delay = status
                .retry_after
                .unwrap_or(Duration::from_secs(30))
                .min(Duration::from_hours(24));
            let until = Instant::now() + delay;
            cooldowns
                .lock()
                .await
                .entry(host.to_owned())
                .and_modify(|old| *old = (*old).max(until))
                .or_insert(until);
        }
        drop(permit);
        match result {
            Ok(value) => break value,
            Err(error) if should_retry_download(attempt, &error) => {
                attempt += 1;
                sleep(Duration::from_millis(250)).await;
            }
            Err(error) => return Err(error).context("download article"),
        }
    };
    let snippet = tokio::task::spawn_blocking(move || {
        let text = String::from_utf8_lossy(&bytes);
        extract_snippet(&text)
    })
    .await
    .context("parse article HTML")?;
    Ok(FetchedArticle { final_url, snippet })
}

async fn run_host_groups<T, R, F, Fut>(groups: Vec<(String, Vec<T>)>, fetch: F) -> Vec<R>
where
    F: Fn(String, T) -> Fut,
    Fut: Future<Output = R>,
{
    let workers = groups.into_iter().map(|(host, items)| {
        let jobs = items.into_iter().map(move |item| (host.clone(), item));
        collect_ordered(jobs.map(|(host, item)| fetch(host, item)), HOST_DOWNLOADS)
    });
    futures_util::future::join_all(workers)
        .await
        .into_iter()
        .flatten()
        .collect()
}

// Require evidence beyond a repeated headline.
fn fallback_snippet(item: &Article) -> Option<String> {
    let snippet = item.snippet.as_deref()?.trim();
    let beyond_title = snippet
        .strip_prefix(item.title.trim())
        .unwrap_or(snippet)
        .trim();
    beyond_title.chars().nth(39)?;
    Some(snippet.to_owned())
}

fn canonical(item: &Article, fetched: Option<FetchedArticle>) -> (String, Option<String>) {
    match fetched {
        Some(FetchedArticle { final_url, snippet }) => {
            (final_url, snippet.or_else(|| fallback_snippet(item)))
        }
        None => (item.url.clone(), fallback_snippet(item)),
    }
}

#[instrument(skip(client, items, seen), fields(max_items = MAX_ITEMS, available = items.len()))]
pub async fn enrich(
    client: &reqwest::Client,
    items: Vec<Article>,
    seen: HashSet<String, impl BuildHasher>,
) -> AnyResult<EnrichmentReport> {
    let items = select_for_enrichment(items, &seen, MAX_ITEMS);
    let selected = items.len();
    let order: HashMap<_, _> = items
        .iter()
        .enumerate()
        .map(|(index, item)| (item.url.clone(), index))
        .collect();
    let groups = group_by_host(items);
    let global = &Semaphore::new(GLOBAL_DOWNLOADS);
    let cooldowns = &Mutex::new(HashMap::new());
    let deadline = tokio::time::Instant::now() + ENRICHMENT_BUDGET;
    let mut results = run_host_groups(groups, |host, item| async move {
        let result = within_budget(
            deadline,
            fetch_article(client, &host, &item.url, global, cooldowns),
        )
        .await;
        (item, result)
    })
    .await;
    results.sort_by_key(|(item, _)| order.get(&item.url).copied().unwrap_or(usize::MAX));
    collect_articles_report(results, seen, selected)
}

async fn within_budget<T>(
    deadline: tokio::time::Instant,
    fetch: impl Future<Output = AnyResult<T>>,
) -> AnyResult<T> {
    // An expired timeout can still poll its future once. Avoid dispatching queued requests.
    anyhow::ensure!(
        tokio::time::Instant::now() < deadline,
        "article budget exhausted"
    );
    tokio::time::timeout_at(deadline, fetch)
        .await
        .context("article budget exhausted")?
}

fn group_by_host(items: Vec<Article>) -> Vec<(String, Vec<Article>)> {
    let mut groups: Vec<(String, Vec<Article>)> = Vec::new();
    for item in items {
        let host = reqwest::Url::parse(&item.url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_else(|| item.url.clone());
        if let Some((_, group)) = groups.iter_mut().find(|(name, _)| *name == host) {
            group.push(item);
        } else {
            groups.push((host, vec![item]));
        }
    }
    groups
}

#[cfg(test)]
fn collect_articles(
    results: impl IntoIterator<Item = (Article, AnyResult<FetchedArticle>)>,
    seen: HashSet<String, impl BuildHasher>,
) -> AnyResult<Vec<Article>> {
    Ok(collect_articles_report(results, seen, 0)?.articles)
}

fn collect_articles_report(
    results: impl IntoIterator<Item = (Article, AnyResult<FetchedArticle>)>,
    mut seen: HashSet<String, impl BuildHasher>,
    selected: usize,
) -> AnyResult<EnrichmentReport> {
    let mut out = Vec::new();
    let mut metrics = EnrichmentMetrics {
        selected,
        ..EnrichmentMetrics::default()
    };
    let mut outcomes = Vec::new();
    for (item, res) in results {
        let (url, snippet, failure, publisher_text) = match res {
            Ok(fetched) => {
                metrics.successful_downloads += 1;
                let publisher_text = fetched.snippet.is_some();
                let (url, snippet) = canonical(&item, Some(fetched));
                (url, snippet, None, publisher_text)
            }
            Err(error) => {
                metrics.status_or_transport_failures += 1;
                let fallback = canonical(&item, None);
                warn!(url = %item.url, error = %format_args!("{error:#}"), rss_fallback = fallback.1.is_some(), "article fetch failed");
                (fallback.0, fallback.1, Some(format!("{error:#}")), false)
            }
        };
        let source = if snippet.is_some() {
            if publisher_text {
                TextSource::Publisher
            } else {
                metrics.rss_rescues += 1;
                TextSource::Rss
            }
        } else {
            TextSource::Unavailable
        };
        outcomes.push(ArticleOutcome {
            url: item.url.clone(),
            canonical_url: url.clone(),
            text_source: source,
            failure,
        });
        if seen.contains(&url) {
            continue;
        }
        if snippet.is_none() {
            metrics.unreadable += 1;
            warn!("skipping headline-only article ({})", item.url);
            continue;
        }
        seen.insert(url.clone());
        out.push(Article {
            url,
            snippet,
            ..item
        });
    }
    anyhow::ensure!(
        metrics.unreadable == 0 || !out.is_empty(),
        "no usable article text for {} unseen stories",
        metrics.unreadable
    );
    out.sort_by_key(|item| Reverse(item.published));
    Ok(EnrichmentReport {
        articles: out,
        metrics,
        outcomes,
    })
}

#[cfg(test)]
#[path = "news_test.rs"]
mod tests;
