use anyhow::{Context, Result as AnyResult};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::util::SubscriberInitExt;

/// Stderr logs for the scraper and migrator. `RUST_LOG` overrides the default.
pub fn init() -> AnyResult<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .with_target(false)
        .finish()
        .try_init()
        .context("initialize logging")
}
