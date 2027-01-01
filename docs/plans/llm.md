# Local plan for free inference and web access

Implemented and tested locally on 2027-01-01. Keep deployment on hold. The transport completed the fixtures, but extraction missed most expected actions. No database, workflow or production credential changes were needed.

## Local results

The seven fixtures contain four positive articles and 14 expected actions. Both final runs selected all four positives and one irrelevant article. Each made three requests, completed all seven cases and saw no 429s. That sample cannot establish daily throughput.

- Qwen with GPT-OSS fallback produced byte-identical predictions before and after the refactor. Qwen returned valid empty action lists for every extraction batch. Recall was 0/14. It used 2,056 input and 32 output tokens in the final run.
- GPT-OSS alone left four cases unfinished in the baseline. The final run extracted two correct actions with no false positives, using 2,948 input and 860 output tokens. The incomplete baseline prevents a direct recall comparison.
- The separate live web check found 175 URLs. All five sampled pages downloaded. The Hindu and Mathrubhumi supplied publisher text. Both MSN pages and Rediff used RSS. This does not verify access to the originally failing publishers.

The router accepts a schema-valid empty array because irrelevant articles are legitimate. An automatic retry on every empty array would spend quota on true negatives. Keep prompts and defaults unchanged for this comparison. Evaluate single-source versus batched extraction on a larger fixed corpus before deployment, especially for roundups. Local artifacts are under `target/local-check/` with the prefixes `before`, `final`, `final-gpt` and `final-web`.

## Decision

Start with the two Groq models already configured, Bing News RSS and the existing HTTP article reader. Keep a single Cargo package. Move the reusable inference logic into private modules under `src/llm/`. Prove that another adapter works with offline replay before adding another vendor. Defer a workspace crate, public API stability, separate server and publishing.

The first release must let the scraper submit a typed task without knowing which model handles it, recover within a bounded time when free capacity runs low, and explain which articles remain unfinished. The operator supplies one key. The application supplies prompts, schemas and validation.

**The maximum bill is ₹0.** Use only accounts where the provider enforces a free plan with no paid overage, auto-recharge, credit card requirement or expiring trial dependency. A key alone cannot prove the billing plan. Verify the account before enabling live mode. If that cannot be established, stay offline. Never discover arbitrary keys from the environment or send an article to an unapproved vendor. No Gemini, Exa, additional accounts or key rotation are required.

## What you need locally

1. **Offline work can start now.** Rust 1.100 or newer, Cargo, rustfmt, Clippy and the locked dependencies are sufficient. This checkout has Rust 1.101 and a working dependency cache. A fresh checkout may need `cargo fetch --locked` once.
2. **Live model check after implementation.** Put only `GROQ_API_KEY` from a confirmed free account in the ignored repository-root `.env`, or export it in the shell running the check. Keep the key out of chat, command arguments, logs and fixtures. Leave `GROQ_MODEL` and `GROQ_FALLBACKS` unset for the first run. Check the [account limits](https://console.groq.com/settings/limits) and [header definitions](https://console.groq.com/docs/rate-limits). Record only the model IDs and numeric limits if they differ from defaults.
3. **Live web check.** Outbound HTTPS to Bing and public publishers. No model key or database. Test a small set of public URLs separately from inference so changing web content cannot skew the model comparison.
4. **Optional end-to-end write check.** A disposable local PostgreSQL database with a role that can run the migrations. Set `DATABASE_URL` explicitly for that shell and verify its host and database name before running either binary. The current `local_scrape` starts a run and upserts actions. It writes even if a later stage reports degraded processing. Keep production Neon out of local checks.

### Baseline commands available today

Run from the repository root.

```sh
cargo fmt --check
cargo clippy --locked --offline --all-targets -- -D warnings
cargo test --locked --offline
cargo run --locked --offline --example evaluate -- examples/evaluation/empty-predictions.json
```

The empty template should miss four triage positives and fourteen actions across seven cases. This checks the scorer wiring. It says nothing about model quality. See [offline evaluation](../evaluation.md). Cargo's `--offline` only controls Cargo network access. It cannot prevent an executable from making HTTP requests.

## Why change the current design?

[Run 53030952427](https://github.com/abhishekshree/pwned-butter/actions/runs/53030952427) discovered 204 articles and processed 100. All 19 failed downloads had RSS text. Triage selected 49 articles. Groq used 21 calls and 45,075 tokens, encountered two 429s and split one batch. No inference batch failed permanently. Zero inserts is a valid result when records are duplicates or fail validation.

Three separate problems need separate measurements.

- Search found URLs. Some publishers failed during download. The original warning lost the cause. RSS may omit details even when usable text exists.
- A rejected request and a truncated answer need smaller batches or a different eligible model. Waiting alone cannot make an oversized request fit.
- A 429 means capacity is unavailable. Repeating a request immediately can consume the remaining request budget. Two models may share an account limit.

Preserve the working-tree improvements in [news.rs](../../src/news.rs), [groq.rs](../../src/llm/groq.rs), [extract.rs](../../src/llm/extract.rs) and [llm_test.rs](../../src/llm/llm_test.rs). They expose the download error chain and RSS fallback, distinguish 413 from truncation and split multi-item batches before spending fallback quota.

## Ownership and boundaries

- [main.rs](../../src/main.rs) assembles clients and owns the run lifecycle. Only the production path opens a database. Construct the inference client once per run so both stages share quota state.
- [extract.rs](../../src/llm/extract.rs) moves `process` off `Groq`. It owns triage, extraction, prompt selection, evidence limits, batch splitting, source attachment and candidate validation. Preserve the 40-item triage and four-item extraction maxima and the existing 16,000 and 13,000 byte input guards initially.
- [schema.rs](../../src/llm/schema.rs) retains the task schemas and parsers. Each task supplies a system prompt, input, named JSON schema, output budget and a parser. The parser validates against the exact submitted chunk. Keep prompts and schemas fixed during the routing comparison.
- The inference client selects a route, reserves capacity, executes one attempt through the adapter, applies usage feedback and validates the result. Its caller sees a typed value or a reason to split, defer or fail. Keep request scheduling independent of article types, SQL and the names of the tasks.
- The provider adapter owns authentication, endpoint, supported models, wire format, reasoning options, token fields, status mapping and header parsing. It executes exactly one HTTP attempt. Disable hidden retry loops so every attempt is accounted for. Keep the actual Groq response decoder under test with scripted HTTP responses.
- [news.rs](../../src/news.rs) keeps query construction, ranking, deduplication, redirect handling, RSS fallback and source selection. Give discovery and document retrieval separate entry points. Introduce traits for web operations when the local replay and live paths need interchangeable implementations. Web failures never consume inference retries.
- [report.rs](../../src/report.rs) keeps existing totals and degraded-run semantics. Add compact per-route counters to the existing details JSON only after checking downstream readers. Keep the configured primary model field stable and report the actual model used separately.

### Application API

```rust
let config = Llm::from_env()?;
let mut client = Client::new(&config)?;
let report = client.process(&articles).await;
```

Use `process_observed` in the local runner to capture predictions before validation. The private [router](../../src/llm/client.rs) accepts request preparation, a single asynchronous send operation and a parser. [Groq](../../src/llm/groq.rs) is the only live adapter. Replay supplies HTTP responses to the same decoder with a virtual clock. Adding another vendor requires wiring its request builder and single-attempt adapter into the client. A model name alone cannot enable another vendor.

The web equivalents are a query returning ranked article metadata and a URL returning canonical URL plus usable text. Keep provenance as publisher text, RSS snippet or unavailable. The application decides whether the evidence supports an action. A search result alone cannot establish an enforcement date.

## Scheduling contract

The [local limits](../../src/llm/quota.rs) are conservative application budgets for both the account and each model. They allow 10 requests and 8,000 estimated tokens per minute, 100 requests and 200,000 tokens per 24 hours. The windows start with the client. Groq feedback updates the model window. Account limits and free eligibility cannot be inferred from the key. Qwen uses strict JSON with reasoning disabled and 256/960 completion tokens for triage/extraction. GPT-OSS uses strict JSON with low reasoning and 960/3,328 tokens. These are request budgets, not advertised provider maxima.

1. Load the current model order from [settings.rs](../../src/config/settings.rs). Default to Qwen then GPT-OSS. Trim and deduplicate routes. An explicitly empty fallback list disables fallback. Reject unsupported free routes or incompatible schema capabilities before sending. Never silently lower strict JSON requirements.
2. Keep a small reviewed profile per enabled model. Record the provider documentation link, verification date, supported schema mode, context and output limits, request and token limits, scope and reset semantics. Recheck availability before live testing. Unknown billing eligibility disables the route. Unknown capacity without a safe configured bound defers the request.
3. Estimate the complete serialized request including schema and reserve output headroom. Initially preserve the existing byte estimate rounded up at three bytes per token. Estimates can be wrong for multilingual articles. Treat provider feedback as authoritative and record estimation error. If the request cannot fit even in an empty window, return a size outcome immediately.
4. Track request and token capacity per minute and day where applicable. Charge all applicable account and model buckets together. Keep inference sequential initially. Use a monotonic clock for waits and documented reset times for daily windows. Never interpret a remaining daily request count as remaining requests per minute. Parse the provider's units in the adapter.
5. Among eligible routes choose the earliest available, breaking ties by configuration order. Prefer a ready fallback over sleep. Reserve before dispatch. Charge every dispatched attempt, including failed attempts. Reconcile token estimates with reported usage and remaining capacity without subtracting the same usage twice. Keep a conservative reservation when the outcome is ambiguous.
6. Apply the longest applicable cooldown from local accounting, Retry-After and provider reset information for an exhausted bucket. Never shorten a provider wait to fit the deadline. Handle missing or malformed headers with bounded exponential backoff and jitter. Inject time and deterministic jitter for tests.
7. Start with one retry per route per logical batch and a cumulative 60-second wait budget per batch, shared across fallbacks. Use a 30-minute run deadline including HTTP time, below the current 35-minute scrape step. Do not start requests or sleeps that exceed the remaining budget. Return unfinished work with a reason and next eligible time when known.
8. Keep the first version process-local. A restart or another client using the account can consume quota outside this state. Provider-side free limits remain mandatory. If repeated local runs prove restart persistence necessary, store only scoped counters and reset times, with atomic updates and expiry. Never persist keys or article bodies for quota tracking.

### Failure decisions

- **429** updates the affected quota scope, then selects another eligible route or waits. A daily exhaustion beyond the deadline defers work. Do not split a batch solely because of rate limiting.
- **413 or truncated completion** records the precise cause. Split a multi-item batch in half and rebuild source indices for each half. For a singleton try a compatible larger-capacity route once, then leave the URL retryable.
- **401, provider permission failure or billing error** disables the affected credentials for the run. Never retry those credentials or enable a paid route. Surface a clear configuration error if no authorized route remains.
- **Timeout, connection failure or transient server error** uses the bounded retry policy. Invalid request parameters fail visibly. Do not retry a malformed payload unchanged across identical routes.
- **Malformed JSON, missing choice, invalid index or schema violation** rejects that response. Try a compatible fallback within the attempt budget. Never interpret bad output as an empty list of actions.
- **Domain rejection** preserves existing Rust validation. Retain the distinction between a rejected candidate and incomplete evidence requiring another run. Keep valid results from other articles. Exhausted batches increment stage failures and remain outside the processed URL cache.

## Web retrieval

Keep the 100-item ceiling, 21-day seen window, existing byte cap and stable ordering. Use a five-minute enrichment deadline with eight global download slots and at most two active downloads per publisher host. Do not let a busy host occupy all slots while waiting. Preserve redirect checks and deduplicate canonical URLs.

Respect 429 cooldowns. Retry a transient timeout or 5xx once within the web budget. On 403, stop fetching that article and use RSS if available. Do not bypass publisher restrictions. Skip headline-only items, keep them retryable and preserve the error when every unseen story is unreadable. Record discovery count, selected count, successful downloads, status or transport failure, RSS rescues and unreadable count separately. Compare host-level outcomes before tuning concurrency. Throttling cannot guarantee recovery from a 403.

## Implementation and local acceptance

Complete each step independently so the previous working behavior remains available during review.

### 1. Establish the comparison before refactoring

The baseline and live checks are complete.

Add a database-free example named `local_check` that accepts explicit modes. Its default uses scripted replies with no network or credentials. A live model mode loads only model configuration. A live web mode loads neither model nor database configuration. Never call `local_scrape` from this runner.

Run the current Groq path first. Feed only the article fields from [cases.json](../../examples/evaluation/cases.json) into the prompts. Keep expected answers isolated in the scorer. Collect triage decisions and raw parsed actions before candidate filtering, with source indices mapped back to each case. Emit one prediction per case using the existing evaluator format. Preserve invalid or missing results as run failures in a separate report. Never count an unprocessed case as a correct negative.

The offline runner and live check modes are implemented. Run the replay with no arguments. It performs no network or credential access. Live model runs require a named case or `--all`; live web runs use no model or database configuration.

```sh
cargo run --locked --offline --example local_check
cargo run --locked --example local_check -- live-model --case torii-suspension-order
cargo run --locked --example local_check -- live-model --all --out target/local-check/before.json
cargo run --locked --offline --example evaluate -- target/local-check/before.json
cargo run --locked --example local_check -- live-web --limit 5
```

Save sanitized metrics beside predictions under ignored `target/local-check/`. Include the run date, revision and local diff identity, fixture version, model order, attempts, input and output tokens, waits, elapsed time, splits, retries, fallback reasons, invalid responses and unfinished case IDs. Do not log prompts, response bodies, authentication headers or database URLs.

### 2. Separate tasks from Groq

The default route reproduced the baseline predictions.

Move prompt construction and task parsing into the application layer. Introduce the single-attempt provider contract, the Groq adapter and an offline scripted adapter. Route both stages through the same client. Keep existing configuration, validation, batch order, deduplication and report semantics. Replay identical replies through both paths and compare candidates, processed URLs, retry URLs and stage counts. Remove the old path once parity is demonstrated.

### 3. Add quota scheduling

Test the scheduler with synthetic time before connecting it to HTTP. Cover shared account exhaustion, independent model limits, exact window boundaries, missing headers, multi-unit resets, delayed retries, exhausted daily quota, no fallback, cancellation and a deadline shorter than Retry-After. Assert the actual attempt order, wait durations and counters. A ready fallback must run immediately. An exhausted account must make zero further calls until eligible.

Exercise 413, output truncation, singleton overflow, invalid JSON, bad source indices, authentication failure and partial batch success through the production processing path. Verify a failed URL never enters the 21-day cache. Run the baseline checks after each change.

### 4. Isolate discovery and reading

Replay stored RSS and HTML samples offline. Include duplicate redirects, blocked publishers, missing snippets, oversized responses, mixed hosts and all-unreadable input. Assert concurrency bounds and stable output order with controlled completions. Run the five-URL live check separately and report exactly which text source survived. Do not require all publishers to return 200.

### 5. Compare locally and review

See the local results above.

Repeat the same model commands with `after.json` and the same configured accounts, prompts, cases and model order. Run sequentially with enough quota reset time between comparisons. Compare per-case decisions, rejected records, precision, recall, total calls, tokens, elapsed time and deferred work. Investigate each lost correct action and each new false positive. A lower 429 count alone is insufficient if fewer articles complete.

Require deterministic replay parity, passing formatting, Clippy and tests, no unexpected paid or unconfigured requests, bounded failure behavior and no unexplained loss of validated results. The seven summary fixtures are a smoke test. Before changing model defaults, compare on a larger fixed set of full articles that includes roundups, reopenings, irrelevant stories and RSS-only cases. Keep the model choice unchanged if evidence is inconclusive.

Run the existing write path only against an isolated local database.

```sh
cargo run --locked --bin migrate
cargo run --locked --release --bin local_scrape
```

Check run status, details, inserted actions and retry eligibility. Repeat with fixed inputs in a controlled test to verify idempotence. A second live feed may contain different articles.

## Review and rollout boundary

Stop after local comparison and share the sanitized before/after report. No deployment, credential changes, repository split or new vendor signup in this plan. If a regression appears, keep the scheduled version unchanged and isolate the failing step with replay fixtures. The design requires no schema rollback.

A second hosted adapter becomes worthwhile when measured work remains deferred or a second implementation is needed to validate portability. Before enabling it, verify recurring free access, provider-enforced zero spend, terms for submitted news text, strict schema support, rate-limit semantics and local quality on the same cases. If none qualifies, retain Groq with bounded deferral. Revisit extraction into a separate crate only after a second real consumer can use it without importing Pwned Butter's article or database types.
