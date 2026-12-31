# pwned-butter

![CI: fmt, clippy, nextest](https://img.shields.io/github/actions/workflow/status/abhishekshree/pwned-butter/ci.yml?label=CI&logo=github)
![Daily scrape](https://img.shields.io/github/actions/workflow/status/abhishekshree/pwned-butter/scrape.yml?label=daily%20scrape)
![License: MIT](https://img.shields.io/github/license/abhishekshree/pwned-butter)
![Language: Rust](https://img.shields.io/github/languages/top/abhishekshree/pwned-butter)

Is the Mumbai butter real? A live tracker of Maharashtra FDA food-safety enforcement: licence suspensions, stop-business orders, seals, seizures and re-openings at restaurants, hotels, dhabas and dark stores.

The FDA publishes no machine-readable list, so a scheduled job builds the records daily from Bing News RSS. Groq's Qwen model pulls structured entries out of the articles and stores each one in Postgres with a link to its source.

## How it works

GitHub Actions schedules the scraper at 06:17 UTC. Bing News RSS has no fixed lookback here. The scraper filters recent URLs before ranking up to 100 stories, checks redirects, then sends headlines and short excerpts to Groq. Extraction gets up to four articles per batch. It requires an action date. An undated story can be missed.

A report is evidence for an event. Multiple reports can describe one suspension. A reopening is a separate event. The current matcher compares outlet name and city, then checks the same action within ten days or different non-reopening labels on the same day. It can still confuse branches or miss aliases.

The scraper remembers URLs from completed batches for 21 days, even when they yield no action. Changes at the same URL can be missed during that time. Check `fetch_runs.status`, `actions_upserted` (inserted rows), and `details` (skipped duplicates, rejected candidates and model failures). Zero inserts alone does not imply failure.

See the [data review](docs/data-review.md) for evidence and limitations.

The Next.js dashboard reads straight from Neon over HTTP. Every filter combination is a shareable URL, e.g. `/?brand=Domino's&city=Mumbai&status=suspended`.

## Run locally

```bash
cp .env.example .env                # fill GROQ_API_KEY and DATABASE_URL
cargo run --bin migrate             # apply schema
cargo run --release --bin local_scrape

cd web && pnpm install && pnpm dev
```

A local Postgres instance is enough to run the full pipeline:

```bash
docker run -d --name fda-pg -e POSTGRES_PASSWORD=postgres -e POSTGRES_DB=fda -p 5432:5432 postgres:17
export DATABASE_URL=postgres://postgres:postgres@localhost:5432/fda
cargo run --bin migrate
cargo run --bin local_scrape
```

Use a Groq free plan key for `GROQ_API_KEY`. The default order is Qwen then GPT-OSS, configurable via `GROQ_MODEL` and `GROQ_FALLBACKS`. Check [free plan limits](https://console.groq.com/docs/rate-limits) before changing models. The scraper cannot enforce account billing settings.

Triage takes up to 40 headlines with 240-character excerpts. Extraction reads up to four stories and keeps the beginning and end of long snippets. Both stages use strict JSON schemas. Custom models must support strict structured outputs.

The scraper estimates token use, checks Groq's remaining budget and prefers a ready model over waiting. It retries transient failures once per model and splits oversized batches. A failed batch leaves its URLs eligible and fails the job after saving valid results. Incomplete records get one more chance within 21 days if the story appears again.

The Actions summary shows stage times, token counts, retries, rejected records and failed batches. Set the HEALTHCHECKS_PING_URL secret and configure a daily check with notifications to catch failed or missing runs. See [offline evaluation](docs/evaluation.md) for quality checks.

Tests (what CI runs) via [cargo-nextest](https://nexte.st):

```bash
cargo nextest run
```

## Caveats

- Suspension is not cancellation. Outlets often reopen after re-inspection, tracked as a separate `reopened` record.
- Some publishers block automated fetchers, so article text is not always available; enrichment then falls back to headline and RSS data.
- This is a news-based compilation, not an official FDA register. Every record links to its source article.

## License

MIT
