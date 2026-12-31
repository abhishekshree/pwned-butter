use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Context, Result as AnyResult};
use chrono::{DateTime, Utc};
use futures_util::{StreamExt, stream};
use rss::Channel;
use scraper::{Html, Selector};
use tokio::time::sleep;
use tracing::{info, instrument, warn};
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
    let (_, bytes) = download(client, url).await.context("download RSS feed")?;
    let channel = Channel::read_from(&bytes[..]).context("rss parse")?;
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
                    .and_then(|d| DateTime::parse_from_rfc2822(d).ok())
                    .map(|dt| dt.to_utc()),
                snippet: item.description().and_then(description_snippet),
            })
        })
        .collect())
}

#[instrument(skip(client))]
pub async fn fetch_items(client: &reqwest::Client) -> AnyResult<Vec<Article>> {
    let queries = include_str!("queries.txt").lines();
    let mut feeds = stream::iter(queries.clone())
        .map(|query| async move { fetch_feed(client, &news_url(query)).await })
        .buffered(4);
    let mut items = Vec::new();
    while let Some(res) = feeds.next().await {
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
        queries.count(),
        items.len()
    );
    Ok(items)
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
    if body.to_lowercase().starts_with("google news") {
        return None;
    }
    (body.chars().count() >= 40).then(|| body.chars().take(12_000).collect())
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

#[instrument(skip(client, items, seen), fields(max_items = MAX_ITEMS, available = items.len()))]
pub async fn enrich(
    client: &reqwest::Client,
    items: Vec<Article>,
    seen: &HashSet<String>,
) -> AnyResult<Vec<Article>> {
    let available = items.len();
    let items = select_for_enrichment(items, seen, MAX_ITEMS);
    info!(
        "article enrichment: selected {}/{} highest-signal RSS items",
        items.len(),
        available
    );
    let results = stream::iter(items)
        .map(|item| async move {
            let result = fetch_article(client, &item.url).await;
            (item, result)
        })
        .buffered(8)
        .collect()
        .await;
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
    out.sort_by_key(|item| Reverse(item.published.unwrap_or(DateTime::<Utc>::MIN_UTC)));
    Ok(out)
}

#[cfg(test)]
#[path = "news_test.rs"]
mod tests;
