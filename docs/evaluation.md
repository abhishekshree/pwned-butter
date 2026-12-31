# Offline evaluation

Copy [empty-predictions.json](../examples/evaluation/empty-predictions.json) to `predictions.json`. Fill in every case, including those with no actions. Use source index 0 for each single-article case.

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

```sh
cargo run --offline --example evaluate -- predictions.json
```

The evaluator uses production validation and name matching. It reports triage and action precision and recall, rejected records and per-case misses. A missing denominator gives `null`. The empty file template predicts nothing.

The [cases](../examples/evaluation/cases.json) summarize known failures. Use a larger held-out set of full articles before ranking prompts or removing triage. Compare missed outlets, false positives and token usage on the same inputs. Schema compliance checks output shape, not whether an article supports a claim; live model quality remains unverified.
