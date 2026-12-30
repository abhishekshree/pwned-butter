use super::{extract, models_for, partition_batch};
use crate::config::{Config, Llm, SecretString};
use crate::domain::Article;

fn config() -> Config {
    Config {
        database_url: SecretString::new(String::new()),
        llm: Llm {
            key: SecretString::new("key".into()),
            model: "model".into(),
            fallbacks: Vec::new(),
        },
    }
}

fn article(title: &str) -> Article {
    Article {
        title: title.into(),
        url: format!("https://example.test/{title}"),
        source: None,
        published: None,
        snippet: None,
    }
}

#[test]
fn failed_and_pending_articles_remain_eligible_for_retry() {
    let batch = [article("irrelevant"), article("pending")];
    let mut kept = vec![];
    let mut done = vec![];
    partition_batch(&batch, &[1], &mut kept, &mut done);
    assert_eq!(done, ["https://example.test/irrelevant"]);
    assert_eq!(
        kept.first().map(|item| item.title.as_str()),
        Some("pending")
    );
}

fn groq() -> Llm {
    Llm {
        key: SecretString::new("key".into()),
        model: "qwen/qwen3.8-27b".into(),
        fallbacks: vec!["openai/gpt-oss-120b".into()],
    }
}

#[test]
fn groq_models_use_the_groq_namespace() {
    let mut llm = groq();
    llm.fallbacks.push(llm.model.clone());
    llm.fallbacks.push("openai/gpt-oss-120b".into());
    assert_eq!(
        models_for(&llm),
        ["groq::qwen/qwen3.8-27b", "groq::openai/gpt-oss-120b"]
    );
}

#[tokio::test]
async fn empty_items_skip_llm() {
    let extraction = extract(&config(), &[]).await.unwrap();
    assert!(extraction.candidates.is_empty());
    assert_eq!(
        extraction.metrics.triage_calls + extraction.metrics.extraction_calls,
        0
    );
}
