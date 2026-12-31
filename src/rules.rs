use std::sync::LazyLock;

use serde::Deserialize;

const TEXT: &str = include_str!("rules.toml");

#[derive(Debug, Deserialize)]
pub struct Rules {
    pub quality: Quality,
    pub news: News,
}

#[derive(Debug, Deserialize)]
pub struct Quality {
    pub product_words: Keywords,
    pub no_action_yet: Keywords,
    pub regulator_words: Keywords,
    pub max_establishment_words: usize,
    pub min_details_chars: usize,
}

#[derive(Debug, Deserialize)]
pub struct News {
    pub queries: Vec<String>,
    pub authority_signals: Keywords,
    pub action_signals: Keywords,
    pub venue_signals: Keywords,
    pub licence_words: Keywords,
    pub licence_actions: Keywords,
}

#[expect(clippy::expect_used, reason = "bundled rules.toml is valid")]
pub static RULES: LazyLock<Rules> =
    LazyLock::new(|| toml::from_str(TEXT).expect("bundled rules.toml is valid"));

#[derive(Debug, Deserialize)]
pub struct Keywords(Vec<String>);

impl Keywords {
    pub fn is_match(&self, text: &str) -> bool {
        self.0.iter().any(|word| text.contains(word))
    }

    pub fn count(&self, text: &str) -> usize {
        self.0.iter().filter(|word| text.contains(*word)).count()
    }
}
