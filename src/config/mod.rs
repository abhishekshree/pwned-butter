mod secret;
mod settings;

pub use secret::SecretString;
pub(crate) use settings::{GPT_OSS, QWEN};
pub use settings::{Llm, database_url};
