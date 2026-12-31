use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result as AnyResult};
use serde::Serialize;

pub async fn write_snapshot<T: Serialize>(path: &Path, value: &T) -> AnyResult<()> {
    let bytes = serde_json::to_vec_pretty(value)
        .with_context(|| format!("encode artifact {}", path.display()))?;
    tokio::fs::write(path, bytes)
        .await
        .with_context(|| format!("write artifact {}", path.display()))
}

pub fn write_json<T: Serialize>(dir: &Path, name: &str, value: &T) -> AnyResult<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(name);
    let file =
        File::create(&path).with_context(|| format!("create artifact {}", path.display()))?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, value)
        .with_context(|| format!("write artifact {}", path.display()))?;
    writer
        .flush()
        .with_context(|| format!("flush artifact {}", path.display()))
}
