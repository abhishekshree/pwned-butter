# Offline extraction evaluation

`examples/evaluation/cases.json` is a small labelled seed set based on the
December 31 review. It covers a suspension and reopening, a retrospective
fine, a requested inspection, two roundup articles, and a reopening with no
confirmed action date. Its article snippets summarize reviewed evidence; they
are not copied article bodies. This set is useful for checking the evaluation
path and known failure modes, but it is too small and too condensed to rank
models or compare prompts.

The harness makes no provider calls. Save each model's triage decision and
extracted actions in a JSON file with one entry per case:

```json
{
  "cases": [
    {
      "case_id": "torii-suspension-order",
      "triaged": true,
      "actions": [
        {
          "establishment": "Torii",
          "city": "Mumbai",
          "actionDate": "2026-12-09",
          "actionType": "licence_suspension",
          "source_index": 0,
          "details": "The FDA suspended Torii's licence on December 9, 2026."
        }
      ]
    }
  ]
}
```

Include every `case_id`; cases with no predicted action still need an entry
with `actions: []`. `examples/evaluation/empty-predictions.json` is a runnable
zero-output baseline, not a model result. The harness uses the production `Candidate::try_new`
validation and `EventKey` name matching, then reports action-level precision
and recall, triage precision and recall, and actions rejected by Rust
validation. Action matches require the same outlet, action type, and date.

Run it with a locally saved prediction file:

```bash
cargo run --offline --example evaluate -- predictions.json
```

Before using the scores to choose a model or prompt, expand the labels to at
least 30 to 50 full article texts. Include multi-outlet roundups, repeated
coverage of the same order, uncertain dates, and cases with no qualifying
action. Have a reviewer check each outlet, event date, action type, and source
evidence. Keep the same labelled corpus and model parameters across runs.
