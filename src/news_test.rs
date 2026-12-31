#![allow(clippy::expect_used)]

use std::collections::HashSet;
use std::fmt::Write;

use chrono::{Duration, Utc};

use super::{
    FetchedArticle, article_url, canonical, description_snippet, extract_snippet, fallback_snippet,
    select_for_enrichment,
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
fn prioritises_explicit_enforcement_before_generic_news() {
    let now = Utc::now();
    let generic = Article {
        title: "Maharashtra food trends this Diwali".into(),
        url: "https://example.test/generic".into(),
        source: None,
        published: Some(now),
        snippet: None,
    };
    let action = Article {
        title: "Maharashtra FDA orders restaurant to cease business after raid".into(),
        url: "https://example.test/action".into(),
        source: None,
        published: Some(now - Duration::hours(2)),
        snippet: None,
    };
    let selected = select_for_enrichment(vec![generic, action], &HashSet::default(), 1);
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
    let seen = std::iter::once(old.url.clone()).collect();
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
    assert!(super::collect_articles(failed(), &HashSet::default()).is_err());
    let seen = std::iter::once(item.url.clone()).collect();
    assert!(
        super::collect_articles(failed(), &seen)
            .expect("already seen")
            .is_empty()
    );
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
