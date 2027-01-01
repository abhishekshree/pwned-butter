# Extraction accuracy

Keep a small [regression set and runbook](../evaluation.md). Test model
changes on demand and watch the existing daily scrape for empty results.
Add fixtures only for new failures.

The original seven-case run used one model per run without retries or
fallbacks. GPT-OSS recovered two of 14 labels. Twelve labels came from
two roundup snippets that omitted the order dates. Qwen returned no
actions. The old scores mixed missing evidence with model errors.

Ask for establishment, covered city, action type, date and supporting
details. Keep the source index for batch attribution. Rust validates
records and retains the existing storage format. New records leave
optional enrichment fields empty.

If well-supported actions still go missing, compare the failing article
alone and in its original batch with the same model. Check the exact
input before changing the prompt or adding another provider.
