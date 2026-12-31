# Groq review

On [December 27](https://github.com/abhishekshree/pwned-butter/actions/runs/52110158856), Qwen requested 1,096 output tokens against a 1,000-token limit. The fallback returned no text. The scheduled job still passed. That run used an older revision.

The [client](src/llm/groq.rs) now uses strict JSON schemas, model-specific completion budgets and reasoning settings. It prefers a ready fallback over waiting. Rate-limit headers guide retries. Check [account limits](https://console.groq.com/docs/rate-limits) when changing models.

Keep [batch splitting](docs/simplification.md), source-index checks, action dates and reopening rules. Schema compliance cannot verify a claim against its article.

Before removing triage, compare both paths on the same full articles. Measure missed outlets in roundups, false positives, rejected actions, tokens and failed calls. The [offline cases](docs/evaluation.md) cover known errors. Live model quality remains unverified.
