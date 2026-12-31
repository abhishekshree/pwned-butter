# Groq batch processing

[Extraction](../src/llm/extract.rs) keeps only pending chunks. Each successful triage batch selects articles immediately. Each successful extraction batch updates the report before the next call.

Oversized chunks split left to right so source indices stay local. A failed chunk leaves its URLs eligible for retry. A rejected record leaves its own source eligible even when another action from that source passes.

Run `cargo test --locked llm::` for [offline replay coverage](../src/llm/llm_test.rs).
