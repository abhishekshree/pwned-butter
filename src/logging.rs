use std::fs::{self, File};
use std::path::PathBuf;

use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::{self, format::FmtSpan};
use tracing_subscriber::layer::{Layer, SubscriberExt};

pub fn init() {
    dotenvy::dotenv().ok();
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let stderr = fmt::layer()
        .with_writer(std::io::stderr)
        .with_span_events(FmtSpan::CLOSE)
        .with_target(false)
        .with_filter(filter);
    let artifacts = std::env::var_os("ARTIFACT_DIR").and_then(|dir| {
        let dir = PathBuf::from(dir);
        let file = fs::create_dir_all(&dir)
            .and_then(|()| File::create(dir.join("llm.jsonl")))
            .inspect_err(|error| eprintln!("cannot log artifacts in {}: {error}", dir.display()))
            .ok()?;
        Some(
            fmt::layer()
                .json()
                .with_writer(file)
                .with_filter(EnvFilter::new("artifact=debug")),
        )
    });
    let subscriber = tracing_subscriber::registry().with(stderr).with(artifacts);
    let _ = tracing::subscriber::set_global_default(subscriber);
}
