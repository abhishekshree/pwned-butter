pub mod artifacts;
pub mod config;
pub mod db;
pub mod llm;
pub mod matching;
pub mod models;
pub mod news;
pub mod report;
mod validation;

fn prefix(text: &str, chars: usize) -> &str {
    text.char_indices()
        .nth(chars)
        .and_then(|(end, _)| text.get(..end))
        .unwrap_or(text)
}
