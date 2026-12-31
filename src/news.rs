use std::cmp::Reverse;
use std::collections::HashSet;
use std::future::Future;
use std::hash::BuildHasher;
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Context, Result as AnyResult};
use futures_util::{StreamExt, stream};
use rss::Channel;
use scraper::{Html, Selector};
use tokio::time::sleep;
use tracing::{instrument, warn};
use urlencoding::encode;

use crate::models::Article;

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub const MAX_ITEMS: usize = 100;
/// One huge publisher page can OOM the run before the snippet is truncated.
const MAX_ARTICLE_BYTES: u64 = 5 * 1024 * 1024;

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
    let queries = include_str!("queries.txt").lines();
    let feeds = queries.map(|query| async move { fetch_feed(client, &news_url(query)).await });
    merge_feeds(collect_ordered(feeds, 4).await)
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

async fn download(client: &reqwest::Client, url: &str) -> AnyResult<(String, Vec<u8>)> {
    let mut response = client
        .get(url)
        .send()
        .await
        .context("news request")?
        .error_for_status()?;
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

async fn fetch_article(client: &reqwest::Client, url: &str) -> AnyResult<FetchedArticle> {
    let (final_url, bytes) = download(client, url).await.context("download article")?;
    let snippet = tokio::task::spawn_blocking(move || {
        let text = String::from_utf8_lossy(&bytes);
        extract_snippet(&text)
    })
    .await
    .context("parse article HTML")?;
    Ok(FetchedArticle { final_url, snippet })
}

/// RSS descriptions that only repeat the headline give the extractor nothing
/// beyond the title, which produces records with no area or concrete findings.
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
) -> AnyResult<Vec<Article>> {
    let items = select_for_enrichment(items, &seen, MAX_ITEMS);
    let jobs = items.into_iter().map(|item| async move {
        let result = fetch_article(client, &item.url).await;
        (item, result)
    });
    let results = collect_ordered(jobs, 8).await;
    collect_articles(results, seen)
}

fn collect_articles(
    results: impl IntoIterator<Item = (Article, AnyResult<FetchedArticle>)>,
    mut seen: HashSet<String, impl BuildHasher>,
) -> AnyResult<Vec<Article>> {
    let mut out = Vec::new();
    let mut unreadable = 0;
    for (item, res) in results {
        let fetched = res
            .inspect_err(|error| warn!(url = %item.url, %error, "article fetch failed"))
            .ok();
        let (url, snippet) = canonical(&item, fetched);
        if seen.contains(&url) {
            continue;
        }
        if snippet.is_none() {
            unreadable += 1;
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
        unreadable == 0 || !out.is_empty(),
        "no usable article text for {unreadable} unseen stories"
    );
    out.sort_by_key(|item| Reverse(item.published));
    Ok(out)
}

#[cfg(test)]
#[path = "news_test.rs"]
mod tests;
