# Checking extraction

Run the [seven fixed cases](../examples/evaluation/cases.json) when changing
the model, prompt or extraction schema. Add a case when a production miss
reveals a new failure. Daily scrapes need no labels or extra model calls.

## Offline

```sh
cargo test --locked --offline --all-targets
cargo run --locked --offline --example local_check
```

Tests check the labels, validation, scoring and routing. The replay command
uses scripted responses that select every article and return empty arrays.
It checks the pipeline without measuring a model. Neither command needs a
database or API key.

## Check a model

Use a provider-enforced free Groq account. Put GROQ_API_KEY in the ignored
.env file. These commands spend free quota and write only local results.

```sh
cargo run --locked --example local_check -- live-model --all --out target/local-check/check.json
cargo run --locked --offline --example evaluate -- target/local-check/check.json
```

Read the case results and `target/local-check/check.metrics.json` together.
Check unfinished cases before comparing scores. To isolate a model, set
`GROQ_MODEL=openai/gpt-oss-120b GROQ_FALLBACKS=''` before the first command.
Use a different output filename to keep both runs. GPT-OSS is the default.
The free plan may defer articles when capacity runs out. To test the other
available model, set `GROQ_MODEL=qwen/qwen3.8-27b`. On the same seven cases
it added three unsupported dates, so automatic fallback to it is opt-in.

Version 2 uses short paraphrases of real reports and a fictional two-outlet
roundup. It separates the decision to read an article from the decision to
record an action. An inspection date alone cannot establish a suspension
date. Permission to reopen cannot establish when service resumed. Check
that both Torii events and both fictional outlets are recovered, with no
extra records. These examples catch regressions. They cannot estimate
accuracy across all news, and scores from the previous corpus are not
comparable.

## Daily monitoring

The GitHub Actions summary follows articles from usable publisher or RSS
text (`articles_new`) through triage (`selected`). A successful extraction
with no action for a selected article increments `selected_without_actions`.
Failed batches count separately. Validation counts rejected records, and
`actions_upserted` counts database writes after duplicate checks.

If at least 20 articles are selected and none produce a valid candidate,
check extraction failures, empty responses and rejection counts before
changing the prompt. The warning leaves the run status unchanged. A run
with valid records that were all duplicates does not trigger it.
