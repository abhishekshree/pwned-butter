# pwned-butter

Track Maharashtra FDA food safety actions and reopenings from news reports. Each record links to its source. Coverage is incomplete, and a past suspension says little about whether a venue is open today.

[GitHub Actions](.github/workflows/scrape.yml) schedules the [Rust scraper](src/main.rs) for 9:15 pm IST daily (15:45 UTC). It ranks up to 100 Bing News stories, checks redirects, and asks Groq to identify and extract dated actions. Rust validates the results and skips duplicates before writing to Postgres.

## Run locally

Copy `.env.example` to `.env`. Set `DATABASE_URL` for Postgres and `GROQ_API_KEY` for scraping.

```sh
cargo run --bin migrate
cargo run --release
```

The [dashboard](web/README.md) reads from Neon. GPT-OSS is the default. Set `GROQ_MODEL` and optional comma-separated `GROQ_FALLBACKS` to override it. Qwen inferred unsupported dates in [local checks](docs/evaluation.md), so fallback is opt-in. Check [Groq limits](https://console.groq.com/docs/rate-limits) first.

## Offline inference check

Run the database-free scripted check and score its predictions:

```sh
cargo run --locked --offline --example local_check
cargo run --locked --offline --example evaluate -- target/local-check/predictions.json
```

For a confirmed free Groq account, set `GROQ_API_KEY` and run `cargo run --locked --example local_check -- live-model --case <case-id>` or `--all`. The separate `live-web --limit 5` mode checks Bing and article retrieval without model or database configuration. Predictions and sanitized run metrics are written under ignored `target/local-check/`.

## Check a run

Check `fetch_runs.status` and `details` even when inserts are zero. Completed URLs stay cached for 21 days. Failed batches remain eligible for retry. Set the Actions secret `HEALTHCHECKS_PING_URL` for failure alerts.

Run `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --doc --locked` and `cargo nextest run --profile ci --all-features --all-targets --locked`.

[Data review](docs/data-review.md) · [Manual backfill](docs/manual-backfill.md) · [Offline evaluation](docs/evaluation.md) · [Local LLM plan](docs/plans/llm.md) · [MIT](LICENSE)
