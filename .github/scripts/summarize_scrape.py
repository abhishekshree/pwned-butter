"""Write the daily food safety update to the GitHub Actions summary."""

import json
import os
import sys
from pathlib import Path


def count(n, noun):
    return f"{n} {noun}{'' if n == 1 else 's'}"


def describe(run):
    added = run["actions_upserted"]
    result = f"Added {count(added, 'new record')}" if added else "No new records added"
    if run["degraded"]:
        result = f"Incomplete scrape. {result}"
    yield f"## {result}"

    if run["degraded"]:
        yield ("Some articles could not be processed. They remain eligible for retry. "
               "Check **Scrape and enrich** for the failed batches.")
    if run["retry_urls"]:
        sources = count(len(run["retry_urls"]), "article")
        yield (f"Records from {sources} had missing or invalid details. "
               "Search the log for `retrying incomplete record` to see why.")

    if run["zero_candidate_warning"]:
        yield (f"{run['selected']} articles were flagged, but none produced a validated action record. "
               "Check the empty results, rejected records and failed batches below.")

    seen, screened, selected = run["articles_seen"], run["articles_new"], run["selected"]
    if not screened:
        yield f"No new articles were available to check among the {count(seen, 'feed result')}."
    elif not run["degraded"]:
        coverage = f"The scraper checked {screened} of {seen} articles from the feeds."
        if selected:
            yield f"{coverage} It flagged {selected} for possible food safety actions or reopenings."
        else:
            yield f"{coverage} None appeared to cover food safety actions or reopenings."
        if selected and not run["candidates"] and not run["rejected"] and not run["zero_candidate_warning"]:
            yield "Those articles yielded no action records."

    if run["actions_skipped"]:
        yield f"The scraper skipped {count(run['actions_skipped'], 'duplicate record')}."
    if run["rejected"]:
        yield f"The scraper rejected {count(run['rejected'], 'record')} during validation."


DETAILS = """<details>
<summary>Processing counts, model usage and timings</summary>

- Articles from feeds: {articles_seen}. Sent for screening: {articles_new}. Flagged for review: {selected}.
- Records that passed validation: {candidates}. Rejected: {rejected}. Already recorded: {actions_skipped}.
- Sources with no raw actions in successful extraction: {selected_without_actions}.
- Failed batches during screening: {triage_failures}. During extraction: {extraction_failures}.
- Model calls: {calls}. Input tokens: {input_tokens}. Output tokens: {output_tokens}.
- Retries: {retries}. Fallbacks: {fallbacks}. Split batches: {splits}.
- Feed search: {feed_fetch:.2f}s. Article downloads: {article_enrichment:.2f}s. Model: {llm:.2f}s. Database: {database_upsert:.2f}s.

</details>
"""

report = Path(os.environ["RUNNER_TEMP"]) / "run-summary.json"
with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
    for step, name in (("BUILD", "Build"), ("MIGRATION", "Apply migrations"), ("SCRAPE", "Scrape and enrich")):
        outcome = os.environ[f"{step}_OUTCOME"]
        if outcome in ("failure", "cancelled"):
            reason = "failed" if outcome == "failure" else "was cancelled"
            print(f"**{name}** {reason}. Open that step to see the log.\n", file=summary)
            print(f"::error title=Scrape workflow failed::{name} {reason}")

    try:
        run = json.loads(report.read_text(encoding="utf-8"))
    except (FileNotFoundError, json.JSONDecodeError):
        print("No readable report was available. Check the workflow logs.", file=summary)
        sys.exit(1)

    summary.write("\n\n".join(describe(run)) + "\n\n")
    calls = run["triage_calls"] + run["extraction_calls"]
    summary.write(DETAILS.format(calls=calls, **run, **run["stage_seconds"]))

if run["degraded"]:
    print("::error title=Incomplete scrape::Some articles could not be processed.")
if run["zero_candidate_warning"]:
    print("::warning title=No validated actions::At least 20 articles were selected, but no action records passed validation.")
if run["retry_urls"]:
    print("::warning title=Incomplete records::See the scrape log for validation errors.")
