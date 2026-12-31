# pwned-butter

Track Maharashtra FDA food safety actions and reopenings from news reports. Each record links to its source. Coverage is incomplete, and a past suspension says little about whether a venue is open today.

[GitHub Actions](.github/workflows/scrape.yml) runs the [Rust scraper](src/main.rs) daily at 06:17 UTC. It ranks up to 100 Bing News stories, checks redirects, and asks Groq to identify and extract dated actions. Rust validates the results and skips duplicates before writing to Postgres.

## Run locally

Copy `.env.example` to `.env`. Set `DATABASE_URL` for Postgres and `GROQ_API_KEY` for scraping.

```sh
cargo run --bin migrate
cargo run --release
```

The [dashboard](web/README.md) reads from Neon. To change the default Qwen and GPT-OSS order, set `GROQ_MODEL` and comma-separated `GROQ_FALLBACKS`. Check [Groq limits](https://console.groq.com/docs/rate-limits) first.

## Check a run

Check `fetch_runs.status` and `details` even when inserts are zero. Completed URLs stay cached for 21 days. Failed batches remain eligible for retry. Set `ARTIFACT_DIR` to save inputs, Groq exchanges and the run summary. Set the Actions secret `HEALTHCHECKS_PING_URL` for failure alerts.

Run `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --doc --locked` and `cargo nextest run --profile ci --all-features --all-targets --locked`.

[Data review](docs/data-review.md) · [Manual backfill](docs/manual-backfill.md) · [Offline evaluation](docs/evaluation.md) · [MIT](LICENSE)
