#![allow(clippy::expect_used)]

use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use jiff::Timestamp;
use tokio::sync::Notify;
use tokio::time::timeout;

use super::{
    FetchedArticle, HttpStatus, TextSource, article_url, canonical, collect_articles_report,
    collect_ordered, description_snippet, extract_snippet, fallback_snippet, group_by_host,
    is_transient_download_error, merge_feeds, parse_feed, run_host_groups, select_for_enrichment,
    should_retry_download,
};
use crate::models::Article;

#[test]
fn html_snippets() {
    let cases = [
        (
            "article: title then paragraphs",
            "<html><head><title>FDA seals eatery</title></head><body><p>FDA officials sealed the eatery after finding serious hygiene violations and expired stock.</p></body></html>",
        ),
        ("empty page", "<html><head></head><body></body></html>"),
        (
            "google news landing page",
            "<html><head><title>Google News - FDA raid</title></head><body><p>Google News landing page for the FDA raid story with plenty of filler text here.</p></body></html>",
        ),
    ];
    let mut out = String::new();
    for (name, html) in cases {
        let _ = writeln!(out, "{name} -> {:?}", extract_snippet(html));
    }
    let _ = writeln!(
        out,
        "bing description -> {:?}",
        description_snippet("<b>FDA</b> suspended the licence over &amp; pests.")
    );
    assert_eq!(
        out,
        r#"article: title then paragraphs -> Some("FDA officials sealed the eatery after finding serious hygiene violations and expired stock.")
empty page -> None
google news landing page -> None
bing description -> Some("FDA suspended the licence over & pests.")
"#
    );
}

#[test]
fn rss_items_keep_source_fields_and_clean_descriptions() -> anyhow::Result<()> {
    let feed = br#"<?xml version="1.0"?><rss version="2.0"><channel><title>Mumbai FDA</title><link>https://example.test</link><description>Actions</description><item><title>FDA suspended a licence</title><link>https://example.test/story</link><source url="https://example.test">Mumbai FDA</source><pubDate>Wed, 18 Nov 2026 09:00:00 GMT</pubDate><description><![CDATA[<p>Suspended over pests &amp; poor storage.</p>]]></description></item></channel></rss>"#;
    let items = parse_feed(feed)?;

    assert_eq!(items.len(), 1, "RSS item was not parsed");
    let item = items.first().expect("one parsed RSS item");
    assert_eq!(item.title, "FDA suspended a licence");
    assert_eq!(item.url, "https://example.test/story");
    assert_eq!(item.source.as_deref(), Some("Mumbai FDA"));
    assert_eq!(
        item.published,
        Some("2026-11-18T09:00:00Z".parse::<Timestamp>()?)
    );
    assert_eq!(
        item.snippet.as_deref(),
        Some("Suspended over pests & poor storage.")
    );
    Ok(())
}

#[tokio::test]
async fn unordered_fetches_start_followups_before_slow_first_finishes() {
    let progressed = Notify::new();
    let jobs = (0..3).map(|index| {
        let progressed = &progressed;
        async move {
            match index {
                0 => progressed.notified().await,
                2 => progressed.notify_one(),
                _ => {}
            }
            index
        }
    });
    let results = timeout(StdDuration::from_secs(2), collect_ordered(jobs, 2))
        .await
        .expect("follow-up jobs stalled behind the pending first job");
    assert_eq!(results, vec![0, 1, 2], "results lost input order");
}

#[test]
fn prioritises_explicit_enforcement_before_generic_news() {
    let generic = Article {
        title: "Maharashtra food trends this Diwali".into(),
        url: "https://example.test/generic".into(),
        source: None,
        published: Some("2026-11-18T11:00:00Z".parse().expect("generic timestamp")),
        snippet: None,
    };
    let action = Article {
        title: "Maharashtra FDA orders restaurant to cease business after raid".into(),
        url: "https://example.test/action".into(),
        source: None,
        published: Some("2026-11-18T09:00:00Z".parse().expect("action timestamp")),
        snippet: None,
    };
    let selected = select_for_enrichment(vec![generic, action], &HashSet::new(), 1);
    assert_eq!(selected[0].url, "https://example.test/action");
}

#[test]
fn bing_apiclick_link_resolves_to_publisher_url() {
    let link = "https://www.bing.com/news/apiclick.aspx?ref=FexRss&url=https%3a%2f%2fwww.thehindu.com%2fnews%2ftest";
    assert_eq!(
        article_url(link),
        "https://www.thehindu.com/news/test",
        "publisher URL must be unwrapped before fetching"
    );
}

#[test]
fn canonical_uses_final_url_on_success_and_original_url_on_failure() {
    let item = Article {
        title: "FDA seals eatery".into(),
        url: "https://news.google.com/original".into(),
        source: None,
        published: None,
        snippet: None,
    };

    let (url, snippet) = canonical(
        &item,
        Some(FetchedArticle {
            final_url: "https://publisher.test/story".into(),
            snippet: Some("extracted snippet".into()),
        }),
    );
    assert_eq!(
        url, "https://publisher.test/story",
        "success uses final URL"
    );
    assert_eq!(
        snippet.as_deref(),
        Some("extracted snippet"),
        "success uses fetched snippet"
    );

    let (url, snippet) = canonical(&item, None);
    assert_eq!(
        url, "https://news.google.com/original",
        "failure keeps original URL"
    );
    assert_eq!(snippet, None, "headline alone is not enough evidence");
}

#[test]
fn fallback_snippet_uses_only_substantive_descriptions() {
    let cases = [
        (
            "headline echo adds no evidence",
            "FDA suspends six Mumbai licences - The 420.in",
            None,
        ),
        (
            "substantive description survives",
            "FDA suspends six Mumbai licences Inspectors found cockroaches, uncovered dustbins and raw food stored with cooked food at six outlets including Blinkit in Fort.",
            Some(
                "FDA suspends six Mumbai licences Inspectors found cockroaches, uncovered dustbins and raw food stored with cooked food at six outlets including Blinkit in Fort.",
            ),
        ),
    ];
    for (name, snippet, expected) in cases {
        let item = Article {
            title: "FDA suspends six Mumbai licences".into(),
            url: "https://news.google.com/original".into(),
            source: None,
            published: None,
            snippet: Some(snippet.into()),
        };

        assert_eq!(fallback_snippet(&item).as_deref(), expected, "{name}");
    }
}

#[test]
fn processed_stories_do_not_consume_the_fetch_budget() {
    let old = Article {
        title: "Maharashtra FDA orders restaurant to cease business after raid".into(),
        url: "https://example.test/old".into(),
        source: None,
        published: None,
        snippet: None,
    };
    let fresh = Article {
        title: "Local update".into(),
        url: "https://example.test/new".into(),
        ..old.clone()
    };
    let seen = HashSet::from([old.url.clone()]);
    let selected = select_for_enrichment(vec![old, fresh], &seen, 1);
    assert_eq!(
        selected.first().map(|item| item.url.as_str()),
        Some("https://example.test/new")
    );
}

#[test]
fn roundup_keeps_short_list_entries_and_table_rows() {
    let html = r"<nav><li>Unrelated</li></nav><article><p>Five licences suspended.</p>
        <ul><li>Bay Leaf, Juhu</li></ul><table><tr><td>Ameya Hotel</td><td>Bandra East</td></tr></table>
        </article>";
    assert_eq!(
        extract_snippet(html).as_deref(),
        Some(r"Five licences suspended. Bay Leaf, Juhu Ameya Hotel Bandra East")
    );
}

#[test]
fn title_only_page_uses_rss_evidence_after_redirect() {
    let item = Article {
        title: "Mumbai FDA action".into(),
        url: "https://example.test".into(),
        snippet: Some(
            "Inspectors found expired stock and ordered a closure on December 23.".into(),
        ),
        published: None,
        source: None,
    };
    let fetched = FetchedArticle {
        final_url: "https://example.test/final".into(),
        snippet: extract_snippet("<title>Mumbai FDA action</title>"),
    };
    let (url, text) = canonical(&item, Some(fetched));
    assert_eq!(url, "https://example.test/final");
    assert_eq!(text, item.snippet);
}

#[test]
fn failed_downloads_are_distinct_from_an_already_seen_feed() {
    let item = Article {
        title: "Mumbai update".into(),
        url: "https://example.test".into(),
        published: None,
        source: None,
        snippet: None,
    };
    let failed = || vec![(item.clone(), Err(anyhow::anyhow!("blocked")))];
    assert!(super::collect_articles(failed(), HashSet::new()).is_err());
    let seen = HashSet::from([item.url.clone()]);
    assert!(
        super::collect_articles(failed(), seen)
            .expect("already seen")
            .is_empty()
    );
}

#[test]
fn report_counts_rss_rescue_and_unreadable_downloads() -> anyhow::Result<()> {
    let article = |url: &str, snippet: Option<&str>| Article {
        title: "Mumbai FDA update".into(),
        url: url.into(),
        published: None,
        source: None,
        snippet: snippet.map(str::to_owned),
    };
    let report = collect_articles_report(
        vec![
            (
                article(
                    "https://example.test/rescued",
                    Some("Inspectors found pests in storage and ordered an immediate closure."),
                ),
                Err(anyhow::anyhow!("blocked")),
            ),
            (
                article("https://example.test/unreadable", None),
                Err(anyhow::anyhow!("timeout")),
            ),
        ],
        HashSet::new(),
        2,
    )?;
    assert_eq!(report.metrics.selected, 2);
    assert_eq!(report.metrics.status_or_transport_failures, 2);
    assert_eq!(report.metrics.rss_rescues, 1);
    assert_eq!(report.metrics.unreadable, 1);
    assert_eq!(report.articles.len(), 1);
    assert_eq!(report.outcomes[0].text_source, TextSource::Rss);
    assert_eq!(report.outcomes[1].text_source, TextSource::Unavailable);
    assert!(
        report
            .outcomes
            .iter()
            .all(|outcome| outcome.failure.is_some())
    );
    Ok(())
}

#[test]
fn host_groups_keep_mixed_publishers_independent() {
    let items = [
        "https://busy.test/1",
        "https://busy.test/2",
        "https://other.test/1",
        "https://busy.test/3",
        "https://other.test/2",
    ]
    .into_iter()
    .map(|url| feed_item(url, url))
    .collect();
    let groups = group_by_host(items);
    assert_eq!(
        groups
            .iter()
            .map(|(host, items)| (host.as_str(), items.len()))
            .collect::<Vec<_>>(),
        [("busy.test", 3), ("other.test", 2)]
    );
}

#[tokio::test]
async fn host_workers_cap_each_publisher_and_let_other_hosts_run() -> anyhow::Result<()> {
    let groups = vec![
        ("busy.test".into(), vec![1, 2, 3, 4, 5]),
        ("other.test".into(), vec![6, 7, 8]),
    ];
    let active = Arc::new(Mutex::new(HashMap::<String, usize>::new()));
    let peak = Arc::new(Mutex::new(HashMap::<String, usize>::new()));
    let fetch = {
        let active = Arc::clone(&active);
        let peak = Arc::clone(&peak);
        move |host: String, item: usize| {
            let active = Arc::clone(&active);
            let peak = Arc::clone(&peak);
            async move {
                {
                    let mut counts = active.lock().expect("active counters lock");
                    let count = counts.entry(host.clone()).or_default();
                    *count += 1;
                    let now = *count;
                    drop(counts);
                    let mut peaks = peak.lock().expect("peak counters lock");
                    peaks
                        .entry(host.clone())
                        .and_modify(|value| *value = (*value).max(now))
                        .or_insert(now);
                }
                tokio::time::sleep(StdDuration::from_millis(5)).await;
                *active
                    .lock()
                    .expect("active counters lock")
                    .get_mut(&host)
                    .expect("host has active counter") -= 1;
                item
            }
        }
    };
    let mut results = run_host_groups(groups, fetch).await;
    results.sort_unstable();
    assert_eq!(results, [1, 2, 3, 4, 5, 6, 7, 8]);
    let peaks = peak.lock().expect("peak counters lock");
    assert_eq!(peaks.get("busy.test"), Some(&2));
    assert_eq!(peaks.get("other.test"), Some(&2));
    Ok(())
}

#[test]
fn transient_status_classification_retries_only_server_errors() {
    let server = anyhow::Error::new(HttpStatus {
        status: reqwest::StatusCode::SERVICE_UNAVAILABLE,
        retry_after: None,
    });
    let blocked = anyhow::Error::new(HttpStatus {
        status: reqwest::StatusCode::TOO_MANY_REQUESTS,
        retry_after: Some(StdDuration::from_secs(1)),
    });
    assert!(is_transient_download_error(&server));
    assert!(!is_transient_download_error(&blocked));
    assert!(should_retry_download(0, &server));
    assert!(!should_retry_download(1, &server));
    assert!(!should_retry_download(0, &blocked));
}

#[test]
fn ranking_counts_distinct_signals_in_article_text() {
    for (title, snippet, score) in [
        ("Licence suspended", "Restaurants SEALED, sealed again", 7),
        ("Licence revoked", "Quick-commerce", 4),
        ("Maharashtra", "FDA update", 9),
        ("Licence cancellation", "Stock seized", 7),
    ] {
        let item = Article {
            title: title.into(),
            snippet: Some(snippet.into()),
            source: Some("Hotel News".into()),
            published: None,
            url: "https://example.test/story".into(),
        };
        assert_eq!(super::enforcement_score(&item), score, "{title}: {snippet}");
    }
}

#[test]
fn redirects_keep_first_readable_story_and_skip_known_urls() -> anyhow::Result<()> {
    let story = |title: &str, url: &str, text: Option<&str>| {
        let item = Article {
            title: title.into(),
            url: title.into(),
            published: None,
            source: None,
            snippet: None,
        };
        let fetched = FetchedArticle {
            final_url: url.into(),
            snippet: text.map(str::to_owned),
        };
        (item, Ok(fetched))
    };
    let results = vec![
        story("old", "known", Some("old")),
        story("blocked", "same", None),
        story("first", "same", Some("body")),
        story("second", "same", Some("other")),
    ];
    let articles = super::collect_articles(results, HashSet::from(["known".into()]))?;
    assert_eq!(
        articles
            .iter()
            .map(|a| a.title.as_str())
            .collect::<Vec<_>>(),
        ["first"]
    );
    Ok(())
}

fn feed_item(title: &str, url: &str) -> Article {
    Article {
        title: title.into(),
        url: url.into(),
        source: None,
        published: None,
        snippet: None,
    }
}

#[test]
fn merge_feeds_keeps_the_first_copy_of_a_repeated_url() -> anyhow::Result<()> {
    let items = merge_feeds([
        Ok(vec![
            feed_item("first", "https://example.test/story"),
            feed_item("other", "https://example.test/other"),
        ]),
        Ok(vec![feed_item("repeat", "https://example.test/story")]),
    ])?;

    assert_eq!(
        items
            .iter()
            .map(|item| item.title.as_str())
            .collect::<Vec<_>>(),
        ["first", "other"]
    );
    Ok(())
}

#[test]
fn merge_feeds_keeps_successful_queries_when_another_fails() -> anyhow::Result<()> {
    let items = merge_feeds([
        Err(anyhow::anyhow!("timeout")),
        Ok(vec![feed_item("kept", "https://example.test/kept")]),
    ])?;

    assert_eq!(
        items.first().map(|item| item.url.as_str()),
        Some("https://example.test/kept")
    );
    Ok(())
}

#[test]
fn merge_feeds_fails_when_every_query_is_empty_or_failed() {
    assert!(merge_feeds([Err(anyhow::anyhow!("timeout")), Ok(Vec::new())]).is_err());
}

#[tokio::test]
async fn expired_budget_never_starts_queued_downloads() {
    let started = std::cell::Cell::new(false);
    let result = super::within_budget(tokio::time::Instant::now(), async {
        started.set(true);
        Ok(())
    })
    .await;
    assert!(result.is_err());
    assert!(!started.get());
}
